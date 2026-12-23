//! Spaces: local mini apps ("spaces") made, tested and used by an AI, and opened by you like any
//! app. Part of the AI WorkStudio family.
//!
//! This crate is everything but the window: the spaces folder (`store`), the kinds of space
//! (`runners`, `templates`), how their code runs isolated (`sandbox`, `bridge`, `winsandbox`),
//! the process supervisor, the models API for spaces (`modelapi`, `models`), the permissions the
//! user grants (`approvals`), the MCP server (`mcp`, also by URL in `remote`) and the local HTTP
//! server the UI talks to (`http`).

pub mod access;
pub mod approvals;
pub mod bridge;
pub mod checker;
pub mod http;
pub mod manifest;
pub mod mcp;
pub mod mcp_client;
pub mod modelapi;
pub mod models;
pub mod remote;
pub mod runners;
pub mod sandbox;
pub mod settings;
pub mod statics;
pub mod store;
pub mod supervisor;
pub mod templates;
pub mod util;
#[cfg(windows)]
pub mod winsandbox;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Spaces' own server: the app's UI and API (AI WorkStudio embeds it from here).
pub const DEFAULT_PORT: u16 = 47990;

/// The file where the server writes its port when it isn't the default.
pub fn port_file() -> PathBuf {
    util::home_dir().join("port")
}

/// The port a running Spaces answers on (the default, or the one in `~/.spaces/port`).
pub async fn running_port() -> Option<u16> {
    let mut ports = vec![DEFAULT_PORT];
    if let Some(p) = std::fs::read_to_string(port_file())
        .ok()
        .and_then(|t| t.trim().parse().ok())
    {
        ports.insert(0, p);
    }
    for p in ports {
        if http::running_on(p).await {
            return Some(p);
        }
    }
    None
}

/// A folder picker the desktop shell installs (the system dialog).
pub type Picker = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;
static PICKER: OnceLock<Picker> = OnceLock::new();

pub fn set_picker(f: Picker) {
    let _ = PICKER.set(f);
}

/// Asks the user for a folder: the desktop dialog, or the system's own tool.
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    if let Some(f) = PICKER.get() {
        return f(title);
    }
    sys_pick_folder(title)
}

fn sys_pick_folder(title: &str) -> Option<PathBuf> {
    let out = if cfg!(target_os = "macos") {
        let script = format!(
            "POSIX path of (choose folder with prompt \"{}\")",
            title.replace('"', "'")
        );
        util::command("osascript")
            .args(["-e", &script])
            .output()
            .ok()?
    } else if cfg!(windows) {
        let ps = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }";
        util::command("powershell")
            .args(["-NoProfile", "-STA", "-Command", ps])
            .output()
            .ok()?
    } else if util::which("zenity").is_some() {
        util::command("zenity")
            .args(["--file-selection", "--directory", "--title", title])
            .output()
            .ok()?
    } else if util::which("kdialog").is_some() {
        util::command("kdialog")
            .args(["--getexistingdirectory", "~", "--title", title])
            .output()
            .ok()?
    } else {
        return None;
    };
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!p.is_empty()).then(|| PathBuf::from(p))
}

/// Opens a link or file with the system.
pub fn open_url(url: &str) -> std::io::Result<()> {
    let mut c = if cfg!(target_os = "macos") {
        util::command("open")
    } else if cfg!(windows) {
        let mut c = util::command("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        util::command("xdg-open")
    };
    c.arg(url).spawn().map(|_| ())
}

/// Called when the app should quit (POST /api/quit); the desktop shell installs its own.
pub type Quitter = Box<dyn Fn() + Send + Sync>;
static QUITTER: OnceLock<Quitter> = OnceLock::new();

pub fn set_quitter(f: Quitter) {
    let _ = QUITTER.set(f);
}

pub(crate) fn quit() {
    if let Some(f) = QUITTER.get() {
        f();
        return;
    }
    tokio::spawn(async {
        supervisor::stop_all().await;
        remote::stop().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::process::exit(0);
    });
}
