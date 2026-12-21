//! Small helpers shared by every module.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the epoch.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Is `url` a plain `http(s)` address on this computer (`127.0.0.0/8`, `localhost` or `[::1]`)?
///
/// Parsed, not matched by prefix: `http://127.0.0.1:1@evil.com` (user info) and
/// `http://127.0.0.1.evil.com` (a longer host name) both start like a loopback address but go to
/// another host. Keys and queries meant for a local app must never leave the computer.
pub fn is_loopback_url(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some()
    {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// A short unique id (time + counter), good enough for chats and runs.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "{:x}{:04x}",
        now_ms(),
        N.fetch_add(1, Ordering::Relaxed) & 0xffff
    )
}

/// Where Spaces keeps its own data (`~/.spaces`, or `SPACES_HOME`).
pub fn home_dir() -> PathBuf {
    if let Ok(h) = std::env::var("SPACES_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    user_home().join(".spaces")
}

pub fn user_home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// Expands a leading `~`.
pub fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        return user_home().join(rest);
    }
    if p == "~" {
        return user_home();
    }
    PathBuf::from(p)
}

pub fn escape_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// Truncates on a char boundary.
pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// Apps opened from the Dock get a bare PATH; add the usual places CLIs live in.
pub fn extend_path() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let home = user_home();
        let mut extra: Vec<PathBuf> = vec![
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            home.join(".bun/bin"),
            home.join(".npm-global/bin"),
            home.join(".volta/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ];
        if let Ok(rd) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            for e in rd.flatten() {
                extra.push(e.path().join("bin"));
            }
        }
        if cfg!(windows) {
            if let Ok(a) = std::env::var("APPDATA") {
                extra.push(PathBuf::from(a).join("npm"));
            }
        }
        let cur = std::env::var_os("PATH").unwrap_or_default();
        let mut parts: Vec<PathBuf> = std::env::split_paths(&cur).collect();
        for e in extra {
            if e.is_dir() && !parts.contains(&e) {
                parts.push(e);
            }
        }
        if let Ok(p) = std::env::join_paths(parts) {
            std::env::set_var("PATH", p);
        }
    });
}

/// Finds an executable on PATH (after `extend_path`).
pub fn which(name: &str) -> Option<PathBuf> {
    extend_path();
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        vec![".exe".into(), ".cmd".into(), ".bat".into(), "".into()]
    } else {
        vec!["".into()]
    };
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let p = dir.join(format!("{name}{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// A `Command` that does not flash a console window on Windows.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

pub fn tokio_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut c = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        c.creation_flags(0x0800_0000);
    }
    c
}

/// Writes a file atomically (temp file + rename), 0600 on Unix when `private`.
pub fn write_atomic(path: &std::path::Path, data: &[u8], private: bool) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, data)?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = private;
    std::fs::rename(&tmp, path)
}

/// A random secret of `n` URL-safe characters.
pub fn token(n: usize) -> String {
    use sha2::Digest;
    let mut b = vec![0u8; n];
    if fill_random(&mut b).is_err() {
        let seed = format!("{}{:p}{}", now_ms(), &b, std::process::id());
        let d = sha2::Sha256::digest(seed.as_bytes());
        for (i, x) in b.iter_mut().enumerate() {
            *x = d[i % d.len()];
        }
    }
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    b.iter().map(|x| A[*x as usize % A.len()] as char).collect()
}

fn fill_random(buf: &mut [u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(buf)
    }
    #[cfg(not(unix))]
    {
        use sha2::Digest;
        // Windows: hash high-resolution clocks, the process id and a stack address, per block.
        let mut off = 0;
        let mut round = 0u64;
        while off < buf.len() {
            let mut h = sha2::Sha256::new();
            for _ in 0..32 {
                h.update(format!(
                    "{:?}{}{round}",
                    std::time::Instant::now(),
                    now_ms()
                ));
            }
            h.update(std::process::id().to_le_bytes());
            h.update(format!("{:p}", &off));
            let d = h.finalize();
            let n = (buf.len() - off).min(d.len());
            buf[off..off + n].copy_from_slice(&d[..n]);
            off += n;
            round += 1;
        }
        Ok(())
    }
}

/// Constant-time comparison for secrets.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Today's date as YYYY-MM-DD in local time.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%dT%H%M%S").to_string()
}

#[cfg(test)]
mod loopback_tests {
    use super::is_loopback_url;

    #[test]
    fn only_this_computer() {
        for ok in [
            "http://127.0.0.1:8765",
            "http://127.0.0.1:47770/api/search",
            "http://127.1.2.3:80/",
            "http://localhost:9931/v1",
            "http://LOCALHOST:8080",
            "http://[::1]:8080/",
            "https://127.0.0.1:8443",
        ] {
            assert!(is_loopback_url(ok), "{ok} should be local");
        }
        for bad in [
            "http://127.0.0.1:1@evil.com/",
            "http://127.0.0.1.evil.com:8080",
            "http://localhost.evil.com",
            "http://localhost@evil.com",
            "http://user:pw@127.0.0.1:8080",
            "http://10.0.0.5:8080",
            "http://192.168.1.10",
            "http://[::ffff:8.8.8.8]",
            "file:///etc/passwd",
            "ftp://127.0.0.1/",
            "127.0.0.1:8080",
            "",
        ] {
            assert!(!is_loopback_url(bad), "{bad} should not be local");
        }
    }
}
