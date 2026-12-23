//! Spaces' local server (`127.0.0.1:47990`): the app itself and its JSON API. It only answers on
//! loopback, checks the Host header (no DNS rebinding) and requires `X-Spaces: 1` on every request
//! that changes something (no cross-site requests). Spaces themselves never reach it: their code
//! talks to the separate models API (`modelapi`).

use std::net::SocketAddr;

use axum::body::Bytes;
use axum::extract::{Path as AxPath, Query, Request};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::store::Store;
use crate::{access, approvals, mcp, models, remote, runners, sandbox, settings, supervisor, util};

#[derive(rust_embed::RustEmbed)]
#[folder = "../../apps/desktop/dist"]
struct Ui;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError(StatusCode::BAD_REQUEST, e.to_string())
    }
}

type R<T = Json<Value>> = Result<T, ApiError>;

fn store() -> Result<Store, ApiError> {
    let s = settings::load();
    let dir = s
        .spaces_dir
        .ok_or_else(|| ApiError(StatusCode::CONFLICT, "no_folder".into()))?;
    access::gate(&dir).map_err(|code| ApiError(StatusCode::CONFLICT, code.into()))?;
    Store::open(&dir).map_err(ApiError::from)
}

fn ok() -> R {
    Ok(Json(json!({"ok": true})))
}

// ---------- guard ----------

async fn guard(
    axum::extract::State(port): axum::extract::State<u16>,
    req: Request,
    next: Next,
) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !allowed.iter().any(|a| a == host) {
        return (StatusCode::FORBIDDEN, "host not allowed").into_response();
    }
    let m = req.method().clone();
    if m != Method::GET && m != Method::HEAD && m != Method::OPTIONS {
        let marked = req.headers().get("x-spaces").and_then(|v| v.to_str().ok()) == Some("1");
        if !marked {
            return (StatusCode::FORBIDDEN, "missing X-Spaces header").into_response();
        }
    }
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("referrer-policy", "no-referrer".parse().unwrap());
    r
}

// ---------- static UI ----------

/// The app's page: scripts only from the app itself, no plugins, and only pages on this computer
/// (AI WorkStudio) may frame it. Spaces are shown in iframes from their own ports.
pub const UI_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; \
frame-src http://127.0.0.1:* http://localhost:*; object-src 'none'; base-uri 'none'; form-action 'none'; \
frame-ancestors 'self' http://127.0.0.1:* http://localhost:* tauri: https://tauri.localhost";

async fn ui(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let (file, served) = match Ui::get(path) {
        Some(f) => (Some(f), path),
        None if !path.contains('.') => (Ui::get("index.html"), "index.html"),
        None => (None, path),
    };
    match file {
        Some(f) => {
            let mime = mime_guess::from_path(served).first_or_octet_stream();
            let cache = if served.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            let mut r = (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, cache.to_string()),
                ],
                f.data.into_owned(),
            )
                .into_response();
            if mime.essence_str() == "text/html" {
                r.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    header::HeaderValue::from_static(UI_CSP),
                );
            }
            r
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

// ---------- status and settings ----------

async fn status() -> Json<Value> {
    let s = settings::load();
    let native = sandbox::native();
    Json(json!({
        "app": "spaces",
        "version": crate::VERSION,
        "platform": std::env::consts::OS,
        "onboarded": s.spaces_dir.is_some(),
        "spaces_dir": s.spaces_dir,
        "english": s.english(),
        "running": supervisor::get().running().len(),
        "models_api_port": crate::modelapi::port(),
        "sandbox": {
            "native": native.name(),
            "native_missing": sandbox::available(native).err(),
            "docker": sandbox::docker_path().is_some(),
        },
        "tools": {
            "uv": util::which("uv").is_some(),
            "node": util::which("node").is_some(),
            "npm": util::which("npm").is_some(),
            "docker": sandbox::docker_path().is_some(),
            "bwrap": util::which("bwrap").is_some(),
        },
    }))
}

async fn get_settings() -> Json<Value> {
    Json(settings::load().public())
}

async fn put_settings(Json(patch): Json<Value>) -> R {
    let mut s = settings::load();
    s.merge(&patch)?;
    settings::save(&s);
    Ok(Json(s.public()))
}

#[derive(Deserialize)]
struct Folder {
    #[serde(default)]
    path: String,
}

async fn pick() -> R {
    let s = settings::load();
    let title = settings::tr(
        &s,
        "Elegí la carpeta de tus spaces",
        "Choose the folder for your spaces",
    )
    .to_string();
    let p = tokio::task::spawn_blocking(move || crate::pick_folder(&title))
        .await
        .unwrap_or(None);
    Ok(Json(json!({"path": p})))
}

async fn set_folder(Json(b): Json<Folder>) -> R {
    let p = util::expand(b.path.trim());
    if p.as_os_str().is_empty() || !p.is_absolute() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "elegí una carpeta (ruta completa)".into(),
        ));
    }
    // Never inside Spaces' own data, where approvals and logs live.
    if p.starts_with(util::home_dir()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "esa carpeta es de Spaces: elegí otra".into(),
        ));
    }
    settle(&p).await?;
    let st = Store::open(&p)?;
    supervisor::stop_all().await;
    let mut s = settings::load();
    s.spaces_dir = Some(st.root.clone());
    s.onboarded = true;
    settings::save(&s);
    Ok(Json(json!({"path": st.root})))
}

/// Waits for the user's answer to macOS about a folder they just chose.
async fn settle(dir: &std::path::Path) -> Result<(), ApiError> {
    access::retry();
    for _ in 0..600 {
        match access::gate(dir) {
            Ok(()) => return Ok(()),
            Err(access::WAITING) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
            Err(code) => return Err(ApiError(StatusCode::CONFLICT, code.into())),
        }
    }
    Err(ApiError(StatusCode::CONFLICT, access::WAITING.into()))
}

/// Takes the whole spaces folder somewhere else (out of Documents, where macOS asks about it) and
/// uses it from there. A single rename: it is either in the old place or in the new one.
async fn move_folder(Json(b): Json<Folder>) -> R {
    let from = store()?.root;
    let to = util::expand(b.path.trim());
    supervisor::stop_all().await;
    crate::store::relocate(&from, &to)?;
    // Python environments keep full paths inside: they are made again on the next run.
    let st = Store::open(&to)?;
    for (slug, _) in st.list() {
        let _ = std::fs::remove_file(sandbox::run_dir(&slug).join("setup.key"));
        let _ = std::fs::remove_dir_all(st.dir(&slug)?.join(".venv"));
    }
    let mut s = settings::load();
    s.spaces_dir = Some(st.root.clone());
    settings::save(&s);
    Ok(Json(json!({"path": st.root})))
}

// ---------- permissions of this computer ----------

async fn access_get() -> R {
    let v = tokio::task::spawn_blocking(|| access::public(&settings::load()))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(v))
}

async fn access_retry() -> R {
    access::retry();
    access_get().await
}

async fn access_system() -> R {
    access::open_system_settings()?;
    ok()
}

// ---------- spaces ----------

async fn list() -> R {
    let st = store()?;
    let pending = approvals::pending();
    let items: Vec<Value> = st
        .list()
        .iter()
        .map(|(slug, m)| {
            let mut v = mcp::space_summary(&st, slug, m);
            v["pending"] = json!(pending.iter().filter(|r| &r.slug == slug).count());
            if let Ok(m) = m {
                v["models"] = json!(m.models);
                v["asks_network"] = json!(m.permissions.network);
            }
            v
        })
        .collect();
    Ok(Json(json!(items)))
}

#[derive(Deserialize)]
struct NewSpace {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    description: String,
}

async fn create(Json(b): Json<NewSpace>) -> R {
    let st = store()?;
    let has_ui = runners::get(&b.kind).is_some_and(|r| r.has_ui);
    let port = if has_ui { st.free_port(&[]) } else { 0 };
    let m = st.create(&b.name, &b.kind, &b.description, port)?;
    Ok(Json(json!(m)))
}

async fn detail(AxPath(slug): AxPath<String>) -> R {
    let st = store()?;
    let m = st.manifest(&slug)?;
    Ok(Json(json!({
        "manifest": m,
        "readme": st.readme(&slug),
        "files": st.files(&slug)?,
        "state": supervisor::public_state(&slug),
        "permissions": approvals::grant(&slug),
        "pending": approvals::pending().into_iter().filter(|r| r.slug == slug).collect::<Vec<_>>(),
        "path": st.dir(&slug)?,
        "size": st.size(&slug),
        "runner": runners::get(&m.kind).map(|r| json!({"has_ui": r.has_ui, "needs": r.needs(), "label": r.label, "label_en": r.label_en})),
    })))
}

/// Deleting from the app: the user confirmed in the interface.
async fn delete_space(AxPath(slug): AxPath<String>) -> R {
    let st = store()?;
    supervisor::stop(&slug).await;
    st.delete_space(&slug)?;
    approvals::forget(&slug);
    supervisor::get().forget(&slug);
    let _ = std::fs::remove_dir_all(sandbox::run_dir(&slug));
    ok()
}

async fn run(AxPath(slug): AxPath<String>) -> R {
    let st = store()?;
    match supervisor::run(&st, &slug).await {
        Ok(_) => Ok(Json(supervisor::public_state(&slug))),
        Err(e) => {
            let msg = e.to_string();
            if msg.starts_with("needs_approval") {
                return Err(ApiError(StatusCode::CONFLICT, msg));
            }
            Err(ApiError(StatusCode::BAD_REQUEST, msg))
        }
    }
}

async fn stop(AxPath(slug): AxPath<String>) -> R {
    supervisor::stop(&slug).await;
    Ok(Json(supervisor::public_state(&slug)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LogsQ {
    lines: Option<usize>,
}

async fn logs(AxPath(slug): AxPath<String>, Query(q): Query<LogsQ>) -> R {
    let n = q.lines.unwrap_or(400).clamp(1, 3000);
    Ok(Json(
        json!({"lines": supervisor::logs(&slug, n), "state": supervisor::public_state(&slug)}),
    ))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FileQ {
    path: String,
}

async fn read_file(AxPath(slug): AxPath<String>, Query(q): Query<FileQ>) -> R {
    let st = store()?;
    let b = st.read(&slug, &q.path)?;
    Ok(Json(match String::from_utf8(b) {
        Ok(t) => json!({"path": q.path, "text": t}),
        Err(e) => json!({"path": q.path, "binary": true, "size": e.into_bytes().len()}),
    }))
}

#[derive(Deserialize)]
struct WriteFile {
    path: String,
    content: String,
}

async fn write_file(AxPath(slug): AxPath<String>, Json(b): Json<WriteFile>) -> R {
    store()?.write(&slug, &b.path, b.content.as_bytes())?;
    ok()
}

/// Uploads a file into a space (raw body; `?path=` relative to the space).
async fn upload(AxPath(slug): AxPath<String>, Query(q): Query<FileQ>, body: Bytes) -> R {
    store()?.write(&slug, &q.path, &body)?;
    ok()
}

async fn delete_file(AxPath(slug): AxPath<String>, Query(q): Query<FileQ>) -> R {
    store()?.delete_file(&slug, &q.path)?;
    ok()
}

/// Opens a running space in the system browser.
async fn open_browser(AxPath(slug): AxPath<String>) -> R {
    let st = supervisor::get().state(&slug);
    if st.status != "running" || st.port == 0 {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "el space no está corriendo".into(),
        ));
    }
    crate::open_url(&format!("http://127.0.0.1:{}/", st.port))
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    ok()
}

async fn open_folder(AxPath(slug): AxPath<String>) -> R {
    let st = store()?;
    let d = st.dir(&slug)?;
    crate::open_url(&d.to_string_lossy())
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    ok()
}

#[derive(Deserialize)]
struct Perms {
    network: Option<bool>,
    docker: Option<bool>,
}

/// The switches in a space's page. Turning internet on also asks for it in space.json, so the
/// manifest says what the space uses.
async fn permissions(AxPath(slug): AxPath<String>, Json(b): Json<Perms>) -> R {
    let st = store()?;
    let mut m = st.manifest(&slug)?;
    if let Some(n) = b.network {
        if m.permissions.network != n {
            m.permissions.network = n;
            st.save_manifest(&m)?;
        }
    }
    let g = approvals::set(&slug, b.network, b.docker)?;
    Ok(Json(json!(g)))
}

// ---------- approvals ----------

async fn approvals_list() -> Json<Value> {
    Json(approvals::public())
}

#[derive(Deserialize)]
struct Answer {
    approve: bool,
}

async fn answer(AxPath(id): AxPath<String>, Json(b): Json<Answer>) -> R {
    let r = approvals::answer(&id, b.approve)?;
    if b.approve {
        let st = store()?;
        match r.kind.as_str() {
            "delete" => {
                supervisor::stop(&r.slug).await;
                st.delete_space(&r.slug)?;
                approvals::forget(&r.slug);
                supervisor::get().forget(&r.slug);
                let _ = std::fs::remove_dir_all(sandbox::run_dir(&r.slug));
            }
            "network" => {
                if let Ok(mut m) = st.manifest(&r.slug) {
                    if !m.permissions.network {
                        m.permissions.network = true;
                        st.save_manifest(&m)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Json(json!(r)))
}

// ---------- models, templates, MCP ----------

async fn models_list() -> Json<Value> {
    let s = settings::load();
    Json(json!(models::list(&s).await))
}

async fn templates() -> Json<Value> {
    Json(json!(runners::RUNNERS
        .iter()
        .map(|r| json!({
            "type": r.kind, "label": r.label, "label_en": r.label_en,
            "description": r.description, "description_en": r.description_en,
            "icon": r.icon, "has_ui": r.has_ui, "needs": r.needs(),
            "ready": r.needs().iter().all(|n| if *n == "docker" { sandbox::docker_path().is_some() } else { util::which(n).is_some() }),
        }))
        .collect::<Vec<_>>()))
}

async fn mcp_rpc(Json(msg): Json<Value>) -> Response {
    match mcp::handle(&msg, false).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn mcp_info() -> Json<Value> {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "spaces".into());
    Json(json!({
        "command": exe,
        "args": ["mcp"],
        "tools": mcp::tools().iter().map(|t| t["name"].clone()).collect::<Vec<_>>(),
    }))
}

// ---------- remote ----------

async fn remote_get() -> Json<Value> {
    Json(remote::public().await)
}

async fn remote_put(Json(b): Json<Value>) -> R {
    Ok(Json(remote::configure(&b).await?))
}

async fn remote_regen() -> R {
    Ok(Json(remote::regenerate().await?))
}

async fn remote_test(Json(b): Json<Value>) -> Json<Value> {
    Json(remote::selftest(b["url"].as_str().unwrap_or("")).await)
}

async fn remote_install() -> R {
    remote::install_start();
    ok()
}

async fn remote_retry() -> R {
    remote::start(false).await?;
    Ok(Json(remote::public().await))
}

async fn workstudio_open() -> R {
    remote::open_workstudio()?;
    ok()
}

async fn quit() -> R {
    crate::quit();
    ok()
}

// ---------- server ----------

pub fn router(port: u16) -> Router {
    let api = Router::new()
        .route("/api/status", get(status))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/pick-folder", post(pick))
        .route("/api/folder", post(set_folder))
        .route("/api/folder/move", post(move_folder))
        .route("/api/access", get(access_get))
        .route("/api/access/retry", post(access_retry))
        .route("/api/access/system-settings", post(access_system))
        .route("/api/spaces", get(list).post(create))
        .route("/api/spaces/{slug}", get(detail).delete(delete_space))
        .route("/api/spaces/{slug}/run", post(run))
        .route("/api/spaces/{slug}/stop", post(stop))
        .route("/api/spaces/{slug}/logs", get(logs))
        .route(
            "/api/spaces/{slug}/file",
            get(read_file).put(write_file).delete(delete_file),
        )
        .route("/api/spaces/{slug}/upload", post(upload))
        .route("/api/spaces/{slug}/open-folder", post(open_folder))
        .route("/api/spaces/{slug}/open", post(open_browser))
        .route("/api/spaces/{slug}/permissions", post(permissions))
        .route("/api/approvals", get(approvals_list))
        .route("/api/approvals/{id}", post(answer))
        .route("/api/models", get(models_list))
        .route("/api/templates", get(templates))
        .route("/api/mcp", get(mcp_info).post(mcp_rpc))
        .route("/api/remote", get(remote_get).put(remote_put))
        .route("/api/remote/regenerate", post(remote_regen))
        .route("/api/remote/test", post(remote_test))
        .route("/api/remote/install", post(remote_install))
        .route("/api/remote/retry", post(remote_retry))
        .route("/api/workstudio/open", post(workstudio_open))
        .route("/api/quit", post(quit))
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::store::MAX_FILE + 1024,
        ));
    api.fallback(ui)
        .layer(middleware::from_fn_with_state(port, guard))
}

pub async fn bind(port: u16) -> anyhow::Result<(tokio::net::TcpListener, u16)> {
    for p in [port, 0] {
        if let Ok(l) = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], p))).await {
            let real = l.local_addr()?.port();
            // WorkStudio and `spaces mcp` look here when it isn't the default.
            let pf = crate::port_file();
            if real != crate::DEFAULT_PORT {
                let _ = util::write_atomic(&pf, real.to_string().as_bytes(), false);
            } else {
                let _ = std::fs::remove_file(&pf);
            }
            return Ok((l, real));
        }
    }
    anyhow::bail!("no free port")
}

pub async fn serve(listener: tokio::net::TcpListener, port: u16) -> anyhow::Result<()> {
    crate::modelapi::listen().await?;
    remote::start_if_enabled();
    axum::serve(listener, router(port))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    supervisor::stop_all().await;
    remote::stop().await;
    Ok(())
}

/// Is a Spaces server already answering on this port?
pub async fn running_on(port: u16) -> bool {
    let Ok(c) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(800))
        .no_proxy()
        .build()
    else {
        return false;
    };
    match c
        .get(format!("http://127.0.0.1:{port}/api/status"))
        .send()
        .await
    {
        Ok(r) => r
            .text()
            .await
            .map(|t| t.contains("\"spaces\""))
            .unwrap_or(false),
        Err(_) => false,
    }
}
