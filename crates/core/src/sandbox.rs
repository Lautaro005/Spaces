//! How a space's code runs isolated. The code is written by an AI, so it only sees its own folder
//! and, without the internet permission, can only talk to its own port and the models API.
//!
//! - macOS: `sandbox-exec` with a profile made for the space (files: write only in its folder, no
//!   reading the rest of the home folder; network: its port and the models API only).
//! - Linux: `bubblewrap` with its own network namespace (nothing outside reaches it except through
//!   the bridge), the system read-only, an empty home and its folder as the only writable place.
//! - Windows: an AppContainer (`winsandbox.rs`) with access only to its folder and the runtimes.
//! - Docker (the `docker` kind, or every space when Settings → Isolation is Docker): a container
//!   without privileges, with limits, and only its folder mounted.
//!
//! Every native sandbox starts `spaces __bridge` first (`bridge.rs`), which runs the command and
//! carries its logs, stdin and connections over one pipe.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

use crate::manifest::Manifest;
use crate::runners::{Family, Runner};
use crate::util;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backend {
    MacSandbox,
    Bwrap,
    AppContainer,
    Docker,
}

impl Backend {
    pub fn name(&self) -> &'static str {
        match self {
            Backend::MacSandbox => "sandbox-exec",
            Backend::Bwrap => "bubblewrap",
            Backend::AppContainer => "appcontainer",
            Backend::Docker => "docker",
        }
    }
}

/// The backend for a space: Docker for the `docker` kind or when the user chose it, otherwise
/// the system's own sandbox.
pub fn backend_for(runner: &Runner, isolation: &str) -> Backend {
    if runner.family == Family::Docker || isolation == "docker" {
        return Backend::Docker;
    }
    native()
}

pub fn native() -> Backend {
    if cfg!(target_os = "macos") {
        Backend::MacSandbox
    } else if cfg!(windows) {
        Backend::AppContainer
    } else {
        Backend::Bwrap
    }
}

/// Is the backend usable here? `Err` carries a code the UI explains.
pub fn available(b: Backend) -> Result<(), &'static str> {
    match b {
        Backend::MacSandbox if !Path::new("/usr/bin/sandbox-exec").is_file() => {
            Err("no_sandbox_exec")
        }
        Backend::Bwrap if util::which("bwrap").is_none() => Err("no_bwrap"),
        Backend::Docker if docker_path().is_none() => Err("no_docker"),
        _ => Ok(()),
    }
}

pub fn docker_path() -> Option<PathBuf> {
    util::which("docker").or_else(|| util::which("podman"))
}

/// What a process inside the sandbox needs.
pub struct Spec<'a> {
    pub slug: &'a str,
    pub dir: &'a Path,
    pub runner: &'a Runner,
    pub manifest: &'a Manifest,
    /// The command, with `{port}` still to be replaced by the port the space listens on.
    pub command: Vec<String>,
    pub port: u16,
    /// Internet (and other local programs).
    pub network: bool,
    /// The models API port (a dedicated listener that serves only `/v1`).
    pub api_port: u16,
    pub token: String,
    /// Preparing (installing dependencies): package downloads are allowed.
    pub setup: bool,
}

/// A ready-to-start process.
#[derive(Debug, Default)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    /// stdio is the bridge's multiplexed pipe.
    pub bridged: bool,
    /// The sandbox has its own network: Spaces listens on the port and forwards through the bridge.
    pub forward: bool,
    /// Windows: start inside an AppContainer with these folders (read-write, read-only).
    pub appcontainer: Option<AppContainer>,
    /// Docker: the container's name (to stop it).
    pub container: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct AppContainer {
    pub name: String,
    pub rw: Vec<PathBuf>,
    pub ro: Vec<PathBuf>,
    pub network: bool,
}

/// Where Spaces keeps a space's run state (logs, the sandbox profile, its bin folder), outside
/// the space folder so the space can't touch it.
pub fn run_dir(slug: &str) -> PathBuf {
    util::home_dir().join("run").join(slug)
}

/// uv's Python builds, shared read-only by every space (installed by Spaces, outside any sandbox).
pub fn python_dir() -> PathBuf {
    util::home_dir().join("python")
}

/// The programs a kind needs, resolved to real files.
fn runtime_bins(runner: &Runner) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let names: &[&str] = match runner.family {
        Family::Python => &["uv"],
        Family::Node => &["node", "npm", "npx"],
        _ => &[],
    };
    for n in names {
        if let Some(p) = util::which(n) {
            out.push((n.to_string(), p));
        }
    }
    out
}

/// Read-only paths a sandbox needs for the runtimes: each binary's real file and, for Node, its
/// install prefix (npm lives in `<prefix>/lib/node_modules`).
fn runtime_paths(runner: &Runner) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    let home = util::user_home();
    let mut add = |p: PathBuf| {
        if p.exists() && !out.iter().any(|x| p.starts_with(x)) {
            out.retain(|x| !x.starts_with(&p));
            out.push(p);
        }
    };
    for (name, p) in runtime_bins(runner) {
        add(p.clone());
        if let Ok(real) = p.canonicalize() {
            add(real.clone());
            if name == "node" {
                // <prefix>/bin/node -> <prefix>
                if let Some(prefix) = real.parent().and_then(|b| b.parent()) {
                    let is_home_local = prefix == home.join(".local")
                        || prefix == home
                        || prefix == home.join(".npm-global");
                    if is_home_local {
                        add(prefix.join("lib").join("node_modules"));
                    } else {
                        add(prefix.to_path_buf());
                    }
                }
            }
        }
    }
    if runner.family == Family::Python {
        add(python_dir());
    }
    out
}

/// A folder with links to the runtimes, first in the sandbox's PATH.
fn bin_dir(slug: &str, runner: &Runner) -> Result<PathBuf> {
    let d = run_dir(slug).join("bin");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d)?;
    for (name, p) in runtime_bins(runner) {
        let target = p.canonicalize().unwrap_or(p);
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(&target, d.join(&name));
        }
        #[cfg(windows)]
        {
            let _ = (&name, &target);
        }
    }
    Ok(d)
}

fn system_path() -> Vec<PathBuf> {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        vec![PathBuf::from(&root).join("System32"), PathBuf::from(&root)]
    } else {
        ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
}

/// The clean environment every space gets (nothing from the user's own: no tokens or keys).
pub fn env(
    spec: &Spec,
    inside_dir: &Path,
    api_host: &str,
    bin: Option<&Path>,
    ports: (u16, u16),
) -> Vec<(String, String)> {
    let (port, api_port) = ports;
    let state = inside_dir.join(".spaces");
    let home = state.join("home");
    let tmp = state.join("tmp");
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut path: Vec<PathBuf> = vec![];
    if let Some(b) = bin {
        path.push(b.to_path_buf());
    }
    if spec.runner.family == Family::Node {
        path.push(inside_dir.join("node_modules").join(".bin"));
    }
    if cfg!(windows) {
        for (_, p) in runtime_bins(spec.runner) {
            if let Some(d) = p.parent() {
                path.push(d.to_path_buf());
            }
        }
    }
    path.extend(system_path());
    let api = format!("http://{api_host}:{api_port}/v1");
    let mut e: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in &spec.manifest.run.env {
        e.insert(k.clone(), v.clone());
    }
    let mut set = |k: &str, v: String| {
        e.insert(k.to_string(), v);
    };
    set(
        "PATH",
        std::env::join_paths(&path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    set("HOME", s(&home));
    set("TMPDIR", s(&tmp));
    set("TMP", s(&tmp));
    set("TEMP", s(&tmp));
    set("LANG", "C.UTF-8".into());
    set("PORT", port.to_string());
    set("SPACES_SLUG", spec.slug.to_string());
    set("SPACES_PORT", port.to_string());
    set("SPACES_API_URL", api.clone());
    set("SPACES_TOKEN", spec.token.clone());
    // So the OpenAI SDKs (Python, JS) work as is.
    set("OPENAI_BASE_URL", api);
    set("OPENAI_API_KEY", spec.token.clone());
    set("PYTHONUNBUFFERED", "1".into());
    set("PYTHONDONTWRITEBYTECODE", "1".into());
    set("GRADIO_SERVER_NAME", "127.0.0.1".into());
    set("GRADIO_SERVER_PORT", port.to_string());
    set("GRADIO_ANALYTICS_ENABLED", "False".into());
    set("HF_HUB_DISABLE_TELEMETRY", "1".into());
    set("STREAMLIT_BROWSER_GATHER_USAGE_STATS", "false".into());
    set("UV_CACHE_DIR", s(&state.join("cache").join("uv")));
    set("UV_PYTHON_INSTALL_DIR", s(&python_dir()));
    set("UV_PYTHON_PREFERENCE", "only-managed".into());
    set("UV_PYTHON_DOWNLOADS", "never".into());
    set("UV_LINK_MODE", "copy".into());
    set("UV_NO_PROGRESS", "1".into());
    set("npm_config_cache", s(&state.join("cache").join("npm")));
    set("npm_config_update_notifier", "false".into());
    set("NO_UPDATE_NOTIFIER", "1".into());
    if spec.network || spec.setup {
        for (k, v) in net_env() {
            set(&k, v);
        }
    }
    if cfg!(windows) {
        for k in [
            "SystemRoot",
            "SystemDrive",
            "WINDIR",
            "PATHEXT",
            "COMSPEC",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ] {
            if let Ok(v) = std::env::var(k) {
                set(k, v);
            }
        }
        set("USERPROFILE", s(&home));
        set("APPDATA", s(&home.join("AppData").join("Roaming")));
        set("LOCALAPPDATA", s(&home.join("AppData").join("Local")));
    }
    e.into_iter().collect()
}

/// The program that runs inside the sandbox as `__bridge`: `spaces-bridge` when there is one (a
/// small binary without the app's GUI libraries: the Linux AppImage needs it, since inside the
/// sandbox its bundled libraries aren't there), or Spaces itself.
fn spaces_exe() -> Result<PathBuf> {
    let p = std::env::current_exe()?;
    let p = p.canonicalize().unwrap_or(p);
    let name = if cfg!(windows) {
        "spaces-bridge.exe"
    } else {
        "spaces-bridge"
    };
    let mut candidates: Vec<PathBuf> = vec![];
    if let Some(b) = std::env::var_os("SPACES_BRIDGE") {
        candidates.push(PathBuf::from(b));
    }
    if let Some(d) = p.parent() {
        candidates.push(d.join(name));
    }
    // An AppImage: the bridge is installed next to the .AppImage file.
    if let Some(a) = std::env::var_os("APPIMAGE") {
        if let Some(d) = Path::new(&a).parent() {
            candidates.push(d.join(name));
        }
    }
    for c in candidates {
        if c.is_file() {
            return Ok(c.canonicalize().unwrap_or(c));
        }
    }
    Ok(p)
}

/// Prepares the folders a sandbox writes in.
fn prepare_dirs(dir: &Path) -> Result<()> {
    for d in ["home", "tmp", "cache"] {
        std::fs::create_dir_all(dir.join(".spaces").join(d))?;
    }
    Ok(())
}

/// Builds the launch for a space's command on the chosen backend.
pub fn launch(spec: &Spec, backend: Backend) -> Result<Launch> {
    if spec.command.is_empty() {
        bail!("el space no tiene comando");
    }
    if let Err(code) = available(backend) {
        bail!("{code}");
    }
    prepare_dirs(spec.dir)?;
    match backend {
        Backend::Docker => docker(spec),
        Backend::Bwrap => bwrap(spec),
        Backend::MacSandbox => mac(spec),
        Backend::AppContainer => appcontainer(spec),
    }
}

/// The command with `{port}` set to the port the space listens on.
fn filled(spec: &Spec, port: u16) -> Vec<String> {
    spec.command
        .iter()
        .map(|p| p.replace("{port}", &port.to_string()))
        .collect()
}

fn bridge_args(spec: &Spec, forward: Option<(u16, u16)>) -> Result<Vec<String>> {
    let mut a = vec!["__bridge".to_string()];
    if let Some((port, api)) = forward {
        if spec.runner.has_ui && !spec.setup {
            a.extend(["--app-port".into(), port.to_string()]);
        }
        a.extend(["--api-port".into(), api.to_string()]);
    }
    a.push("--".into());
    let port = forward.map(|f| f.0).unwrap_or(spec.port);
    a.extend(filled(spec, port));
    Ok(a)
}

fn bwrap(spec: &Spec) -> Result<Launch> {
    let exe = spaces_exe()?;
    let bin = bin_dir(spec.slug, spec.runner)?;
    let dir = spec.dir.canonicalize()?;
    let net = spec.network || spec.setup;
    let mut a: Vec<String> = vec![
        "--die-with-parent".into(),
        "--new-session".into(),
        "--unshare-user-try".into(),
        "--unshare-pid".into(),
        "--unshare-ipc".into(),
        "--unshare-uts".into(),
        "--unshare-cgroup-try".into(),
    ];
    if !net {
        a.push("--unshare-net".into());
    }
    for p in [
        "/usr",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/lib32",
        "/etc/alternatives",
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/pki",
        "/etc/ld.so.cache",
        "/etc/localtime",
        "/etc/mime.types",
        "/etc/hosts",
        "/etc/nsswitch.conf",
    ] {
        a.extend(["--ro-bind-try".into(), p.into(), p.into()]);
    }
    if net {
        a.extend([
            "--ro-bind-try".into(),
            "/etc/resolv.conf".into(),
            "/etc/resolv.conf".into(),
        ]);
    }
    a.extend([
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
    ]);
    let mut ro = vec![exe.clone(), bin.clone()];
    ro.extend(runtime_paths(spec.runner));
    if net {
        ro.extend(ca_files());
    }
    for p in &ro {
        if p.starts_with("/usr") {
            continue;
        }
        let s = p.to_string_lossy().into_owned();
        a.extend(["--ro-bind-try".into(), s.clone(), s]);
    }
    let d = dir.to_string_lossy().into_owned();
    a.extend(["--bind".into(), d.clone(), d.clone(), "--chdir".into(), d]);
    a.push("--clearenv".into());
    // Its own network namespace: the same port numbers inside, reached through the bridge.
    let ports = (spec.port, spec.api_port);
    for (k, v) in env(spec, &dir, "127.0.0.1", Some(&bin), ports) {
        a.extend(["--setenv".into(), k, v]);
    }
    a.push("--".into());
    a.push(exe.to_string_lossy().into_owned());
    a.extend(bridge_args(spec, (!net).then_some(ports))?);
    Ok(Launch {
        program: util::which("bwrap").ok_or_else(|| anyhow!("no_bwrap"))?,
        args: a,
        env: vec![],
        cwd: dir,
        bridged: true,
        forward: !net,
        ..Default::default()
    })
}

/// Proxy and certificate settings the user's own tools use (a company proxy, a custom CA): a
/// space only gets them while it can reach the internet (setup, or with the permission).
const NET_VARS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "PIP_CERT",
    "UV_NATIVE_TLS",
    "UV_SYSTEM_CERTS",
    "npm_config_cafile",
    "npm_config_proxy",
    "npm_config_https_proxy",
    "npm_config_noproxy",
];
const CA_VARS: &[&str] = &[
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "PIP_CERT",
    "npm_config_cafile",
];

pub fn net_env() -> Vec<(String, String)> {
    NET_VARS
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
        .collect()
}

/// Certificate files those settings point to (the sandbox has to be able to read them).
pub fn ca_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = CA_VARS
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.exists())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// A string for a sandbox profile.
fn sb(p: &Path) -> String {
    let s = p.to_string_lossy();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The folders above each path, without repeats: programs resolve a path by looking at every
/// folder on the way (`realpath`: uv with its Python, Node with its own files).
fn parents<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = paths
        .into_iter()
        .flat_map(|p| p.ancestors().skip(1))
        .filter(|p| p.parent().is_some())
        .map(Path::to_path_buf)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The macOS sandbox profile of a space. Paths have to be real ones: the sandbox compares them
/// after following links. `home` is the user's home folder.
pub fn mac_profile(
    home: &Path,
    dir: &Path,
    ro: &[PathBuf],
    port: u16,
    api_port: u16,
    net: bool,
) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n");
    // Files: write only in the space (and the system's temp and device files).
    p += "(deny file-write*)\n";
    p += &format!(
        "(allow file-write* (subpath {}) (subpath \"/private/var/folders\") (literal \"/dev/null\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))\n",
        sb(dir)
    );
    // Reading: nothing in the home folder, other disks or the folder with the other spaces
    // (which may be anywhere, like /Users/Shared) but the space and the runtimes.
    p += &format!(
        "(deny file-read* (subpath {}) (subpath \"/Volumes\"))\n",
        sb(home)
    );
    if let Some(spaces) = dir.parent().filter(|d| d.parent().is_some()) {
        p += &format!("(deny file-read* (subpath {}))\n", sb(spaces));
    }
    p += &format!(
        "(allow file-read* (literal {}) (subpath {})",
        sb(home),
        sb(dir)
    );
    for r in ro {
        p += &format!(" (subpath {})", sb(r));
    }
    p += ")\n";
    // The folders on the way to those: only that they exist (stat), never what is in them.
    p += "(allow file-read-metadata";
    for d in parents(std::iter::once(dir).chain(ro.iter().map(PathBuf::as_path))) {
        p += &format!(" (literal {})", sb(&d));
    }
    p += ")\n";
    p += "(deny process-exec (literal \"/usr/bin/osascript\") (literal \"/usr/bin/open\") (literal \"/usr/bin/security\"))\n";
    p += "(deny mach-lookup (global-name \"com.apple.coreservices.launchservicesd\") (global-name \"com.apple.pasteboard.1\") (global-name \"com.apple.SecurityServer\"))\n";
    if !net {
        p += "(deny network*)\n";
        // A tool has no port (0), and the profile doesn't take one that isn't valid.
        if port != 0 {
            p += &format!("(allow network-bind network-inbound (local ip \"localhost:{port}\"))\n");
        }
        for out in [port, api_port] {
            if out != 0 {
                p += &format!("(allow network-outbound (remote ip \"localhost:{out}\"))\n");
            }
        }
        p += "(allow network-outbound (remote unix-socket))\n";
    }
    p
}

fn mac(spec: &Spec) -> Result<Launch> {
    let exe = spaces_exe()?;
    let bin = bin_dir(spec.slug, spec.runner)?;
    let dir = spec.dir.canonicalize()?;
    let net = spec.network || spec.setup;
    let mut ro = vec![exe.clone(), bin.clone()];
    ro.extend(runtime_paths(spec.runner));
    if net {
        ro.extend(ca_files());
    }
    // Both the path a program is given and the real one, if a folder on the way is a link.
    let real: Vec<PathBuf> = ro.iter().filter_map(|p| p.canonicalize().ok()).collect();
    ro.extend(real);
    ro.sort();
    ro.dedup();
    let home = util::user_home();
    let home = home.canonicalize().unwrap_or(home);
    let profile = mac_profile(&home, &dir, &ro, spec.port, spec.api_port, net);
    let pf = run_dir(spec.slug).join("sandbox.sb");
    util::write_atomic(&pf, profile.as_bytes(), true)?;
    let mut a = vec!["-f".to_string(), pf.to_string_lossy().into_owned()];
    a.push(exe.to_string_lossy().into_owned());
    a.extend(bridge_args(spec, None)?);
    Ok(Launch {
        program: PathBuf::from("/usr/bin/sandbox-exec"),
        args: a,
        env: env(
            spec,
            &dir,
            "127.0.0.1",
            Some(&bin),
            (spec.port, spec.api_port),
        ),
        cwd: dir,
        bridged: true,
        forward: false,
        ..Default::default()
    })
}

fn appcontainer(spec: &Spec) -> Result<Launch> {
    let exe = spaces_exe()?;
    let dir = spec.dir.canonicalize()?;
    let net = spec.network || spec.setup;
    let mut ro: Vec<PathBuf> = vec![];
    if let Some(d) = exe.parent() {
        ro.push(d.to_path_buf());
    }
    if net {
        ro.extend(ca_files());
    }
    for (_, p) in runtime_bins(spec.runner) {
        if let Some(d) = p.parent() {
            ro.push(d.to_path_buf());
        }
    }
    ro.extend(runtime_paths(spec.runner));
    // An AppContainer shares the computer's network stack but can't reach outside loopback: the
    // space and the bridge use other free ports inside, and Spaces forwards the real ones.
    let inner = (free_port(), free_port());
    let a = bridge_args(spec, Some(inner))?;
    Ok(Launch {
        program: exe,
        args: a,
        env: env(spec, &dir, "127.0.0.1", None, inner),
        cwd: dir.clone(),
        bridged: true,
        forward: true,
        appcontainer: Some(AppContainer {
            name: format!("spaces.{}", spec.slug),
            rw: vec![dir],
            ro,
            network: net,
        }),
        ..Default::default()
    })
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(0)
}

/// The container's name for a space.
pub fn container_name(slug: &str) -> String {
    format!("spaces-{slug}")
}

pub fn image_name(slug: &str) -> String {
    format!("spaces-{slug}:latest")
}

fn docker(spec: &Spec) -> Result<Launch> {
    let exe = docker_path().ok_or_else(|| anyhow!("no_docker"))?;
    let dir = spec.dir.canonicalize()?;
    let name = container_name(spec.slug);
    let own = spec.runner.family == Family::Docker;
    let mut a: Vec<String> = vec![
        "run".into(),
        "--rm".into(),
        "-i".into(),
        "--init".into(),
        "--name".into(),
        if spec.setup {
            format!("{name}-setup")
        } else {
            name.clone()
        },
        "--cap-drop".into(),
        "ALL".into(),
        "--security-opt".into(),
        "no-new-privileges".into(),
        "--pids-limit".into(),
        "512".into(),
        "--memory".into(),
        "2g".into(),
        "--cpus".into(),
        "2".into(),
        "-v".into(),
        format!("{}:/space", dir.to_string_lossy()),
        "-w".into(),
        "/space".into(),
        "--add-host".into(),
        "host.docker.internal:host-gateway".into(),
    ];
    #[cfg(unix)]
    if !own {
        // Files the container writes stay the user's, not root's.
        let uid = std::fs::metadata(&dir)
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .unwrap_or(1000);
        let gid = std::fs::metadata(&dir)
            .map(|m| std::os::unix::fs::MetadataExt::gid(&m))
            .unwrap_or(1000);
        a.extend(["--user".into(), format!("{uid}:{gid}")]);
    }
    let has_port = spec.runner.has_ui && !spec.setup;
    if has_port {
        a.extend([
            "-p".into(),
            format!("127.0.0.1:{}:{}", spec.port, spec.port),
        ]);
    } else if !spec.network && !spec.setup {
        a.extend(["--network".into(), "none".into()]);
    }
    let inside = Path::new("/space");
    for (k, v) in env(
        spec,
        inside,
        "host.docker.internal",
        None,
        (spec.port, spec.api_port),
    ) {
        if k == "PATH" && !own {
            continue;
        }
        if own && (k.starts_with("UV_") || k == "HOME" || k.starts_with("npm_")) {
            continue;
        }
        a.extend(["-e".into(), format!("{k}={v}")]);
    }
    if !own {
        // Python and Node in a stock image: their environment lives apart from a native one.
        a.extend([
            "-e".into(),
            "UV_PROJECT_ENVIRONMENT=/space/.spaces/docker-venv".into(),
            "-e".into(),
            "UV_PYTHON_PREFERENCE=managed".into(),
            "-e".into(),
            "UV_PYTHON_DOWNLOADS=automatic".into(),
            "-e".into(),
            "UV_PYTHON_INSTALL_DIR=/space/.spaces/docker-python".into(),
            "-e".into(),
            "HOME=/space/.spaces/home".into(),
        ]);
        a.push(spec.runner.docker_image().into());
        a.extend(filled(spec, spec.port));
    } else {
        let image = if dir.join("Dockerfile").is_file() {
            image_name(spec.slug)
        } else if !spec.manifest.image.is_empty() {
            spec.manifest.image.clone()
        } else {
            bail!("el space de Docker necesita un Dockerfile o «image» en space.json");
        };
        a.push(image);
        if !spec.manifest.run.command.is_empty() {
            a.extend(filled(spec, spec.port));
        }
    }
    Ok(Launch {
        program: exe,
        args: a,
        env: vec![],
        cwd: dir,
        bridged: false,
        forward: false,
        container: Some(if spec.setup {
            format!("{name}-setup")
        } else {
            name
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_profile_limits() {
        let p = mac_profile(
            Path::new("/Users/a"),
            Path::new("/Users/a/Spaces/demo"),
            &[PathBuf::from("/opt/homebrew/bin/uv")],
            48100,
            47992,
            false,
        );
        assert!(p.contains("(deny network*)"));
        assert!(p.contains("localhost:48100"));
        assert!(p.contains("localhost:47992"));
        assert!(p.contains("(subpath \"/Users/a/Spaces/demo\")"));
        // A tool runs without a port.
        let p = mac_profile(
            Path::new("/Users/a"),
            Path::new("/Users/a/t"),
            &[],
            0,
            47992,
            false,
        );
        assert!(p.contains("(deny network*)"));
        assert!(p.contains("localhost:47992"));
        assert!(!p.contains("localhost:0"));
        let p = mac_profile(Path::new("/x"), Path::new("/x/\"q\""), &[], 1, 2, true);
        assert!(!p.contains("(deny network*)"));
        assert!(p.contains("\\\"q\\\""));
    }

    #[test]
    fn mac_profile_lets_paths_resolve() {
        let p = mac_profile(
            Path::new("/Users/a"),
            Path::new("/Users/a/Documents/Spaces/demo"),
            &[PathBuf::from("/Users/a/.spaces/python")],
            48100,
            47992,
            false,
        );
        let line = p
            .lines()
            .find(|l| l.starts_with("(allow file-read-metadata"))
            .unwrap();
        for d in [
            "/Users/a/.spaces",
            "/Users/a/Documents",
            "/Users/a/Documents/Spaces",
        ] {
            assert!(line.contains(&format!("(literal \"{d}\")")), "{d}");
            // Only its metadata: never a folder's list of files or what is in it.
            assert!(!p
                .lines()
                .any(|l| l.starts_with("(allow file-read* ") && l.contains(&format!("\"{d}\""))));
        }
        assert!(!line.contains("subpath"));
    }

    #[test]
    fn mac_profile_closes_the_other_spaces() {
        let p = mac_profile(
            Path::new("/Users/a"),
            Path::new("/Users/Shared/Spaces/demo"),
            &[],
            48100,
            47992,
            false,
        );
        let deny = p
            .find("(deny file-read* (subpath \"/Users/Shared/Spaces\"))")
            .unwrap();
        // The last rule that matches wins: the space's own folder comes after.
        let allow = p.find("(allow file-read* ").unwrap();
        assert!(deny < allow);
        assert!(p[allow..].contains("(subpath \"/Users/Shared/Spaces/demo\")"));
    }

    #[test]
    fn env_is_clean() {
        std::env::set_var("SECRET_TOKEN_FOR_TEST", "x");
        let m = Manifest::default();
        let r = crate::runners::get("gradio").unwrap();
        let spec = Spec {
            slug: "demo",
            dir: Path::new("/s/demo"),
            runner: r,
            manifest: &m,
            command: vec!["x".into()],
            port: 48100,
            network: false,
            api_port: 47992,
            token: "tok".into(),
            setup: false,
        };
        let e = env(
            &spec,
            Path::new("/s/demo"),
            "127.0.0.1",
            None,
            (48100, 47992),
        );
        assert!(!e.iter().any(|(k, _)| k == "SECRET_TOKEN_FOR_TEST"));
        assert!(e.iter().any(|(k, v)| k == "SPACES_TOKEN" && v == "tok"));
        assert!(e
            .iter()
            .any(|(k, v)| k == "SPACES_API_URL" && v == "http://127.0.0.1:47992/v1"));
        assert!(e.iter().any(|(k, v)| k == "HOME" && v.contains(".spaces")));
    }
}
