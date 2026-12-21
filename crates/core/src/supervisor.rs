//! Runs, watches and stops spaces. One `Instance` per space that was started: its state, its
//! logs (in memory and in `~/.spaces/run/<slug>/output.log`) and how to stop it.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sha2::Digest;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use crate::bridge::{self, Conns, Frame};
use crate::manifest::Manifest;
use crate::runners::{self, Family, Runner};
use crate::sandbox::{self, Backend, Launch, Spec};
use crate::store::Store;
use crate::{approvals, modelapi, settings, statics, util};

const MAX_LOG_LINES: usize = 3000;
const SETUP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const START_TIMEOUT: Duration = Duration::from_secs(180);
const TOOL_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default)]
pub struct State {
    /// "stopped" | "setup" | "starting" | "running" | "error"
    pub status: String,
    pub port: u16,
    pub backend: String,
    pub network: bool,
    pub started: String,
    pub error: String,
    pub pid: u32,
}

pub struct Instance {
    pub slug: String,
    pub state: Mutex<State>,
    logs: Mutex<VecDeque<String>>,
    partial: Mutex<String>,
    stop_tx: Mutex<Option<watch::Sender<bool>>>,
    generation: Mutex<u64>,
}

impl Instance {
    fn new(slug: &str) -> Instance {
        Instance {
            slug: slug.to_string(),
            state: Mutex::new(State {
                status: "stopped".into(),
                ..Default::default()
            }),
            logs: Mutex::new(VecDeque::new()),
            partial: Mutex::new(String::new()),
            stop_tx: Mutex::new(None),
            generation: Mutex::new(0),
        }
    }

    pub fn log(&self, line: &str) {
        let line = util::clip(line.trim_end_matches(['\r', '\n']), 2000);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_file(&self.slug))
        {
            use std::io::Write;
            let _ = writeln!(f, "{line}");
        }
        let mut l = self.logs.lock().unwrap();
        l.push_back(line);
        while l.len() > MAX_LOG_LINES {
            l.pop_front();
        }
    }

    /// Output from a process: split into lines, keeping the unfinished one for later.
    fn output(&self, prefix: &str, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let mut p = self.partial.lock().unwrap();
        p.push_str(&text);
        while let Some(i) = p.find('\n') {
            let line: String = p.drain(..=i).collect();
            drop(p);
            self.log(&format!("{prefix}{}", line.trim_end()));
            p = self.partial.lock().unwrap();
        }
        if p.len() > 8000 {
            let line: String = std::mem::take(&mut *p);
            drop(p);
            self.log(&format!("{prefix}{line}"));
        }
    }

    pub fn tail(&self, n: usize) -> Vec<String> {
        let l = self.logs.lock().unwrap();
        l.iter().skip(l.len().saturating_sub(n)).cloned().collect()
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap());
    }

    pub fn snapshot(&self) -> State {
        self.state.lock().unwrap().clone()
    }
}

fn log_file(slug: &str) -> PathBuf {
    let d = sandbox::run_dir(slug);
    let _ = std::fs::create_dir_all(&d);
    d.join("output.log")
}

#[derive(Default)]
pub struct Supervisor {
    instances: Mutex<HashMap<String, Arc<Instance>>>,
}

pub fn get() -> &'static Supervisor {
    static S: OnceLock<Supervisor> = OnceLock::new();
    S.get_or_init(Supervisor::default)
}

impl Supervisor {
    pub fn instance(&self, slug: &str) -> Arc<Instance> {
        self.instances
            .lock()
            .unwrap()
            .entry(slug.to_string())
            .or_insert_with(|| Arc::new(Instance::new(slug)))
            .clone()
    }

    pub fn find(&self, slug: &str) -> Option<Arc<Instance>> {
        self.instances.lock().unwrap().get(slug).cloned()
    }

    pub fn state(&self, slug: &str) -> State {
        self.find(slug).map(|i| i.snapshot()).unwrap_or(State {
            status: "stopped".into(),
            ..Default::default()
        })
    }

    pub fn running(&self) -> Vec<String> {
        self.instances
            .lock()
            .unwrap()
            .values()
            .filter(|i| {
                matches!(
                    i.snapshot().status.as_str(),
                    "running" | "starting" | "setup"
                )
            })
            .map(|i| i.slug.clone())
            .collect()
    }

    pub fn forget(&self, slug: &str) {
        self.instances.lock().unwrap().remove(slug);
    }
}

/// What a run needs to know, read once.
struct Ctx {
    manifest: Manifest,
    runner: &'static Runner,
    backend: Backend,
    network: bool,
    port: u16,
    dir: PathBuf,
}

/// Prepares a run: checks the kind, the backend and the permissions, picks the port.
fn context(store: &Store, slug: &str, inst: &Instance) -> Result<Ctx> {
    let mut manifest = store.manifest(slug)?;
    let runner = runners::get(&manifest.kind).ok_or_else(|| anyhow!("tipo desconocido"))?;
    let s = settings::load();
    let backend = sandbox::backend_for(runner, &s.isolation);
    let grant = approvals::grant(slug);
    if runner.family == Family::Docker && !grant.docker {
        approvals::request(
            slug,
            "docker",
            "Este space corre en un contenedor de Docker.",
        )?;
        bail!("needs_approval:docker");
    }
    let network = manifest.permissions.network && grant.network;
    if manifest.permissions.network && !grant.network {
        approvals::request(slug, "network", "space.json pide acceso a internet.")?;
        inst.log(
            "[spaces] space.json pide internet: queda sin red hasta que lo apruebes en la app.",
        );
    }
    // The port: the manifest's, or a free one (saved so it stays the same).
    let mut port = manifest.run.port;
    let taken = port == 0 || std::net::TcpListener::bind(("127.0.0.1", port)).is_err();
    if taken && runner.has_ui {
        let old = port;
        port = store.free_port(&[port]);
        manifest.run.port = port;
        store.save_manifest(&manifest)?;
        if old != 0 {
            inst.log(&format!(
                "[spaces] el puerto {old} está ocupado: este space ahora usa el {port}"
            ));
        }
    }
    let dir = store.dir(slug)?;
    Ok(Ctx {
        manifest,
        runner,
        backend,
        network,
        port,
        dir,
    })
}

// ---------- processes ----------

#[allow(clippy::large_enum_variant)]
enum Proc {
    Tokio(tokio::process::Child),
    #[cfg(windows)]
    Ac(Arc<crate::winsandbox::AcChild>),
}

struct Spawned {
    proc: Proc,
    stdin: Option<Box<dyn AsyncWrite + Unpin + Send>>,
    stdout: Option<Box<dyn AsyncRead + Unpin + Send>>,
    stderr: Option<Box<dyn AsyncRead + Unpin + Send>>,
}

impl Proc {
    fn pid(&self) -> u32 {
        match self {
            Proc::Tokio(c) => c.id().unwrap_or(0),
            #[cfg(windows)]
            Proc::Ac(c) => c.pid,
        }
    }

    async fn wait(&mut self) -> i32 {
        match self {
            Proc::Tokio(c) => c.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1),
            #[cfg(windows)]
            Proc::Ac(c) => {
                let c = c.clone();
                tokio::task::spawn_blocking(move || c.wait_blocking())
                    .await
                    .unwrap_or(-1)
            }
        }
    }

    async fn kill(&mut self) {
        match self {
            Proc::Tokio(c) => {
                #[cfg(unix)]
                if let Some(pid) = c.id() {
                    // The whole group: the sandbox and everything the space started.
                    signal_group(pid, libc::SIGTERM);
                    if tokio::time::timeout(Duration::from_secs(4), c.wait())
                        .await
                        .is_ok()
                    {
                        return;
                    }
                    signal_group(pid, libc::SIGKILL);
                }
                let _ = c.kill().await;
            }
            #[cfg(windows)]
            Proc::Ac(c) => c.kill(),
        }
    }
}

/// Signals the process group that `pid` leads (every child is spawned with `process_group(0)`).
/// Called directly, not through the `kill` command: older procps versions (Ubuntu 22.04) parse
/// `kill -TERM -<pid>` differently, and a wrong target here could reach Spaces itself.
#[cfg(unix)]
fn signal_group(pid: u32, sig: libc::c_int) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid <= 1 {
        return;
    }
    // SAFETY: plain syscall; a negative pid names the group whose id is `pid`, never others.
    unsafe {
        libc::kill(-pid, sig);
    }
}

fn spawn(l: &Launch) -> Result<Spawned> {
    #[cfg(windows)]
    if l.appcontainer.is_some() {
        let (child, (si, so, se)) = crate::winsandbox::spawn(l)?;
        return Ok(Spawned {
            proc: Proc::Ac(Arc::new(child)),
            stdin: Some(Box::new(tokio::fs::File::from_std(si))),
            stdout: Some(Box::new(tokio::fs::File::from_std(so))),
            stderr: Some(Box::new(tokio::fs::File::from_std(se))),
        });
    }
    let mut cmd = util::tokio_command(&l.program);
    cmd.args(&l.args)
        .current_dir(&l.cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if l.container.is_none() {
        // The sandbox gets only what Spaces gives it (Docker keeps the user's env: it needs its
        // own config to reach the daemon, and nothing of it enters the container).
        cmd.env_clear();
        if l.env.is_empty() {
            cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        }
        cmd.envs(l.env.iter().map(|(k, v)| (k, v)));
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut c = cmd
        .spawn()
        .map_err(|e| anyhow!("no pude iniciar {}: {e}", l.program.display()))?;
    Ok(Spawned {
        stdin: c.stdin.take().map(|s| Box::new(s) as _),
        stdout: c.stdout.take().map(|s| Box::new(s) as _),
        stderr: c.stderr.take().map(|s| Box::new(s) as _),
        proc: Proc::Tokio(c),
    })
}

/// A started process, its output going to the instance's log.
struct Running {
    proc: Proc,
    /// Frames to the bridge (bridged launches).
    to_bridge: Option<mpsc::UnboundedSender<Frame>>,
    /// The bridge said the child exited (bridged launches).
    exit_rx: Option<mpsc::Receiver<i32>>,
    /// Lines the child printed on stdout (only for tools).
    stdout_rx: Option<mpsc::UnboundedReceiver<Vec<u8>>>,
    container: Option<String>,
    listener: Option<tokio::task::JoinHandle<()>>,
}

/// Starts a launch and wires its output. `capture_stdout` keeps stdout apart (tool calls).
async fn start_proc(
    inst: &Arc<Instance>,
    l: Launch,
    port: u16,
    capture_stdout: bool,
) -> Result<Running> {
    let mut sp = spawn(&l)?;
    let pid = sp.proc.pid();
    inst.set(|s| s.pid = pid);
    let (out_tx, out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let mut stdout_rx = if capture_stdout { Some(out_rx) } else { None };
    if let Some(mut se) = sp.stderr.take() {
        let i = inst.clone();
        tokio::spawn(async move {
            let mut b = vec![0u8; 8192];
            while let Ok(n) = se.read(&mut b).await {
                if n == 0 {
                    break;
                }
                i.output("", &b[..n]);
            }
        });
    }
    if !l.bridged {
        if let Some(mut so) = sp.stdout.take() {
            let i = inst.clone();
            let tx = out_tx.clone();
            tokio::spawn(async move {
                let mut b = vec![0u8; 8192];
                while let Ok(n) = so.read(&mut b).await {
                    if n == 0 {
                        break;
                    }
                    if capture_stdout {
                        let _ = tx.send(b[..n].to_vec());
                    } else {
                        i.output("", &b[..n]);
                    }
                }
            });
        }
        let mut stdin = sp.stdin.take();
        if capture_stdout {
            // Kept for the caller through a channel.
            let (tx, mut rx) = mpsc::unbounded_channel::<Frame>();
            tokio::spawn(async move {
                while let Some(f) = rx.recv().await {
                    if let Some(w) = stdin.as_mut() {
                        if f.kind == bridge::STDIN_EOF {
                            let _ = w.shutdown().await;
                            stdin = None;
                        } else if w.write_all(&f.data).await.is_err() {
                            stdin = None;
                        } else {
                            let _ = w.flush().await;
                        }
                    }
                }
            });
            return Ok(Running {
                proc: sp.proc,
                to_bridge: Some(tx),
                exit_rx: None,
                stdout_rx,
                container: l.container,
                listener: None,
            });
        }
        drop(stdin);
        return Ok(Running {
            proc: sp.proc,
            to_bridge: None,
            exit_rx: None,
            stdout_rx: None,
            container: l.container,
            listener: None,
        });
    }

    // Bridged: one pipe carries everything.
    let (to_tx, mut to_rx) = mpsc::unbounded_channel::<Frame>();
    let mut stdin = sp
        .stdin
        .take()
        .ok_or_else(|| anyhow!("el puente no tiene stdin"))?;
    tokio::spawn(async move {
        while let Some(f) = to_rx.recv().await {
            if bridge::write_frame(&mut stdin, &f).await.is_err() {
                break;
            }
        }
    });
    let conns = Conns::default();
    let (exit_tx, exit_rx) = mpsc::channel::<i32>(1);
    let mut so = sp
        .stdout
        .take()
        .ok_or_else(|| anyhow!("el puente no tiene stdout"))?;
    {
        let inst = inst.clone();
        let conns = conns.clone();
        let to_tx = to_tx.clone();
        let api_port = modelapi::port();
        tokio::spawn(async move {
            while let Ok(Some(f)) = bridge::read_frame(&mut so).await {
                match f.kind {
                    bridge::STDOUT => {
                        if capture_stdout {
                            let _ = out_tx.send(f.data);
                        } else {
                            inst.output("", &f.data);
                        }
                    }
                    bridge::STDERR => inst.output("", &f.data),
                    bridge::EXIT => {
                        let code = f
                            .data
                            .get(..4)
                            .map(|b| i32::from_be_bytes(b.try_into().unwrap()))
                            .unwrap_or(-1);
                        let _ = exit_tx.try_send(code);
                    }
                    bridge::DATA => conns.deliver(f.id, Some(f.data)),
                    bridge::CLOSE => conns.deliver(f.id, None),
                    bridge::API_OPEN => {
                        // The space opened a connection to the models API.
                        let id = f.id;
                        let conns = conns.clone();
                        let tx = to_tx.clone();
                        let (btx, brx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
                        conns.insert(id, btx);
                        tokio::spawn(async move {
                            match tokio::net::TcpStream::connect(("127.0.0.1", api_port)).await {
                                Ok(s) => {
                                    bridge::pump_with_backlog(s, id, tx, conns, brx, Vec::new())
                                }
                                Err(_) => {
                                    conns.remove(id);
                                    let _ = tx.send(Frame::new(bridge::CLOSE, id, Vec::new()));
                                }
                            }
                        });
                    }
                    _ => {}
                }
            }
            conns.close_all();
        });
    }
    // Connections from outside to the space's port, through the bridge.
    let mut listener = None;
    if l.forward && port != 0 && !capture_stdout {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| anyhow!("el puerto {port} está ocupado: {e}"))?;
        let to_tx = to_tx.clone();
        let conns = conns.clone();
        listener = Some(tokio::spawn(async move {
            let mut next: u32 = 1;
            while let Ok((s, _)) = l.accept().await {
                let id = next;
                next = next.wrapping_add(2);
                let _ = to_tx.send(Frame::new(bridge::OPEN, id, Vec::new()));
                bridge::pump(s, id, to_tx.clone(), conns.clone());
            }
        }));
    }
    if !capture_stdout {
        stdout_rx = None;
    }
    Ok(Running {
        proc: sp.proc,
        to_bridge: Some(to_tx),
        exit_rx: Some(exit_rx),
        stdout_rx,
        container: l.container,
        listener,
    })
}

impl Running {
    async fn wait(&mut self) -> i32 {
        let code = if let Some(rx) = self.exit_rx.as_mut() {
            tokio::select! {
                c = rx.recv() => c.unwrap_or(-1),
                c = self.proc.wait() => c,
            }
        } else {
            self.proc.wait().await
        };
        if let Some(h) = self.listener.take() {
            h.abort();
        }
        code
    }

    async fn stop(&mut self) {
        if let Some(name) = &self.container {
            if let Some(d) = sandbox::docker_path() {
                let _ = tokio::time::timeout(
                    Duration::from_secs(15),
                    util::tokio_command(d)
                        .args(["stop", "-t", "5", name])
                        .status(),
                )
                .await;
            }
        }
        self.proc.kill().await;
        if let Some(h) = self.listener.take() {
            h.abort();
        }
    }
}

// ---------- setup ----------

/// A fingerprint of what the setup depends on: when it changes, the setup runs again.
fn setup_key(ctx: &Ctx, setup: &[String]) -> String {
    let mut h = sha2::Sha256::new();
    h.update(ctx.backend.name());
    h.update(setup.join("\0"));
    for f in [
        "pyproject.toml",
        "uv.lock",
        "requirements.txt",
        "package.json",
        "package-lock.json",
        "Dockerfile",
        ".python-version",
    ] {
        if let Ok(b) = std::fs::read(ctx.dir.join(f)) {
            h.update(f);
            h.update(&b);
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn setup_marker(slug: &str) -> PathBuf {
    sandbox::run_dir(slug).join("setup.key")
}

/// Installs a Python build uv can use, outside any sandbox (only uv itself runs).
async fn ensure_python(inst: &Instance, dir: &Path) -> Result<()> {
    let uv = util::which("uv").ok_or_else(|| anyhow!("no_uv"))?;
    let pd = sandbox::python_dir();
    std::fs::create_dir_all(&pd)?;
    let found = util::tokio_command(&uv)
        .args(["python", "find"])
        .current_dir(dir)
        .env("UV_PYTHON_INSTALL_DIR", &pd)
        .env("UV_PYTHON_PREFERENCE", "only-managed")
        .env("UV_PYTHON_DOWNLOADS", "never")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if found {
        return Ok(());
    }
    inst.log("[spaces] instalando Python con uv (una sola vez para todos los spaces)…");
    let out = util::tokio_command(&uv)
        // 3.12: the version with wheels for almost everything; no shims in the user's PATH.
        .args(["python", "install", "3.12", "--no-bin"])
        .current_dir(dir)
        .env("UV_PYTHON_INSTALL_DIR", &pd)
        .env("UV_PYTHON_PREFERENCE", "only-managed")
        .env("UV_NO_PROGRESS", "1")
        .output()
        .await?;
    inst.output("", &out.stderr);
    if !out.status.success() {
        bail!("uv no pudo instalar Python");
    }
    Ok(())
}

/// Runs the setup when it is needed (first run or its inputs changed).
async fn setup(inst: &Arc<Instance>, ctx: &Ctx, token: &str) -> Result<()> {
    let setup = ctx.runner.setup_template(&ctx.manifest);
    let own_docker = ctx.runner.family == Family::Docker;
    let has_dockerfile = ctx.dir.join("Dockerfile").is_file();
    if setup.is_empty() && !(own_docker && has_dockerfile) {
        return Ok(());
    }
    let key = setup_key(ctx, &setup);
    if std::fs::read_to_string(setup_marker(&ctx.manifest.slug))
        .ok()
        .as_deref()
        == Some(key.as_str())
    {
        return Ok(());
    }
    inst.set(|s| s.status = "setup".into());
    // A setup the AI changed may not download things without the internet permission.
    let downloads = ctx.runner.default_setup(&ctx.manifest) || ctx.network;
    if own_docker {
        let d = sandbox::docker_path().ok_or_else(|| anyhow!("no_docker"))?;
        inst.log("[spaces] docker build…");
        let l = Launch {
            program: d,
            args: vec![
                "build".into(),
                "-t".into(),
                sandbox::image_name(&ctx.manifest.slug),
                ctx.dir.to_string_lossy().into_owned(),
            ],
            cwd: ctx.dir.clone(),
            container: Some(String::new()),
            ..Default::default()
        };
        let mut r = start_proc(inst, l, 0, false).await?;
        let code = tokio::time::timeout(SETUP_TIMEOUT, r.wait())
            .await
            .map_err(|_| anyhow!("docker build tardó demasiado"))?;
        if code != 0 {
            bail!("docker build terminó con error ({code})");
        }
    } else {
        if ctx.runner.family == Family::Python && ctx.backend != Backend::Docker {
            ensure_python(inst, &ctx.dir).await?;
        }
        inst.log(&format!("[spaces] preparando: {}", setup.join(" ")));
        let spec = Spec {
            slug: &ctx.manifest.slug,
            dir: &ctx.dir,
            runner: ctx.runner,
            manifest: &ctx.manifest,
            command: setup.clone(),
            port: ctx.port,
            network: ctx.network,
            api_port: modelapi::port(),
            token: token.to_string(),
            setup: downloads,
        };
        let l = sandbox::launch(&spec, ctx.backend)?;
        let mut r = start_proc(inst, l, 0, false).await?;
        let code = tokio::time::timeout(SETUP_TIMEOUT, r.wait())
            .await
            .map_err(|_| anyhow!("la preparación tardó demasiado"))?;
        if code != 0 {
            bail!("la preparación terminó con error ({code})");
        }
    }
    util::write_atomic(&setup_marker(&ctx.manifest.slug), key.as_bytes(), false)?;
    inst.log("[spaces] listo");
    Ok(())
}

// ---------- run / stop ----------

/// Starts a space (setup first if needed) and returns once it answers or fails.
pub async fn run(store: &Store, slug: &str) -> Result<State> {
    let inst = get().instance(slug);
    {
        let st = inst.snapshot();
        if matches!(st.status.as_str(), "running" | "starting" | "setup") {
            return Ok(st);
        }
    }
    let ctx = match context(store, slug, &inst) {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            if !msg.starts_with("needs_approval") {
                inst.set(|s| {
                    s.status = "error".into();
                    s.error = msg.clone();
                });
            }
            return Err(e);
        }
    };
    let generation = {
        let mut g = inst.generation.lock().unwrap();
        *g += 1;
        *g
    };
    let _ = std::fs::write(log_file(slug), b"");
    inst.logs.lock().unwrap().clear();
    let (stop_tx, stop_rx) = watch::channel(false);
    *inst.stop_tx.lock().unwrap() = Some(stop_tx);
    inst.set(|s| {
        *s = State {
            status: "starting".into(),
            port: ctx.port,
            backend: if ctx.runner.family == Family::Static {
                "spaces".into()
            } else {
                ctx.backend.name().into()
            },
            network: ctx.network,
            started: chrono::Local::now().to_rfc3339(),
            ..Default::default()
        }
    });
    inst.log(&format!(
        "[spaces] {} ({}) · {}",
        ctx.manifest.name,
        ctx.manifest.kind,
        if ctx.network {
            "con internet"
        } else {
            "sin internet"
        }
    ));
    let token = modelapi::register(slug);

    if ctx.runner.family == Family::Static {
        let r = statics::start(slug, &ctx.dir, ctx.port, ctx.network, stop_rx).await;
        return match r {
            Ok(()) => {
                inst.set(|s| s.status = "running".into());
                inst.log(&format!("[spaces] en http://127.0.0.1:{}/", ctx.port));
                Ok(inst.snapshot())
            }
            Err(e) => fail(&inst, e),
        };
    }

    if let Err(e) = sandbox::available(ctx.backend) {
        return fail(&inst, anyhow!("{e}"));
    }
    if let Err(e) = setup(&inst, &ctx, &token).await {
        return fail(&inst, e);
    }
    if !ctx.runner.has_ui {
        // A tool has no process to keep: it starts per call.
        inst.set(|s| s.status = "running".into());
        inst.log("[spaces] herramienta lista: se ejecuta en cada llamada");
        return Ok(inst.snapshot());
    }
    inst.set(|s| s.status = "starting".into());
    let spec = Spec {
        slug,
        dir: &ctx.dir,
        runner: ctx.runner,
        manifest: &ctx.manifest,
        command: ctx.runner.command_template(&ctx.manifest),
        port: ctx.port,
        network: ctx.network,
        api_port: modelapi::port(),
        token: token.clone(),
        setup: false,
    };
    let l = match sandbox::launch(&spec, ctx.backend) {
        Ok(l) => l,
        Err(e) => return fail(&inst, e),
    };
    let mut running = match start_proc(&inst, l, ctx.port, false).await {
        Ok(r) => r,
        Err(e) => return fail(&inst, e),
    };
    // Watch it: when it exits, say so; when asked to stop, stop it.
    let (ready_tx, mut ready_rx) = mpsc::channel::<std::result::Result<(), String>>(2);
    {
        let inst = inst.clone();
        let slug = slug.to_string();
        let mut stop_rx = stop_rx.clone();
        let ready_tx = ready_tx.clone();
        tokio::spawn(async move {
            tokio::select! {
                code = running.wait() => {
                    let current = *inst.generation.lock().unwrap() == generation;
                    if current {
                        let msg = format!("el proceso terminó (código {code})");
                        inst.log(&format!("[spaces] {msg}"));
                        inst.set(|s| {
                            if s.status != "stopped" {
                                s.status = if code == 0 { "stopped".into() } else { "error".into() };
                                s.error = if code == 0 { String::new() } else { msg.clone() };
                            }
                            s.pid = 0;
                        });
                        let _ = ready_tx.send(Err(msg)).await;
                    }
                }
                _ = stop_rx.changed() => {
                    running.stop().await;
                    inst.log("[spaces] detenido");
                }
            }
            modelapi::unregister(&slug);
        });
    }
    // Wait until it answers on its port.
    {
        let port = ctx.port;
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + START_TIMEOUT;
            while tokio::time::Instant::now() < deadline {
                if answers(port).await {
                    let _ = ready_tx.send(Ok(())).await;
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let _ = ready_tx
                .send(Err(format!(
                    "no respondió en el puerto {port} en {} s",
                    START_TIMEOUT.as_secs()
                )))
                .await;
        });
    }
    match ready_rx.recv().await {
        Some(Ok(())) => {
            inst.set(|s| s.status = "running".into());
            inst.log(&format!("[spaces] en http://127.0.0.1:{}/", ctx.port));
            Ok(inst.snapshot())
        }
        Some(Err(e)) => {
            stop(slug).await;
            fail(&inst, anyhow!(e))
        }
        None => fail(&inst, anyhow!("el space no arrancó")),
    }
}

fn fail(inst: &Arc<Instance>, e: anyhow::Error) -> Result<State> {
    let msg = e.to_string();
    inst.log(&format!("[spaces] error: {msg}"));
    inst.set(|s| {
        s.status = "error".into();
        s.error = msg.clone();
        s.pid = 0;
    });
    modelapi::unregister(&inst.slug);
    Err(e)
}

/// Does something answer HTTP on this port?
pub async fn answers(port: u16) -> bool {
    let Ok(Ok(mut s)) = tokio::time::timeout(
        Duration::from_millis(800),
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    else {
        return false;
    };
    let req = format!("HEAD / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).await.is_err() {
        return false;
    }
    let mut b = [0u8; 12];
    matches!(
        tokio::time::timeout(Duration::from_secs(3), s.read(&mut b)).await,
        Ok(Ok(n)) if n >= 5 && &b[..5] == b"HTTP/"
    )
}

/// Stops a space (no-op when it isn't running).
pub async fn stop(slug: &str) {
    let Some(inst) = get().find(slug) else {
        return;
    };
    {
        let mut g = inst.generation.lock().unwrap();
        *g += 1;
    }
    let tx = inst.stop_tx.lock().unwrap().take();
    if let Some(tx) = tx {
        let _ = tx.send(true);
    }
    inst.set(|s| {
        s.status = "stopped".into();
        s.pid = 0;
        s.error.clear();
    });
    modelapi::unregister(slug);
    // Give the process a moment to go.
    tokio::time::sleep(Duration::from_millis(300)).await;
}

pub async fn stop_all() {
    for slug in get().running() {
        stop(&slug).await;
    }
}

// ---------- tools ----------

/// Calls a function of a space (type `tool`, or any space that declares `tools`).
pub async fn call_tool(store: &Store, slug: &str, tool: &str, args: &Value) -> Result<Value> {
    let inst = get().instance(slug);
    let ctx = context(store, slug, &inst)?;
    if !ctx.manifest.tools.iter().any(|t| t.name == tool) {
        bail!("el space «{slug}» no declara la tool «{tool}» en space.json");
    }
    let token = modelapi::register(slug);
    let r = async {
        if let Err(e) = sandbox::available(ctx.backend) {
            bail!("{e}");
        }
        setup(&inst, &ctx, &token).await?;
        let command = if ctx.runner.has_ui {
            // A space with an interface that also declares tools: `tool.py` by convention.
            vec![
                "uv".into(),
                "run".into(),
                "--no-sync".into(),
                "python".into(),
                "tool.py".into(),
            ]
        } else {
            ctx.runner.command_template(&ctx.manifest)
        };
        let spec = Spec {
            slug,
            dir: &ctx.dir,
            runner: runners::get("tool").unwrap(),
            manifest: &ctx.manifest,
            command,
            port: 0,
            network: ctx.network,
            api_port: modelapi::port(),
            token: token.clone(),
            setup: false,
        };
        let l = sandbox::launch(&spec, ctx.backend)?;
        let mut running = start_proc(&inst, l, 0, true).await?;
        let line = json!({"tool": tool, "args": args}).to_string() + "\n";
        if let Some(tx) = &running.to_bridge {
            let _ = tx.send(Frame::new(bridge::STDIN, 0, line.into_bytes()));
            let _ = tx.send(Frame::new(bridge::STDIN_EOF, 0, Vec::new()));
        }
        let mut rx = running
            .stdout_rx
            .take()
            .ok_or_else(|| anyhow!("sin salida"))?;
        let read = async {
            let mut buf: Vec<u8> = vec![];
            while let Some(chunk) = rx.recv().await {
                buf.extend(chunk);
                if let Some(i) = buf.iter().position(|b| *b == b'\n') {
                    return Some(buf[..i].to_vec());
                }
                if buf.len() > 4 * 1024 * 1024 {
                    return None;
                }
            }
            (!buf.is_empty()).then_some(buf)
        };
        let out = tokio::time::timeout(TOOL_TIMEOUT, read).await;
        running.stop().await;
        let line = out
            .map_err(|_| anyhow!("la tool tardó más de {} s", TOOL_TIMEOUT.as_secs()))?
            .ok_or_else(|| anyhow!("la tool no devolvió nada (mirá los logs)"))?;
        let v: Value = serde_json::from_slice(&line).map_err(|_| {
            anyhow!(
                "la tool no devolvió JSON: {}",
                util::clip(&String::from_utf8_lossy(&line), 300)
            )
        })?;
        if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
            bail!("{e}");
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
    .await;
    if get().state(slug).status != "running" {
        modelapi::unregister(slug);
    }
    r
}

/// State as JSON for the API.
pub fn public_state(slug: &str) -> Value {
    let st = get().state(slug);
    json!({
        "status": st.status,
        "port": st.port,
        "backend": st.backend,
        "network": st.network,
        "started": st.started,
        "error": st.error,
        "pid": st.pid,
        "url": if st.status == "running" && st.port != 0 { format!("http://127.0.0.1:{}/", st.port) } else { String::new() },
    })
}

/// The last log lines of a space (memory, or the file of the last run).
pub fn logs(slug: &str, n: usize) -> Vec<String> {
    if let Some(i) = get().find(slug) {
        let t = i.tail(n);
        if !t.is_empty() {
            return t;
        }
    }
    std::fs::read_to_string(log_file(slug))
        .map(|t| {
            let lines: Vec<&str> = t.lines().collect();
            lines[lines.len().saturating_sub(n)..]
                .iter()
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}
