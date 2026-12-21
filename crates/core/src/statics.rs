//! Static spaces: Spaces serves the folder itself on the space's own port (its own origin, so the
//! page can't read Spaces' API), with a strict CSP: no outside requests without the internet
//! permission. `/_spaces/v1/*` is the models API, with the space's token added here, so no secret
//! ever lives in the page.

use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, Result};
use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::sync::watch;

use crate::modelapi;

pub fn csp(network: bool) -> String {
    let ext = if network { " https:" } else { "" };
    format!(
        "default-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:{ext}; \
connect-src 'self'{ext}; img-src 'self' data: blob:{ext}; media-src 'self' data: blob:{ext}; \
font-src 'self' data:{ext}; object-src 'none'; base-uri 'self'; form-action 'self'; \
frame-ancestors 'self' http://127.0.0.1:* http://localhost:* tauri: https://tauri.localhost"
    )
}

/// A path inside the folder, or None (no `..`, no hidden files, no managed folders).
fn safe(root: &Path, uri_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(uri_path.trim_start_matches('/'));
    let mut p = PathBuf::new();
    for c in Path::new(&decoded).components() {
        match c {
            Component::Normal(s) => {
                let s = s.to_string_lossy();
                if s.starts_with('.') || s == "node_modules" || s == "__pycache__" {
                    return None;
                }
                p.push(s.as_ref());
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    let full = root.join(&p);
    let full = if full.is_dir() {
        full.join("index.html")
    } else {
        full
    };
    let real = full.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    real.starts_with(&root).then_some(real)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Starts serving a static space; it stops when `stop` changes.
pub async fn start(
    slug: &str,
    dir: &Path,
    port: u16,
    network: bool,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| anyhow!("el puerto {port} está ocupado: {e}"))?;
    let root = dir.to_path_buf();
    let slug = slug.to_string();
    let policy = csp(network);
    let app = axum::Router::new()
        .fallback(move |req: Request| {
            let root = root.clone();
            let slug = slug.clone();
            let policy = policy.clone();
            async move { serve(req, &root, &slug, port, &policy).await }
        })
        .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024));
    tokio::spawn(async move {
        let _ = axum::serve(l, app)
            .with_graceful_shutdown(async move {
                let _ = stop.changed().await;
            })
            .await;
    });
    Ok(())
}

async fn serve(req: Request, root: &Path, slug: &str, port: u16, policy: &str) -> Response {
    // Only this computer, by its own name (no DNS rebinding).
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return (StatusCode::FORBIDDEN, "host not allowed").into_response();
    }
    let path = req.uri().path().to_string();
    if let Some(rest) = path.strip_prefix("/_spaces") {
        let method = req.method().as_str().to_string();
        let body = axum::body::to_bytes(req.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap_or_default();
        return modelapi::serve_for(slug, &method, rest, &body).await;
    }
    if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(file) = safe(root, &path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    match tokio::fs::read(&file).await {
        Ok(data) => {
            let mime = mime_guess::from_path(&file).first_or_octet_stream();
            let mut r = (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, "no-cache".to_string()),
                ],
                data,
            )
                .into_response();
            let h = r.headers_mut();
            if let Ok(v) = HeaderValue::from_str(policy) {
                h.insert(header::CONTENT_SECURITY_POLICY, v);
            }
            h.insert(
                "x-content-type-options",
                HeaderValue::from_static("nosniff"),
            );
            h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
            r
        }
        Err(_) => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("index.html"), "x").unwrap();
        std::fs::create_dir(t.path().join(".spaces")).unwrap();
        std::fs::write(t.path().join(".spaces/secret"), "x").unwrap();
        assert!(safe(t.path(), "/").is_some());
        assert!(safe(t.path(), "/index.html").is_some());
        assert!(safe(t.path(), "/../etc/passwd").is_none());
        assert!(safe(t.path(), "/.spaces/secret").is_none());
        assert!(safe(t.path(), "/%2e%2e/x").is_none());
        assert!(safe(t.path(), "/nope.js").is_none());
    }

    #[test]
    fn policy() {
        assert!(
            !csp(false).contains(" https:;") && !csp(false).contains("connect-src 'self' https:")
        );
        assert!(csp(true).contains("connect-src 'self' https:"));
    }
}
