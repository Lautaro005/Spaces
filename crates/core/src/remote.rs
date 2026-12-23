//! Remote access: Spaces' MCP server by URL for AIs that can't start a local command (Claude.ai,
//! ChatGPT, Manus and other agents on the web) — the same design as brain, AI WorkStudio and
//! OpenBlocks.
//!
//! - A second local listener on `127.0.0.1:47991` serves MCP over streamable HTTP (JSON
//!   responses, no SSE) and nothing else.
//! - A tunnel publishes it, chosen by the user: Tailscale Funnel (fixed URL on port 443, so it
//!   has no port, like brain's; one app of the family holds it at a time: see `funnel_holder`),
//!   ngrok, Cloudflare quick or named, or only this computer.
//!
//! Security: the URL carries a secret token (`https://…/<token>/mcp`); without it every request
//! gets 404. `Authorization: Bearer <token>` on `/mcp` works too. Regenerating the token cuts the
//! old URL at once. Read-only by default. The config lives in `~/.spaces/remote.json` (0600);
//! tunnel secrets reach the tunnel through environment variables, never the command line.
//! Spaces never downloads Tailscale or ngrok; `cloudflared` can be downloaded from Cloudflare's
//! GitHub release, checked against the SHA256 Cloudflare publishes.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use axum::body::Bytes;
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Digest;

use crate::util;

pub fn port() -> u16 {
    std::env::var("SPACES_REMOTE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(47991)
}

/// Tailscale Funnel port: 443, so the URL has no port (`https://<pc>.<tailnet>.ts.net/…`). The
/// other Funnel ports (8443, 10000) gave URLs that cloud AIs often couldn't reach.
pub const FUNNEL_PORT: u16 = 443;
/// This app's name in the family's claim file and in `funnel_taken:<app>`.
const ME: &str = "spaces";
/// How long a takeover waits for the other app to let go of the Funnel.
const TAKEOVER_WAIT: Duration = Duration::from_secs(20);
pub const MODES: &[&str] = &["local", "tailscale", "ngrok", "quick", "named"];

const CF_RELEASES: &str = "https://github.com/cloudflare/cloudflared/releases";
const CF_API: &str = "https://api.github.com/repos/cloudflare/cloudflared/releases/latest";

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub token: String,
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub read_only: bool,
    /// "local" | "tailscale" | "ngrok" | "quick" | "named"
    pub mode: String,
    /// Cloudflare named tunnel: the public hostname and the tunnel token.
    pub hostname: String,
    pub tunnel_token: String,
    pub ngrok_authtoken: String,
    pub ngrok_domain: String,
    pub keep_awake: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            token: String::new(),
            enabled: false,
            read_only: true,
            mode: "tailscale".into(),
            hostname: String::new(),
            tunnel_token: String::new(),
            ngrok_authtoken: String::new(),
            ngrok_domain: String::new(),
            keep_awake: true,
        }
    }
}

fn config_path() -> PathBuf {
    util::home_dir().join("remote.json")
}

fn new_token() -> String {
    util::token(32)
}

pub fn load() -> Config {
    let mut c: Config = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if c.token.is_empty() {
        c.token = new_token();
        let _ = save(&c);
    }
    c
}

fn save(c: &Config) -> Result<()> {
    util::write_atomic(
        &config_path(),
        serde_json::to_string_pretty(c)?.as_bytes(),
        true,
    )?;
    Ok(())
}

// ---------- runtime ----------

#[derive(Default)]
struct Rt {
    tunnel: Option<tokio::process::Child>,
    awake: Option<tokio::process::Child>,
    /// The public base URL the tunnel printed (or that we know for fixed hostnames).
    url: Option<String>,
    /// Tailscale asks to turn Funnel on in the account: the link it printed.
    action_url: Option<String>,
    /// A failure that retrying won't fix (no session, a wrong token…).
    fatal: Option<String>,
    logs: VecDeque<String>,
    error: String,
    listening: bool,
    /// Bumped on every start/stop, so an old supervisor loop knows it must end.
    generation: u64,
    installing: bool,
    /// When Spaces claimed the Tailscale URL (0 = it doesn't hold it).
    claimed_at: u64,
    /// The app of the family that took the Tailscale URL and so turned this access off.
    displaced_by: Option<String>,
}

fn rt() -> &'static Mutex<Rt> {
    static R: OnceLock<Mutex<Rt>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Rt::default()))
}

fn log(line: impl Into<String>) {
    let mut r = rt().lock().unwrap();
    // Tokens never reach the log: the tunnel only knows the port, and secrets go by env.
    r.logs.push_back(line.into().chars().take(400).collect());
    while r.logs.len() > 200 {
        r.logs.pop_front();
    }
}

fn brain_bin(name: &str) -> PathBuf {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    dirs::home_dir()
        .unwrap_or_default()
        .join(".brain")
        .join("data")
        .join("bin")
        .join(exe)
}

fn find_tool(bin: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    util::which(bin).or_else(|| extra.iter().find(|p| p.is_file()).cloned())
}

pub fn cloudflared_path() -> Option<PathBuf> {
    find_tool(
        "cloudflared",
        &[
            local_bin(),
            brain_bin("cloudflared"),
            PathBuf::from("/opt/homebrew/bin/cloudflared"),
            PathBuf::from("/usr/local/bin/cloudflared"),
        ],
    )
}

/// The program a mode needs, if it is installed.
pub fn tool_path(mode: &str) -> Option<PathBuf> {
    match mode {
        "tailscale" => find_tool(
            "tailscale",
            &[
                PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale"),
                PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe"),
            ],
        ),
        "ngrok" => find_tool(
            "ngrok",
            &[
                brain_bin("ngrok"),
                PathBuf::from("/opt/homebrew/bin/ngrok"),
                PathBuf::from("/usr/local/bin/ngrok"),
            ],
        ),
        "quick" | "named" => cloudflared_path(),
        _ => None,
    }
}

fn local_bin() -> PathBuf {
    util::home_dir().join("bin").join(if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    })
}

/// Why a mode can't start yet (a missing program or setting), as a code the UI translates.
pub fn missing(c: &Config) -> Option<&'static str> {
    match c.mode.as_str() {
        "local" => None,
        "tailscale" if tool_path("tailscale").is_none() => Some("no_tailscale"),
        "ngrok" if tool_path("ngrok").is_none() => Some("no_ngrok"),
        "ngrok" if c.ngrok_authtoken.trim().is_empty() => Some("no_ngrok_token"),
        "quick" | "named" if tool_path("quick").is_none() => Some("no_cloudflared"),
        "named" if c.tunnel_token.trim().is_empty() || c.hostname.trim().is_empty() => {
            Some("no_cf_named")
        }
        _ => None,
    }
}

fn clean_host(s: &str) -> String {
    s.trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The tunnel's command, with its secrets in the environment.
fn tunnel_command(c: &Config, exe: &std::path::Path) -> tokio::process::Command {
    let target = format!("http://127.0.0.1:{}", port());
    let mut cmd = util::tokio_command(exe);
    match c.mode.as_str() {
        // Foreground: the Funnel lives as long as the process.
        "tailscale" => {
            cmd.args(["funnel", &format!("--https={FUNNEL_PORT}"), &target]);
        }
        "ngrok" => {
            cmd.args(["http", &target, "--log", "stdout", "--log-format", "logfmt"]);
            let d = clean_host(&c.ngrok_domain);
            if !d.is_empty() {
                cmd.arg(format!("--url=https://{d}"));
            }
            cmd.env("NGROK_AUTHTOKEN", c.ngrok_authtoken.trim());
        }
        "named" => {
            cmd.args(["tunnel", "--no-autoupdate", "run"])
                .env("TUNNEL_TOKEN", c.tunnel_token.trim());
        }
        _ => {
            cmd.args(["tunnel", "--no-autoupdate", "--url", &target]);
        }
    }
    cmd
}

/// The first `https://…` in a line, cut at a space, quote or bracket.
fn https_in(line: &str) -> Option<String> {
    let i = line.find("https://")?;
    let url: String = line[i..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '|' | '<' | '>' | ')'))
        .collect();
    Some(url.trim_end_matches(['/', '.', ',']).to_string())
}

/// The public URL a tunnel prints, if this line has it.
pub fn url_in(line: &str, mode: &str) -> Option<String> {
    match mode {
        "tailscale" => https_in(line).filter(|u| u.contains(".ts.net")),
        "ngrok" => {
            if !(line.contains("started tunnel") || line.contains("obj=tunnels")) {
                return None;
            }
            let i = line.find("url=")?;
            let v: String = line[i + 4..]
                .chars()
                .take_while(|c| !c.is_whitespace())
                .collect();
            Some(v.trim_matches('"').to_string()).filter(|u| u.starts_with("https://"))
        }
        "quick" => https_in(line)
            .filter(|u| u.ends_with(".trycloudflare.com") && !u.contains("api.trycloudflare.com")),
        _ => None,
    }
}

/// A line that says retrying won't help (no session, a wrong token…).
pub fn fatal_in(line: &str, mode: &str) -> bool {
    let l = line.to_ascii_lowercase();
    match mode {
        "tailscale" => {
            l.contains("not logged in")
                || l.contains("needslogin")
                || l.contains("logged out")
                || l.contains("access denied")
                || l.contains("failed to connect to local tailscaled")
        }
        "ngrok" => l.contains("err_ngrok_"),
        "named" => {
            l.contains("unauthorized") || l.contains("invalid tunnel") || l.contains("not valid")
        }
        _ => false,
    }
}

/// `https://<computer>.<tailnet>.ts.net` from `tailscale status --json`.
async fn tailscale_base() -> Option<String> {
    let bin = tool_path("tailscale")?;
    let out = tokio::time::timeout(
        Duration::from_secs(4),
        util::tokio_command(bin).args(["status", "--json"]).output(),
    )
    .await
    .ok()?
    .ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let dns = v
        .pointer("/Self/DNSName")?
        .as_str()?
        .trim_end_matches('.')
        .to_string();
    (!dns.is_empty()).then(|| format!("https://{dns}"))
}

// ---------- one Tailscale URL for the whole family ----------
//
// brain, Spaces, OpenBlocks, Lumina and AI WorkStudio all publish on Funnel port 443, and only one can hold it. The
// app that takes it writes `~/.workstudio-family/funnel.json` (`{"owner": "<app>", "at": <ms>}`);
// every app checks that file while it holds the URL and, if another app claimed it later, turns
// its own URL access off and says so in Settings. brain (`remote.py`) and WorkStudio
// (`remote.rs`) have the same code: keep the file, the names and the ports in step.

/// The app behind a local port that Funnel proxies to.
pub fn app_of_port(p: u16) -> Option<&'static str> {
    match p {
        p if p == port() => Some(ME),
        8770 => Some("brain"),
        47991 => Some("spaces"),
        47890 => Some("openblocks"),
        47790 => Some("lumina"),
        8771..=8801 => Some("workstudio"),
        _ => None,
    }
}

/// Every TCP port that Serve/Funnel publishes (foreground or background).
fn serve_ports(v: &Value) -> Vec<u16> {
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<u16>) {
        let Some(o) = v.as_object() else { return };
        for (k, x) in o {
            if k == "TCP" {
                out.extend(
                    x.as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(p, _)| p.parse::<u16>().ok()),
                );
            } else {
                walk(x, out);
            }
        }
    }
    walk(v, &mut out);
    out
}

/// The local ports that Serve/Funnel on port 443 proxies to.
fn proxies_443(v: &Value) -> Vec<u16> {
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<u16>) {
        let Some(o) = v.as_object() else { return };
        for (k, x) in o {
            if k == "Web" {
                for (host, web) in x.as_object().into_iter().flatten() {
                    if !host.ends_with(":443") {
                        continue;
                    }
                    let handlers = web.get("Handlers").and_then(|h| h.as_object());
                    for h in handlers.into_iter().flatten().map(|(_, h)| h) {
                        let target = h.get("Proxy").and_then(|p| p.as_str()).unwrap_or("");
                        let hostport = target.split("://").last().unwrap_or("").split('/').next();
                        if let Some(p) = hostport.and_then(|h| h.rsplit(':').next()?.parse().ok()) {
                            out.push(p);
                        }
                    }
                }
            } else {
                walk(x, out);
            }
        }
    }
    walk(v, &mut out);
    out
}

/// Who publishes on Funnel port 443 now: `None` = free; otherwise the app, the claim's owner
/// when the port says nothing, or `other`.
pub fn funnel_holder(v: &Value, claim: Option<&Claim>) -> Option<String> {
    if !serve_ports(v).contains(&443) {
        return None;
    }
    let by_port = proxies_443(v).into_iter().find_map(app_of_port);
    Some(
        by_port
            .map(str::to_string)
            .or_else(|| claim.map(|c| c.owner.clone()).filter(|o| !o.is_empty()))
            .unwrap_or_else(|| "other".into()),
    )
}

async fn tailscale_holder() -> Option<String> {
    let bin = tool_path("tailscale")?;
    let out = tokio::time::timeout(
        Duration::from_secs(4),
        util::tokio_command(bin)
            .args(["serve", "status", "--json"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    funnel_holder(&v, read_claim().as_ref())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Claim {
    pub owner: String,
    /// Unix time in milliseconds.
    pub at: u64,
}

fn claim_path() -> PathBuf {
    util::user_home()
        .join(".workstudio-family")
        .join("funnel.json")
}

pub fn read_claim() -> Option<Claim> {
    std::fs::read_to_string(claim_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// Marks the Tailscale URL as Spaces'; returns the time written.
fn write_claim() -> u64 {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let c = Claim {
        owner: ME.into(),
        at,
    };
    if let Ok(s) = serde_json::to_vec(&c) {
        let _ = util::write_atomic(&claim_path(), &s, false);
    }
    at
}

/// Another app claimed the URL after Spaces did (`mine` = when Spaces claimed it; 0 = never).
pub fn displaced_by(claim: Option<&Claim>, mine: u64) -> Option<String> {
    let c = claim?;
    (mine != 0 && c.owner != ME && !c.owner.is_empty() && c.at > mine).then(|| c.owner.clone())
}

/// Claims the URL and waits until the app that had it lets go (it sees the claim on its own).
async fn take_funnel() -> Result<()> {
    let Some(other) = tailscale_holder().await.filter(|o| o != ME) else {
        return Ok(());
    };
    write_claim();
    let until = std::time::Instant::now() + TAKEOVER_WAIT;
    while std::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if tailscale_holder().await.filter(|o| o != ME).is_none() {
            return Ok(());
        }
    }
    // An older version of that app doesn't know the claim: the user turns it off there.
    bail!("funnel_kept:{other}")
}

/// While Spaces holds the Tailscale URL: if another app claims it, turn URL access off.
async fn watch_claim(generation: u64) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mine = {
            let r = rt().lock().unwrap();
            if r.generation != generation {
                return;
            }
            r.claimed_at
        };
        if let Some(app) = displaced_by(read_claim().as_ref(), mine) {
            let mut c = load();
            c.enabled = false;
            let _ = save(&c);
            stop().await;
            log(format!(
                "[spaces] {app} tomó la URL de Tailscale: el acceso por URL se apagó"
            ));
            rt().lock().unwrap().displaced_by = Some(app);
            return;
        }
    }
}

/// What the Settings panel shows (no secrets, only whether there are some).
pub async fn public() -> Value {
    let c = load();
    if c.enabled && c.mode == "tailscale" {
        let need = {
            let r = rt().lock().unwrap();
            r.url.is_none() && r.tunnel.is_some()
        };
        if need {
            if let Some(b) = tailscale_base().await {
                rt().lock().unwrap().url = Some(b);
            }
        }
    }
    let r = rt().lock().unwrap();
    let running = r.tunnel.is_some();
    let base = match c.mode.as_str() {
        "named" if running && !c.hostname.is_empty() => Some(format!("https://{}", c.hostname)),
        "ngrok" if running && r.url.is_none() && !clean_host(&c.ngrok_domain).is_empty() => {
            Some(format!("https://{}", clean_host(&c.ngrok_domain)))
        }
        _ => r.url.clone(),
    };
    let local_url = format!("http://127.0.0.1:{}/{}/mcp", port(), c.token);
    let url = if !c.enabled {
        String::new()
    } else if c.mode == "local" {
        if r.listening {
            local_url.clone()
        } else {
            String::new()
        }
    } else {
        base.as_ref()
            .map(|b| format!("{}/{}/mcp", b.trim_end_matches('/'), c.token))
            .unwrap_or_default()
    };
    json!({
        "enabled": c.enabled,
        "read_only": c.read_only,
        "mode": c.mode,
        "hostname": c.hostname,
        "has_tunnel_token": !c.tunnel_token.is_empty(),
        "has_ngrok_token": !c.ngrok_authtoken.is_empty(),
        "ngrok_domain": c.ngrok_domain,
        "keep_awake": c.keep_awake,
        "port": port(),
        "displaced_by": r.displaced_by.clone().unwrap_or_default(),
        "workstudio": workstudio_installed(),
        "url": url,
        "local_url": local_url,
        "action_url": r.action_url.clone().unwrap_or_default(),
        "fatal": r.fatal.clone().unwrap_or_default(),
        "missing": missing(&c).unwrap_or(""),
        "tools": {
            "tailscale": tool_path("tailscale").is_some(),
            "ngrok": tool_path("ngrok").is_some(),
            "cloudflared": cloudflared_path().is_some(),
        },
        "installing": r.installing,
        "running": running,
        "listening": r.listening,
        "error": r.error,
        "logs": r.logs.iter().rev().take(40).rev().cloned().collect::<Vec<_>>(),
    })
}

fn valid_hostname(h: &str) -> bool {
    let labels: Vec<&str> = h.split('.').collect();
    h.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        })
}

/// Applies a change from Settings and starts, stops or restarts what is needed. Secrets: absent
/// keeps the saved one, `""` deletes it.
pub async fn configure(body: &Value) -> Result<Value> {
    let mut c = load();
    let before = c.clone();
    if let Some(v) = body.get("read_only").and_then(|v| v.as_bool()) {
        c.read_only = v;
    }
    if let Some(v) = body.get("keep_awake").and_then(|v| v.as_bool()) {
        c.keep_awake = v;
    }
    if let Some(m) = body.get("mode").and_then(|v| v.as_str()) {
        if !MODES.contains(&m) {
            bail!("modo desconocido");
        }
        c.mode = m.into();
    }
    if let Some(h) = body.get("hostname").and_then(|v| v.as_str()) {
        let h = clean_host(h);
        if !h.is_empty() && !valid_hostname(&h) {
            bail!("ese dominio no es válido");
        }
        c.hostname = h;
    }
    if let Some(d) = body.get("ngrok_domain").and_then(|v| v.as_str()) {
        let d = clean_host(d);
        if !d.is_empty() && !valid_hostname(&d) {
            bail!("ese dominio de ngrok no es válido");
        }
        c.ngrok_domain = d;
    }
    if let Some(t) = body.get("ngrok_authtoken").and_then(|v| v.as_str()) {
        let t = t.trim();
        // ngrok shows "ngrok config add-authtoken <token>": accept the whole command.
        let t = t.split_whitespace().last().unwrap_or("");
        if !t.is_empty()
            && (t.len() < 20
                || !t
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)))
        {
            bail!("ese authtoken de ngrok no es válido");
        }
        c.ngrok_authtoken = t.into();
    }
    if let Some(t) = body.get("tunnel_token").and_then(|v| v.as_str()) {
        // Cloudflare shows "cloudflared service install <token>": accept the whole command.
        let t = t.split_whitespace().last().unwrap_or("");
        if !t.is_empty()
            && (t.len() < 20
                || !t
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-=+/.".contains(c)))
        {
            bail!("ese token de túnel no es válido");
        }
        c.tunnel_token = t.into();
    }
    if let Some(v) = body.get("enabled").and_then(|v| v.as_bool()) {
        c.enabled = v;
    }
    if c.enabled {
        if let Some(code) = missing(&c) {
            if !before.enabled || body.get("enabled").is_some() {
                // Turning it on without what it needs: keep it off and say why.
                c.enabled = false;
                save(&c)?;
                bail!("{code}");
            }
        }
    }
    save(&c)?;
    let tunnel_changed = before.mode != c.mode
        || before.hostname != c.hostname
        || before.tunnel_token != c.tunnel_token
        || before.ngrok_authtoken != c.ngrok_authtoken
        || before.ngrok_domain != c.ngrok_domain
        || before.keep_awake != c.keep_awake;
    // `takeover`: the user chose to take the Tailscale URL from the app of the family that has it.
    let takeover = body
        .get("takeover")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !c.enabled && before.enabled {
        stop().await;
        release_claim();
    } else if c.enabled && (!before.enabled || tunnel_changed || takeover) {
        start(takeover).await?;
    }
    Ok(public().await)
}

pub async fn regenerate() -> Result<Value> {
    let mut c = load();
    c.token = new_token();
    save(&c)?;
    Ok(public().await)
}

/// Starts the remote MCP listener and the tunnel when remote access is on (at app start).
pub fn start_if_enabled() {
    if load().enabled {
        tokio::spawn(async move {
            if let Err(e) = start(false).await {
                rt().lock().unwrap().error = e.to_string();
            }
        });
    }
}

/// `takeover`: with Tailscale, take the URL from the app of the family that has it; without it, a
/// taken URL shows in Settings (`fatal` = `funnel_taken:<app>`) and nothing is taken.
pub async fn start(takeover: bool) -> Result<()> {
    stop().await;
    listen().await?;
    let c = load();
    if let Some(code) = missing(&c) {
        bail!("{code}");
    }
    let generation = {
        let mut r = rt().lock().unwrap();
        r.generation += 1;
        r.error.clear();
        r.url = None;
        r.action_url = None;
        r.fatal = None;
        r.displaced_by = None;
        r.logs.clear();
        r.generation
    };
    if c.mode == "tailscale" {
        if takeover {
            take_funnel().await?;
        }
        if let Some(o) = tailscale_holder().await.filter(|o| o != ME) {
            log(format!(
                "[spaces] la URL de Tailscale (puerto 443) la usa {o}"
            ));
            rt().lock().unwrap().fatal = Some(format!("funnel_taken:{o}"));
            return Ok(());
        }
        let at = write_claim();
        rt().lock().unwrap().claimed_at = at;
        tokio::spawn(watch_claim(generation));
    }
    if c.keep_awake && c.mode != "local" {
        keep_awake();
    }
    if c.mode != "local" {
        let exe =
            tool_path(&c.mode).ok_or_else(|| anyhow!("{}", missing(&c).unwrap_or("no_tool")))?;
        tokio::spawn(supervise(exe, generation));
    }
    Ok(())
}

pub async fn stop() {
    let (tunnel, awake) = {
        let mut r = rt().lock().unwrap();
        r.generation += 1;
        r.url = None;
        r.action_url = None;
        r.claimed_at = 0;
        (r.tunnel.take(), r.awake.take())
    };
    for c in [tunnel, awake].into_iter().flatten() {
        let mut c = c;
        #[cfg(unix)]
        if let Some(pid) = c.id() {
            // SIGTERM first: `tailscale funnel` removes its Funnel when it is asked to quit.
            let _ = util::tokio_command("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .await;
            if tokio::time::timeout(Duration::from_secs(3), c.wait())
                .await
                .is_ok()
            {
                continue;
            }
        }
        let _ = c.kill().await;
    }
}

// ---------- AI WorkStudio ----------

/// Where AI WorkStudio's app is on macOS and Windows (on Linux it's the `workstudio` command).
fn workstudio_app() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(PathBuf::from("/Applications/AI WorkStudio.app"))
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| {
            PathBuf::from(d)
                .join("AI WorkStudio")
                .join("workstudio.exe")
        })
    } else {
        None
    }
}

/// Whether AI WorkStudio is on this computer: its URL carries Spaces and the rest of the family,
/// so Settings recommends connecting through it.
pub fn workstudio_installed() -> bool {
    util::which("workstudio").is_some()
        || workstudio_app().map(|p| p.exists()).unwrap_or(false)
        || util::user_home().join(".workstudio").is_dir()
}

/// Opens AI WorkStudio (Settings → «Conectar con WorkStudio»).
pub fn open_workstudio() -> Result<()> {
    if cfg!(target_os = "macos") && workstudio_app().map(|p| p.exists()).unwrap_or(false) {
        util::command("open")
            .args(["-a", "AI WorkStudio"])
            .spawn()?;
        return Ok(());
    }
    let exe = util::which("workstudio")
        .or_else(|| workstudio_app().filter(|p| p.is_file()))
        .ok_or_else(|| anyhow!("no encontré AI WorkStudio"))?;
    util::command(exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

/// Turning URL access off gives the claim back, so the next app doesn't think it's taken.
fn release_claim() {
    if read_claim().map(|c| c.owner == ME).unwrap_or(false) {
        let _ = std::fs::remove_file(claim_path());
    }
}

/// Keeps the tunnel running while remote access is on: when it exits (the computer slept, the
/// network dropped), it is opened again — unless it said retrying won't help.
async fn supervise(exe: PathBuf, generation: u64) {
    let mut wait = 2;
    loop {
        if rt().lock().unwrap().generation != generation || !load().enabled {
            return;
        }
        let c = load();
        let mut cmd = tunnel_command(&c, &exe);
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                rt().lock().unwrap().error = format!("no pude abrir el túnel: {e}");
                return;
            }
        };
        let streams = (child.stdout.take(), child.stderr.take());
        let stale = {
            let mut r = rt().lock().unwrap();
            if r.generation != generation {
                // A newer start or a stop happened while this one was opening; dropping the
                // child kills it.
                true
            } else {
                r.tunnel = Some(child);
                false
            }
        };
        if stale {
            return;
        }
        log(format!("[spaces] túnel abierto ({})", c.mode));
        let mode = c.mode.clone();
        let token = c.token.clone();
        let on_line = move |l: String| {
            let mut r = rt().lock().unwrap();
            if r.generation != generation {
                return;
            }
            if let Some(u) = url_in(&l, &mode) {
                r.url = Some(u);
                r.action_url = None;
            } else if mode == "tailscale" {
                if let Some(u) = https_in(&l).filter(|u| u.contains("login.tailscale.com")) {
                    r.action_url = Some(u);
                }
            }
            if mode == "named" && l.contains("Registered tunnel connection") {
                r.url = Some(format!("https://{}", load().hostname));
            }
            if fatal_in(&l, &mode) {
                r.fatal = Some(l.chars().take(300).collect());
            }
            drop(r);
            // Never keep the token in the log.
            log(l.replace(&token, "•••"));
        };
        let read = |s: Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>,
                    f: Arc<dyn Fn(String) + Send + Sync>| async move {
            use tokio::io::AsyncBufReadExt;
            if let Some(s) = s {
                let mut lines = tokio::io::BufReader::new(s).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    f(l);
                }
            }
        };
        let f: Arc<dyn Fn(String) + Send + Sync> = Arc::new(on_line);
        let out = streams
            .0
            .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>);
        let err = streams
            .1
            .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>);
        tokio::join!(read(out, f.clone()), read(err, f));
        let child = rt().lock().unwrap().tunnel.take();
        if let Some(mut ch) = child {
            let _ = ch.wait().await;
        }
        let (current, fatal) = {
            let r = rt().lock().unwrap();
            (r.generation == generation, r.fatal.is_some())
        };
        if !current {
            return;
        }
        rt().lock().unwrap().url = None;
        if fatal {
            log("[spaces] el túnel falló y reintentar solo no lo arregla: revisá la sesión o el token y tocá Reintentar");
            return;
        }
        log(format!(
            "[spaces] el túnel se cerró; lo vuelvo a abrir en {wait} s"
        ));
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(60);
    }
}

fn keep_awake() {
    let pid = std::process::id().to_string();
    let child = if cfg!(target_os = "macos") {
        util::tokio_command("caffeinate")
            .args(["-i", "-w", &pid])
            .kill_on_drop(true)
            .spawn()
            .ok()
    } else if cfg!(target_os = "linux") && util::which("systemd-inhibit").is_some() {
        util::tokio_command("systemd-inhibit")
            .args([
                "--what=idle:sleep",
                "--who=Spaces",
                "--why=Remote MCP access",
                "sleep",
                "infinity",
            ])
            .kill_on_drop(true)
            .spawn()
            .ok()
    } else {
        None
    };
    rt().lock().unwrap().awake = child;
}

/// `initialize` + `tools/list` through the URL, as a cloud AI would do it.
pub async fn selftest(url: &str) -> Value {
    let fail = |code: &str, detail: String| json!({"ok": false, "code": code, "tools": 0, "detail": detail.chars().take(300).collect::<String>()});
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1:")) {
        return fail("http", "not an https URL".into());
    }
    let c = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail("connect", e.to_string()),
    };
    let classify = |e: reqwest::Error| {
        let m = format!("{e:?}");
        let l = m.to_ascii_lowercase();
        let code = if e.is_timeout() {
            "timeout"
        } else if l.contains("dns") || l.contains("resolve") || l.contains("lookup") {
            "dns"
        } else if l.contains("tls") || l.contains("certificate") {
            "tls"
        } else {
            "connect"
        };
        fail(code, e.to_string())
    };
    let post = |body: Value| {
        c.post(url)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
    };
    let check = |code: u16, body: &str| -> Option<Value> {
        match code {
            200..=299 => None,
            404 => Some(fail("bad_token", format!("HTTP {code}"))),
            502 | 503 | 504 | 530 => Some(fail("tunnel_down", format!("HTTP {code}"))),
            300..=399 => Some(fail("redirect", format!("HTTP {code}"))),
            _ => Some(fail("http", format!("HTTP {code}: {body}"))),
        }
    };
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "spaces-selftest", "version": env!("CARGO_PKG_VERSION")}}});
    let r = match post(init).await {
        Ok(r) => r,
        Err(e) => return classify(e),
    };
    let code = r.status().as_u16();
    let body = r.text().await.unwrap_or_default();
    if let Some(f) = check(code, &body) {
        return f;
    }
    if serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v.pointer("/result/serverInfo").cloned())
        .is_none()
    {
        return fail("bad_body", body);
    }
    let r = match post(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await {
        Ok(r) => r,
        Err(e) => return classify(e),
    };
    let code = r.status().as_u16();
    let body = r.text().await.unwrap_or_default();
    if let Some(f) = check(code, &body) {
        return f;
    }
    match serde_json::from_str::<Value>(&body).ok().and_then(|v| {
        v.pointer("/result/tools")
            .and_then(|t| t.as_array())
            .map(|a| a.len())
    }) {
        Some(n) => json!({"ok": true, "code": "", "tools": n, "detail": ""}),
        None => fail("bad_body", body),
    }
}

// ---------- the MCP listener ----------

async fn listen() -> Result<()> {
    if rt().lock().unwrap().listening {
        return Ok(());
    }
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port()))
        .await
        .with_context(|| format!("el puerto {} está ocupado", port()))?;
    rt().lock().unwrap().listening = true;
    let app = axum::Router::new()
        .fallback(handle)
        .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024));
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
        rt().lock().unwrap().listening = false;
    });
    Ok(())
}

use util::ct_eq;

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

async fn handle(req: Request) -> Response {
    let c = load();
    // Up to 0.1.0 the Funnel was mounted on `/spaces`: URLs pasted back then still work.
    let raw = req.uri().path().to_string();
    let path = raw
        .strip_prefix("/spaces")
        .filter(|p| p.starts_with('/'))
        .unwrap_or(&raw)
        .trim_end_matches('/')
        .to_string();
    let tok = c.token.as_bytes();
    let seg_ok = {
        let p = path.trim_start_matches('/');
        let (seg, rest) = p.split_once('/').unwrap_or((p, ""));
        ct_eq(seg.as_bytes(), tok) && rest == "mcp"
    };
    let bearer_ok = path == "/mcp"
        && req
            .headers()
            .get("authorization")
            .and_then(|h| h.to_str().ok())
            .and_then(|h| {
                h.strip_prefix("Bearer ")
                    .or_else(|| h.strip_prefix("bearer "))
            })
            .is_some_and(|t| ct_eq(t.trim().as_bytes(), tok));
    if !(seg_ok || bearer_ok) || tok.is_empty() {
        return not_found();
    }
    match *req.method() {
        Method::POST => {}
        Method::DELETE => return StatusCode::OK.into_response(),
        // No server-to-client stream: answers come back in the POST.
        _ => return (StatusCode::METHOD_NOT_ALLOWED, [("allow", "POST, DELETE")]).into_response(),
    }
    let body = match axum::body::to_bytes(req.into_body(), 8 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    rpc(body, c.read_only).await
}

async fn rpc(body: Bytes, read_only: bool) -> Response {
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}),
            ),
        )
            .into_response();
    };
    let mut headers = HeaderMap::new();
    headers.insert("content-type", "application/json".parse().unwrap());
    if let Some(batch) = msg.as_array() {
        let mut out = vec![];
        for m in batch {
            if let Some(r) = crate::mcp::handle(m, read_only).await {
                out.push(r);
            }
        }
        if out.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return (headers, axum::Json(Value::Array(out))).into_response();
    }
    match crate::mcp::handle(&msg, read_only).await {
        Some(r) => (headers, axum::Json(r)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

// ---------- installing cloudflared ----------

fn asset() -> Result<&'static str> {
    let arm = matches!(std::env::consts::ARCH, "aarch64" | "arm64");
    Ok(match std::env::consts::OS {
        "macos" if arm => "cloudflared-darwin-arm64.tgz",
        "macos" => "cloudflared-darwin-amd64.tgz",
        // Windows on ARM runs the x64 build.
        "windows" => "cloudflared-windows-amd64.exe",
        "linux" if arm => "cloudflared-linux-arm64",
        "linux" if std::env::consts::ARCH == "arm" => "cloudflared-linux-arm",
        "linux" => "cloudflared-linux-amd64",
        os => bail!("cloudflared no tiene build para {os}"),
    })
}

/// Cloudflare publishes the SHA256 of each file in the release notes.
async fn expected_sha(asset: &str) -> Option<String> {
    let c = reqwest::Client::builder()
        .user_agent("spaces")
        .timeout(Duration::from_secs(25))
        .build()
        .unwrap_or_default();
    let pat = format!("{asset}:");
    let bodies = [c
        .get(CF_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?
        .json::<Value>()
        .await
        .ok()
        .and_then(|v| v["body"].as_str().map(|s| s.to_string()))];
    for b in bodies.into_iter().flatten() {
        if let Some(i) = b.find(&pat) {
            let hex: String = b[i + pat.len()..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if hex.len() == 64 {
                return Some(hex.to_lowercase());
            }
        }
    }
    None
}

pub fn install_start() {
    {
        let mut r = rt().lock().unwrap();
        if r.installing {
            return;
        }
        r.installing = true;
        r.error.clear();
    }
    tokio::spawn(async {
        let res = install().await;
        let mut r = rt().lock().unwrap();
        r.installing = false;
        if let Err(e) = res {
            r.error = format!("no pude instalar cloudflared: {e}");
        }
    });
}

async fn install() -> Result<PathBuf> {
    let asset = asset()?;
    let expected = expected_sha(asset)
        .await
        .ok_or_else(|| anyhow!("no encontré el SHA256 publicado por Cloudflare"))?;
    let bytes = reqwest::Client::builder()
        .user_agent("spaces")
        .build()
        .unwrap_or_default()
        .get(format!("{CF_RELEASES}/latest/download/{asset}"))
        .timeout(Duration::from_secs(300))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let outer = hex(&sha2::Sha256::digest(&bytes));
    let dest = local_bin();
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let bin = if asset.ends_with(".tgz") {
        // For the macOS .tgz Cloudflare publishes the SHA256 of the binary inside: accept either.
        let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes.to_vec()));
        let mut t = tar::Archive::new(gz);
        let mut found = None;
        for e in t.entries()? {
            let mut e = e?;
            if e.path()?.file_name().is_some_and(|n| n == "cloudflared") {
                let mut v = vec![];
                std::io::Read::read_to_end(&mut e, &mut v)?;
                found = Some(v);
                break;
            }
        }
        let inner = found.ok_or_else(|| anyhow!("el .tgz no trae cloudflared"))?;
        if expected != outer && expected != hex(&sha2::Sha256::digest(&inner)) {
            bail!("el SHA256 no coincide");
        }
        inner
    } else {
        if expected != outer {
            bail!("el SHA256 no coincide");
        }
        bytes.to_vec()
    };
    let part = dest.with_extension("part");
    std::fs::write(&part, bin)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&part, &dest)?;
    log(format!(
        "[spaces] cloudflared instalado en {}",
        dest.display()
    ));
    Ok(dest)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_from_tunnel_output() {
        assert_eq!(
            url_in(
                "Available on the internet:\nhttps://pc.tail1234.ts.net/",
                "tailscale"
            )
            .as_deref(),
            Some("https://pc.tail1234.ts.net")
        );
        assert_eq!(
            url_in("t=2026 lvl=info msg=\"started tunnel\" obj=tunnels name=command_line addr=http://127.0.0.1:47991 url=https://abc.ngrok-free.app", "ngrok").as_deref(),
            Some("https://abc.ngrok-free.app")
        );
        assert_eq!(url_in("url=https://abc.ngrok-free.app", "ngrok"), None);
        assert_eq!(
            url_in(
                "2026 INF |  https://quiet-river-1234.trycloudflare.com  |",
                "quick"
            )
            .as_deref(),
            Some("https://quiet-river-1234.trycloudflare.com")
        );
        assert_eq!(url_in("https://api.trycloudflare.com", "quick"), None);
        assert_eq!(
            url_in("https://www.cloudflare.com/website-terms/", "quick"),
            None
        );
    }

    #[test]
    fn fatal_lines() {
        assert!(fatal_in(
            "ERROR:  authentication failed: ERR_NGROK_4018",
            "ngrok"
        ));
        assert!(fatal_in("Logged out.", "tailscale"));
        assert!(!fatal_in("Registered tunnel connection", "quick"));
    }

    #[test]
    fn who_holds_the_tailscale_url() {
        assert_eq!(funnel_holder(&json!({}), None), None);
        let brain = json!({"Foreground": {"abc": {
            "TCP": {"443": {"HTTPS": true}},
            "Web": {"pc.tail.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:8770"}}}},
            "AllowFunnel": {"pc.tail.ts.net:443": true}
        }}});
        assert_eq!(funnel_holder(&brain, None).as_deref(), Some("brain"));
        let ws = json!({
            "TCP": {"443": {"HTTPS": true}},
            "Web": {"pc.tail.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:8771/"}}}}
        });
        assert_eq!(funnel_holder(&ws, None).as_deref(), Some("workstudio"));
        for (port, app) in [(47790, "lumina"), (47890, "openblocks"), (47991, "spaces")] {
            assert_eq!(app_of_port(port), Some(app));
        }
        let unknown = json!({"TCP": {"443": {"HTTPS": true}}});
        let claim = Claim {
            owner: "brain".into(),
            at: 1,
        };
        assert_eq!(
            funnel_holder(&unknown, Some(&claim)).as_deref(),
            Some("brain")
        );
        assert_eq!(funnel_holder(&unknown, None).as_deref(), Some("other"));
        assert_eq!(funnel_holder(&json!({"TCP": {"10000": {}}}), None), None);
    }

    #[test]
    fn a_newer_claim_from_another_app_lets_go() {
        let c = |owner: &str, at| Claim {
            owner: owner.into(),
            at,
        };
        assert_eq!(
            displaced_by(Some(&c("workstudio", 20)), 10).as_deref(),
            Some("workstudio")
        );
        assert_eq!(displaced_by(Some(&c("workstudio", 5)), 10), None);
        assert_eq!(displaced_by(Some(&c("spaces", 20)), 10), None);
        assert_eq!(displaced_by(Some(&c("brain", 20)), 0), None);
    }

    #[test]
    fn old_configs_keep_working() {
        // An old config with a Funnel port still loads (the port is 443 now).
        let c: Config =
            serde_json::from_str(r#"{"token":"abc","mode":"tailscale","funnel_port":10000}"#)
                .unwrap();
        assert_eq!(c.mode, "tailscale");
        // A missing field means read-only.
        let c: Config =
            serde_json::from_str(r#"{"token":"abc","enabled":true,"mode":"quick"}"#).unwrap();
        assert!(c.read_only);
        assert_eq!(c.mode, "quick");
        let c: Config = serde_json::from_str(r#"{"token":"abc","read_only":false}"#).unwrap();
        assert!(!c.read_only);
        assert_eq!(Config::default().mode, "tailscale");
        assert_eq!(clean_host(" https://MCP.example.com/ "), "mcp.example.com");
    }
}
