//! The models API spaces use: OpenAI-compatible `/v1/models` and `/v1/chat/completions` on its own
//! listener (`127.0.0.1:47992`), apart from the app's API so a space can never reach the rest of
//! Spaces. Each run gets a token of its own; the token says which space is asking, and that space
//! only sees the models its `space.json` allows. No key or login ever enters a space.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::store::Store;
use crate::{models, settings, util};

pub const DEFAULT_PORT: u16 = 47992;

static PORT: OnceLock<u16> = OnceLock::new();

/// The port the models API listens on (after `listen`).
pub fn port() -> u16 {
    *PORT.get().unwrap_or(&DEFAULT_PORT)
}

fn tokens() -> &'static Mutex<HashMap<String, String>> {
    static T: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A token for a space's run (the same one while it runs).
pub fn register(slug: &str) -> String {
    let mut t = tokens().lock().unwrap();
    if let Some((tok, _)) = t.iter().find(|(_, s)| s.as_str() == slug) {
        return tok.clone();
    }
    let tok = format!("sp-{}", util::token(40));
    t.insert(tok.clone(), slug.to_string());
    tok
}

pub fn unregister(slug: &str) {
    tokens().lock().unwrap().retain(|_, s| s != slug);
}

fn slug_for(token: &str) -> Option<String> {
    let t = tokens().lock().unwrap();
    t.iter()
        .find(|(k, _)| util::ct_eq(k.as_bytes(), token.as_bytes()))
        .map(|(_, s)| s.clone())
}

fn err(code: StatusCode, msg: &str) -> Response {
    (
        code,
        Json(json!({"error": {"message": msg, "type": "spaces_error"}})),
    )
        .into_response()
}

pub async fn listen() -> anyhow::Result<()> {
    let wanted = std::env::var("SPACES_API_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let mut l = None;
    for p in [wanted, 0] {
        if let Ok(x) = tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            l = Some(x);
            break;
        }
    }
    let l = l.ok_or_else(|| anyhow::anyhow!("no hay un puerto libre para la API de modelos"))?;
    let _ = PORT.set(l.local_addr()?.port());
    let app = axum::Router::new()
        .fallback(handle)
        .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024));
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    Ok(())
}

async fn handle(req: Request) -> Response {
    let token = req
        .headers()
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| {
            h.strip_prefix("Bearer ")
                .or_else(|| h.strip_prefix("bearer "))
        })
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let Some(slug) = slug_for(&token) else {
        return err(StatusCode::UNAUTHORIZED, "token inválido: usá SPACES_TOKEN");
    };
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let body = match axum::body::to_bytes(req.into_body(), 8 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return err(StatusCode::PAYLOAD_TOO_LARGE, "pedido demasiado grande"),
    };
    serve_for(&slug, method.as_str(), &path, &body).await
}

/// Answers a models API request for a space (also used by the static spaces' `/_spaces/v1`).
pub async fn serve_for(slug: &str, method: &str, path: &str, body: &[u8]) -> Response {
    let s = settings::load();
    let Some(dir) = s.spaces_dir.clone() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "Spaces no tiene carpeta");
    };
    let manifest = match Store::new(dir).manifest(slug) {
        Ok(m) => m,
        Err(e) => return err(StatusCode::NOT_FOUND, &e.to_string()),
    };
    let path = path.trim_end_matches('/');
    match (method, path) {
        ("GET", "/v1/models") => {
            let list: Vec<Value> = models::list(&s)
                .await
                .into_iter()
                .filter(|m| manifest.allows_model(&m.id))
                .map(
                    |m| json!({"id": m.id, "object": "model", "owned_by": m.group, "name": m.name}),
                )
                .collect();
            Json(json!({"object": "list", "data": list})).into_response()
        }
        ("POST", "/v1/chat/completions") => {
            let Ok(req) = serde_json::from_slice::<Value>(body) else {
                return err(StatusCode::BAD_REQUEST, "el cuerpo no es JSON");
            };
            let model = req["model"].as_str().unwrap_or("").to_string();
            if model.is_empty() {
                return err(StatusCode::BAD_REQUEST, "falta «model»");
            }
            if !manifest.allows_model(&model) {
                return err(
                    StatusCode::FORBIDDEN,
                    &format!("este space no tiene permitido «{model}»: agregalo en «models» de space.json"),
                );
            }
            match models::complete(&s, &model, req).await {
                Ok(r) => r,
                Err(e) => err(StatusCode::BAD_GATEWAY, &e.to_string()),
            }
        }
        _ => {
            let mut r = Response::new(Body::from("not found"));
            *r.status_mut() = StatusCode::NOT_FOUND;
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_per_space() {
        let a = register("alpha");
        assert_eq!(register("alpha"), a);
        let b = register("beta");
        assert_ne!(a, b);
        assert_eq!(slug_for(&a).as_deref(), Some("alpha"));
        unregister("alpha");
        assert_eq!(slug_for(&a), None);
        assert_eq!(slug_for("nope"), None);
    }
}
