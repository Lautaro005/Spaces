//! `check_space`: opens a space's page the way a user would and reports what happened.
//!
//! With the desktop app open, the page loads in a hidden window with a small script injected
//! before the page's own: it collects console errors, uncaught exceptions and failed resources,
//! and after the page settles writes a report into the window title, which the app reads (no
//! request leaves the page, so the space's CSP never gets in the way). Without the app, it falls
//! back to an HTTP check: status, type, title and visible text.

use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use crate::util;

pub type CheckFuture = Pin<Box<dyn Future<Output = Option<Value>> + Send>>;
pub type Checker = Box<dyn Fn(String) -> CheckFuture + Send + Sync>;

static CHECKER: OnceLock<Checker> = OnceLock::new();

/// Set by the desktop shell: opens `url` in a hidden window and returns the report.
pub fn set_checker(f: Checker) {
    let _ = CHECKER.set(f);
}

pub const TITLE_PREFIX: &str = "SPACESCHECK:";

/// The script the hidden window runs before the page.
pub const INIT_SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const errors = [];
  const push = (kind, msg) => { if (errors.length < 50) errors.push({ kind, message: String(msg).slice(0, 500) }); };
  const orig = console.error.bind(console);
  console.error = (...a) => { push("console", a.map(String).join(" ")); orig(...a); };
  window.addEventListener("error", (e) => {
    if (e.target && e.target !== window && (e.target.src || e.target.href)) push("resource", "failed to load " + (e.target.src || e.target.href));
    else push("exception", (e.message || "error") + (e.filename ? " at " + e.filename + ":" + e.lineno : ""));
  }, true);
  window.addEventListener("unhandledrejection", (e) => push("promise", e.reason && (e.reason.stack || e.reason.message) || e.reason));
  const report = () => {
    const body = document.body;
    const text = body ? (body.innerText || "").replace(/\s+\n/g, "\n").trim().slice(0, 3000) : "";
    const r = { loaded: document.readyState, title: document.title.startsWith("SPACESCHECK:") ? "" : document.title, text,
      elements: document.getElementsByTagName("*").length, buttons: document.querySelectorAll("button, [role=button], input[type=submit]").length,
      inputs: document.querySelectorAll("input, textarea, select").length, errors };
    const json = JSON.stringify(r);
    const b64 = btoa(unescape(encodeURIComponent(json)));
    document.title = "SPACESCHECK:" + b64;
    setInterval(() => { document.title = "SPACESCHECK:" + b64; }, 300);
  };
  const settle = () => setTimeout(report, 3500);
  if (document.readyState === "complete") settle(); else window.addEventListener("load", settle);
  setTimeout(report, 15000);
})();
"#;

/// Decodes the report from a window title.
pub fn decode_title(title: &str) -> Option<Value> {
    let b64 = title.strip_prefix(TITLE_PREFIX)?;
    let bytes = b64_decode(b64)?;
    serde_json::from_slice(&bytes).ok()
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let v = A.iter().position(|x| *x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub async fn check(port: u16, path: &str) -> Result<Value> {
    let url = format!("http://127.0.0.1:{port}{path}");
    if let Some(f) = CHECKER.get() {
        if let Ok(Some(mut r)) = tokio::time::timeout(Duration::from_secs(30), f(url.clone())).await
        {
            let errors = r["errors"].as_array().map(|a| a.len()).unwrap_or(0);
            r["ok"] = json!(errors == 0 && !r["text"].as_str().unwrap_or("").is_empty());
            r["method"] = json!("browser");
            r["url"] = json!(url);
            return Ok(r);
        }
    }
    http_check(&url).await
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let lower = html.to_ascii_lowercase();
    let mut skip_until: Option<&str> = None;
    let mut i = 0;
    let b = html.as_bytes();
    while i < b.len() {
        if let Some(end) = skip_until {
            if lower[i..].starts_with(end) {
                i += end.len();
                skip_until = None;
            } else {
                i += 1;
            }
            continue;
        }
        if lower[i..].starts_with("<script") {
            skip_until = Some("</script>");
            continue;
        }
        if lower[i..].starts_with("<style") {
            skip_until = Some("</style>");
            continue;
        }
        let c = b[i];
        if c == b'<' {
            in_tag = true;
        } else if c == b'>' {
            in_tag = false;
            out.push(' ');
        } else if !in_tag {
            let ch_len = html[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            out.push_str(&html[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn http_check(url: &str) -> Result<Value> {
    let c = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(3))
        .timeout(Duration::from_secs(30))
        .build()?;
    let r = c.get(url).send().await?;
    let status = r.status().as_u16();
    let ct = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = r.text().await.unwrap_or_default();
    let title = body
        .find("<title>")
        .and_then(|i| {
            body[i + 7..]
                .find("</title>")
                .map(|j| body[i + 7..i + 7 + j].trim().to_string())
        })
        .unwrap_or_default();
    let text = strip_tags(&body);
    Ok(json!({
        "method": "http",
        "url": url,
        "ok": status < 400,
        "status": status,
        "content_type": ct,
        "title": title,
        "text": util::clip(&text, 3000),
        "note": "HTTP check only (open the Spaces app to also run the page and catch JavaScript errors). Pages built with JavaScript (Gradio, Streamlit, Vite) show little text here.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_roundtrip() {
        // btoa(unescape(encodeURIComponent('{"a":"ñ"}')))
        let t = "SPACESCHECK:eyJhIjoiw7EifQ==";
        assert_eq!(decode_title(t), Some(json!({"a": "ñ"})));
        assert_eq!(decode_title("Other"), None);
    }

    #[test]
    fn tags() {
        assert_eq!(
            strip_tags("<p>Hola <b>mundo</b></p><script>x()</script><style>p{}</style>ñ"),
            "Hola mundo ñ"
        );
    }
}
