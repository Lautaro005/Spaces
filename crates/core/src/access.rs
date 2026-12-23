//! What Spaces reaches on this computer, and macOS' permission for the spaces folder.
//!
//! macOS asks before an app looks inside Desktop, Documents, Downloads, iCloud Drive or another
//! disk, and it holds the program at that first look until the user answers. The app's window asks
//! for the list of spaces every few seconds, so each of those requests used to wait at the folder
//! and bring its own question. Here a single look (`gate`) goes first; until it is answered nobody
//! else touches the folder, and a "no" is not asked again until the user wants to.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::settings::Settings;
use crate::util;

/// The folder is waiting for the user's answer to macOS.
pub const WAITING: &str = "folder_waiting";
/// macOS (or the folder's own permissions) doesn't let Spaces in.
pub const DENIED: &str = "folder_denied";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Waiting,
    Ok,
    Denied,
}

struct Gate {
    state: Mutex<Option<(PathBuf, Look)>>,
    answered: Condvar,
}

static GATE: Gate = Gate {
    state: Mutex::new(None),
    answered: Condvar::new(),
};

/// Which place macOS asks about holds `path`, if any. Only compares names: it never touches the
/// disk, which would be the very thing that brings the question.
fn place(home: &Path, path: &Path) -> Option<&'static str> {
    for (dir, name) in [
        ("Desktop", "desktop"),
        ("Documents", "documents"),
        ("Downloads", "downloads"),
        ("Library/Mobile Documents", "icloud"),
        ("Library/CloudStorage", "cloud"),
    ] {
        if path.starts_with(home.join(dir)) {
            return Some(name);
        }
    }
    path.starts_with("/Volumes").then_some("volume")
}

/// The place `path` is in, on the systems that ask about it (macOS).
pub fn protected(path: &Path) -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        place(&util::user_home(), path)
    } else {
        None
    }
}

impl Gate {
    /// Lets the caller through only when the folder can be read. The first call looks (once, on its
    /// own thread, since macOS holds it until the user answers); the others don't wait for it.
    fn pass(
        &'static self,
        dir: &Path,
        look: impl FnOnce() -> bool + Send + 'static,
        patience: Duration,
    ) -> Result<(), &'static str> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.as_ref().is_none_or(|(d, _)| d != dir) {
            *s = Some((dir.to_path_buf(), Look::Waiting));
            let dir = dir.to_path_buf();
            std::thread::spawn(move || {
                let r = if look() { Look::Ok } else { Look::Denied };
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                // The folder may have changed while macOS was asking.
                if let Some((d, l)) = s.as_mut() {
                    if *d == dir {
                        *l = r;
                    }
                }
                self.answered.notify_all();
            });
            // Already allowed: the answer is immediate, and the caller doesn't notice.
            s = self
                .answered
                .wait_timeout_while(s, patience, |s| matches!(s, Some((_, Look::Waiting))))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        match s.as_ref().map(|(_, l)| *l) {
            Some(Look::Ok) => Ok(()),
            Some(Look::Denied) => Err(DENIED),
            _ => Err(WAITING),
        }
    }

    /// Forgets a "no", so the next look asks again. A question still open is left alone: asking
    /// twice is what this avoids.
    fn retry(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(s.as_ref(), Some((_, Look::Denied))) {
            *s = None;
        }
    }
}

/// Can Spaces use this folder now? Call it before anything touches the spaces folder.
pub fn gate(dir: &Path) -> Result<(), &'static str> {
    if protected(dir).is_none() {
        return Ok(());
    }
    let d = dir.to_path_buf();
    GATE.pass(
        dir,
        move || match std::fs::read_dir(&d) {
            Ok(_) => true,
            // It isn't there yet (Spaces creates it): not a refusal.
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        },
        Duration::from_millis(400),
    )
}

pub fn retry() {
    GATE.retry();
}

/// "ok", "waiting" or "denied".
fn status(dir: &Path) -> &'static str {
    match gate(dir) {
        Err(WAITING) => "waiting",
        Err(_) => "denied",
        Ok(()) => match std::fs::read_dir(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "denied",
            _ => "ok",
        },
    }
}

/// Where the spaces would live without macOS asking about it.
fn quiet_place() -> PathBuf {
    util::user_home().join("Spaces")
}

/// Settings → Permissions: the spaces folder and every other place Spaces reads or writes.
pub fn public(s: &Settings) -> Value {
    let home = util::user_home();
    let place = |p: PathBuf, id: &str, writes: bool| {
        json!({
            "id": id,
            "path": p,
            "writes": writes,
            "exists": p.exists(),
        })
    };
    let ws = crate::models::workstudio_settings();
    json!({
        "platform": std::env::consts::OS,
        "folder": s.spaces_dir.as_ref().map(|d| json!({
            "path": d,
            "place": protected(d),
            "status": status(d),
            "quiet": protected(d).map(|_| quiet_place()),
        })),
        "places": [
            place(util::home_dir(), "own", true),
            place(ws, "workstudio", false),
            place(crate::models::opencue_db(), "opencue", false),
            place(home.join(".workstudio-family"), "family", true),
        ],
    })
}

/// Opens the system's own page for a permission.
pub fn open_system_settings() -> anyhow::Result<()> {
    if !cfg!(target_os = "macos") {
        anyhow::bail!("este sistema no pide permiso por carpeta");
    }
    crate::open_url(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;

    fn new_gate() -> &'static Gate {
        Box::leak(Box::new(Gate {
            state: Mutex::new(None),
            answered: Condvar::new(),
        }))
    }

    #[test]
    fn places_macos_asks_about() {
        let h = Path::new("/Users/a");
        for (p, want) in [
            ("/Users/a/Desktop/Spaces", Some("desktop")),
            ("/Users/a/Documents", Some("documents")),
            ("/Users/a/Library/Mobile Documents/x", Some("icloud")),
            ("/Volumes/disk/Spaces", Some("volume")),
            ("/Users/a/Spaces", None),
            ("/Users/a/Desktop2/Spaces", None),
        ] {
            assert_eq!(place(h, Path::new(p)), want, "{p}");
        }
    }

    #[test]
    fn asks_once_while_the_user_thinks() {
        static LOOKS: AtomicU32 = AtomicU32::new(0);
        let g = new_gate();
        let d = Path::new("/x");
        let (answer, wait) = mpsc::channel::<bool>();
        let r = g.pass(
            d,
            move || {
                LOOKS.fetch_add(1, Ordering::SeqCst);
                wait.recv().unwrap()
            },
            Duration::from_millis(20),
        );
        assert_eq!(r, Err(WAITING));
        // The window keeps asking for the list: nobody else looks.
        for _ in 0..5 {
            let r = g.pass(
                d,
                || {
                    LOOKS.fetch_add(1, Ordering::SeqCst);
                    true
                },
                Duration::ZERO,
            );
            assert_eq!(r, Err(WAITING));
        }
        g.retry();
        assert_eq!(g.pass(d, || true, Duration::ZERO), Err(WAITING));
        answer.send(true).unwrap();
        for _ in 0..200 {
            if g.pass(d, || false, Duration::ZERO).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(g.pass(d, || false, Duration::ZERO), Ok(()));
        assert_eq!(LOOKS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_no_stays_until_the_user_retries() {
        let g = new_gate();
        let d = Path::new("/x");
        let long = Duration::from_secs(5);
        assert_eq!(g.pass(d, || false, long), Err(DENIED));
        assert_eq!(g.pass(d, || true, long), Err(DENIED));
        g.retry();
        assert_eq!(g.pass(d, || true, long), Ok(()));
        // Another folder is looked at on its own.
        assert_eq!(g.pass(Path::new("/y"), || false, long), Err(DENIED));
    }
}
