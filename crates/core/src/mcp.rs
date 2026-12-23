//! The MCP server: what an AI can do with Spaces. One implementation (`handle`) answers the three
//! ways in: `spaces mcp` over stdio (a thin client that forwards to the running app, starting it
//! if needed), `POST /api/mcp` on the app, and the URL access (`remote.rs`).
//!
//! An AI can list, create, read, edit, run, stop, test and use spaces and see the models. What it
//! can't do is decide for the user: deleting a space, giving it internet or running Docker only
//! leave a request that the user answers in the app.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use crate::manifest::Manifest;
use crate::store::Store;
use crate::{approvals, checker, models, runners, settings, supervisor, util};

pub const PROTOCOL: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Spaces runs local mini apps (\"spaces\") that you build, test and use. \
Each space is a folder with its code, README.md and space.json (name, type, run command, port, models, permissions). \
Types: static (HTML/CSS/JS), gradio, streamlit, node, docker, tool (functions you call as MCP tools). \
Workflow: list_templates -> create_space -> read/write/edit_file -> run_space -> space_logs / check_space / call_space to test -> fix -> tell the user it is ready. \
Spaces run sandboxed: only their own folder, no internet unless the user approves it (request_permission). \
To use a model inside a space, call the OpenAI-compatible API at SPACES_API_URL with SPACES_TOKEN (static pages: /_spaces/v1); \
list_models shows what exists and the space's space.json `models` decides what it may use. \
Deleting a space or running a Docker space needs the user's approval in the app.";

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required},
    })
}

fn slug_p() -> Value {
    json!({"type": "string", "description": "The space's slug (its folder name), from list_spaces."})
}

pub fn tools() -> Vec<Value> {
    let kinds = runners::kinds();
    vec![
        tool("list_templates", "Kinds of space and what each starting template has.", json!({}), &[]),
        tool("list_spaces", "Every space with its type, status (running/stopped), port and version.", json!({}), &[]),
        tool("get_space", "A space's manifest (space.json), README, file list, status and pending requests.", json!({"slug": slug_p()}), &["slug"]),
        tool(
            "create_space",
            "Creates a space from its kind's template. Returns its slug and files. Then edit the files to build the app.",
            json!({
                "name": {"type": "string"},
                "type": {"type": "string", "enum": kinds},
                "description": {"type": "string"}
            }),
            &["name", "type"],
        ),
        tool("list_files", "Files of a space (without .venv, node_modules and Spaces' own .spaces folder).", json!({"slug": slug_p()}), &["slug"]),
        tool("read_file", "Reads a file of a space (path relative to its folder).", json!({"slug": slug_p(), "path": {"type": "string"}}), &["slug", "path"]),
        tool(
            "write_file",
            "Creates or replaces a file of a space. space.json is validated.",
            json!({"slug": slug_p(), "path": {"type": "string"}, "content": {"type": "string"}}),
            &["slug", "path", "content"],
        ),
        tool(
            "edit_file",
            "Replaces `old` with `new` in a file; `old` must appear exactly once.",
            json!({"slug": slug_p(), "path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}}),
            &["slug", "path", "old", "new"],
        ),
        tool("delete_file", "Deletes a file or folder inside a space (not space.json).", json!({"slug": slug_p(), "path": {"type": "string"}}), &["slug", "path"]),
        tool(
            "update_manifest",
            "Changes fields of space.json (name, description, version, run, models, tools, icon, image). Asking for permissions here does nothing: use request_permission.",
            json!({"slug": slug_p(), "fields": {"type": "object"}}),
            &["slug", "fields"],
        ),
        tool("run_space", "Runs a space (installs its dependencies the first time) and waits until it answers. Returns its URL.", json!({"slug": slug_p()}), &["slug"]),
        tool("stop_space", "Stops a running space.", json!({"slug": slug_p()}), &["slug"]),
        tool("space_status", "Status, port, URL, sandbox and last error of a space.", json!({"slug": slug_p()}), &["slug"]),
        tool("space_logs", "Last lines of a space's output (setup and run).", json!({"slug": slug_p(), "lines": {"type": "integer", "default": 120}}), &["slug"]),
        tool(
            "call_space",
            "Sends an HTTP request to a running space (to test its pages and APIs, including Gradio's /gradio_api). Returns status and body.",
            json!({
                "slug": slug_p(),
                "path": {"type": "string", "description": "Starts with /"},
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"], "default": "GET"},
                "body": {"description": "JSON value or string"},
                "headers": {"type": "object"}
            }),
            &["slug", "path"],
        ),
        tool(
            "call_tool",
            "Calls a function a space declares in `tools` of space.json (type tool). Same as the `<slug>__<tool>` tools.",
            json!({"slug": slug_p(), "tool": {"type": "string"}, "args": {"type": "object"}}),
            &["slug", "tool"],
        ),
        tool(
            "check_space",
            "Opens a running space's page like a user would (in a hidden window of the Spaces app when it is open) and returns console errors, the visible text and whether it loaded. Without the app, an HTTP check.",
            json!({"slug": slug_p(), "path": {"type": "string", "default": "/"}}),
            &["slug"],
        ),
        tool("list_models", "Models available (the same as AI WorkStudio's). A space may use the ones its space.json `models` lists (`ollama:*`, `llamacpp:*`, `*` = any local; Claude Code/Codex/Gemini/OpenCue must be named).", json!({}), &[]),
        tool(
            "request_permission",
            "Asks the user to give a space internet access or to run a Docker space. The user answers in the app.",
            json!({"slug": slug_p(), "permission": {"type": "string", "enum": ["network", "docker"]}, "reason": {"type": "string"}}),
            &["slug", "permission", "reason"],
        ),
        tool("delete_space", "Asks the user to delete a space. Nothing is deleted until they confirm in the app.", json!({"slug": slug_p(), "reason": {"type": "string"}}), &["slug"]),
    ]
}

fn store() -> Result<Store> {
    let s = settings::load();
    let dir = s.spaces_dir.ok_or_else(|| {
        anyhow!(
            "Spaces todavía no tiene carpeta: el usuario la elige al abrir la app por primera vez"
        )
    })?;
    crate::access::gate(&dir).map_err(|code| {
        if code == crate::access::WAITING {
            anyhow!("macOS le está preguntando al usuario si Spaces puede usar la carpeta {}: tiene que responder ese aviso y después volvé a probar", dir.display())
        } else {
            anyhow!("macOS no deja que Spaces use la carpeta {}: el usuario lo cambia en Spaces, Ajustes → Permisos", dir.display())
        }
    })?;
    Store::open(&dir)
}

/// The `<slug>__<tool>` tools of spaces that declare functions.
fn space_tools() -> Vec<Value> {
    let Ok(st) = store() else { return vec![] };
    let mut out = vec![];
    for (slug, m) in st.list() {
        let Ok(m) = m else { continue };
        for t in &m.tools {
            let name: String = format!("{}__{}", slug.replace('-', "_"), t.name)
                .chars()
                .take(64)
                .collect();
            let schema = if t.input_schema.is_object() {
                t.input_schema.clone()
            } else {
                json!({"type": "object", "properties": {}})
            };
            out.push(json!({
                "name": name,
                "description": format!("[{}] {}", m.name, t.description),
                "inputSchema": schema,
            }));
        }
    }
    out
}

fn text(v: Value) -> Value {
    let s = match v {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
    };
    json!({"content": [{"type": "text", "text": s}]})
}

fn str_arg<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("falta «{k}»"))
}

pub fn space_summary(st: &Store, slug: &str, m: &Result<Manifest>) -> Value {
    match m {
        Ok(m) => json!({
            "slug": slug,
            "name": m.name,
            "type": m.kind,
            "description": m.description,
            "version": m.version,
            "icon": m.icon,
            "port": m.run.port,
            "state": supervisor::public_state(slug),
            "has_tools": !m.tools.is_empty(),
            "size": st.size(slug),
        }),
        Err(e) => {
            json!({"slug": slug, "error": e.to_string(), "state": supervisor::public_state(slug)})
        }
    }
}

async fn call(name: &str, a: &Value) -> Result<Value> {
    match name {
        "list_templates" => Ok(json!(runners::RUNNERS
            .iter()
            .map(|r| json!({
                "type": r.kind,
                "label": r.label_en,
                "description": r.description_en,
                "interface": r.has_ui,
                "needs": r.needs(),
                "files": crate::templates::files(r.kind).into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>())),
        "list_spaces" => {
            let st = store()?;
            Ok(json!(st
                .list()
                .iter()
                .map(|(s, m)| space_summary(&st, s, m))
                .collect::<Vec<_>>()))
        }
        "get_space" => {
            let st = store()?;
            let slug = str_arg(a, "slug")?;
            let m = st.manifest(slug)?;
            Ok(json!({
                "manifest": m,
                "readme": st.readme(slug),
                "files": st.files(slug)?,
                "state": supervisor::public_state(slug),
                "permissions": approvals::grant(slug),
                "pending": approvals::pending().into_iter().filter(|r| r.slug == slug).collect::<Vec<_>>(),
            }))
        }
        "create_space" => {
            let st = store()?;
            let port = st.free_port(&[]);
            let m = st.create(
                str_arg(a, "name")?,
                str_arg(a, "type")?,
                a.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                if runners::get(str_arg(a, "type")?).is_some_and(|r| r.has_ui) { port } else { 0 },
            )?;
            Ok(json!({"slug": m.slug, "manifest": m, "files": st.files(&m.slug)?}))
        }
        "list_files" => Ok(json!(store()?.files(str_arg(a, "slug")?)?)),
        "read_file" => {
            let b = store()?.read(str_arg(a, "slug")?, str_arg(a, "path")?)?;
            Ok(match String::from_utf8(b) {
                Ok(t) => json!(t),
                Err(e) => json!(format!("(binary file, {} bytes)", e.into_bytes().len())),
            })
        }
        "write_file" => {
            store()?.write(str_arg(a, "slug")?, str_arg(a, "path")?, str_arg(a, "content")?.as_bytes())?;
            Ok(json!("ok"))
        }
        "edit_file" => {
            store()?.edit(str_arg(a, "slug")?, str_arg(a, "path")?, str_arg(a, "old")?, str_arg(a, "new")?)?;
            Ok(json!("ok"))
        }
        "delete_file" => {
            store()?.delete_file(str_arg(a, "slug")?, str_arg(a, "path")?)?;
            Ok(json!("ok"))
        }
        "update_manifest" => {
            let st = store()?;
            let slug = str_arg(a, "slug")?;
            let m = st.manifest(slug)?;
            let mut v = serde_json::to_value(&m)?;
            let fields = a.get("fields").and_then(|f| f.as_object()).ok_or_else(|| anyhow!("falta «fields»"))?;
            for (k, val) in fields {
                if matches!(k.as_str(), "slug" | "schema" | "created" | "permissions") {
                    continue;
                }
                v[k] = val.clone();
            }
            v["updated"] = json!(util::today());
            let m2: Manifest = serde_json::from_value(v)?;
            st.save_manifest(&m2)?;
            Ok(json!(m2))
        }
        "run_space" => {
            let st = store()?;
            let slug = str_arg(a, "slug")?;
            match supervisor::run(&st, slug).await {
                Ok(_) => Ok(supervisor::public_state(slug)),
                Err(e) if e.to_string().starts_with("needs_approval") => Ok(json!({
                    "status": "waiting_for_user",
                    "message": "This space needs the user's approval to run (Docker). A request is waiting in the Spaces app."
                })),
                Err(e) => Err(anyhow!(
                    "{}\n\nLast output:\n{}",
                    e,
                    supervisor::logs(slug, 40).join("\n")
                )),
            }
        }
        "stop_space" => {
            supervisor::stop(str_arg(a, "slug")?).await;
            Ok(json!("stopped"))
        }
        "space_status" => {
            let slug = str_arg(a, "slug")?;
            store()?.manifest(slug)?;
            Ok(supervisor::public_state(slug))
        }
        "space_logs" => {
            let n = a.get("lines").and_then(|v| v.as_u64()).unwrap_or(120).clamp(1, 2000) as usize;
            Ok(json!(supervisor::logs(str_arg(a, "slug")?, n).join("\n")))
        }
        "call_space" => call_space(a).await,
        "call_tool" => {
            let st = store()?;
            let args = a
                .get("args")
                .or_else(|| a.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            supervisor::call_tool(&st, str_arg(a, "slug")?, str_arg(a, "tool")?, &args).await
        }
        "check_space" => {
            let slug = str_arg(a, "slug")?;
            let st = supervisor::get().state(slug);
            if st.status != "running" || st.port == 0 {
                bail!("el space no está corriendo: usá run_space primero");
            }
            let kind = store()?.manifest(slug)?.kind;
            if kind == "tool" {
                bail!("una herramienta no tiene página: probala con call_tool");
            }
            let path = a.get("path").and_then(|v| v.as_str()).unwrap_or("/");
            let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
            checker::check(st.port, &path).await
        }
        "list_models" => {
            let s = settings::load();
            Ok(json!(models::list(&s).await))
        }
        "request_permission" => {
            let slug = str_arg(a, "slug")?;
            store()?.manifest(slug)?;
            let p = str_arg(a, "permission")?;
            if !["network", "docker"].contains(&p) {
                bail!("permiso desconocido");
            }
            approvals::request(slug, p, a.get("reason").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(json!("Request sent: the user answers it in the Spaces app. Until then the space runs without it."))
        }
        "delete_space" => {
            let slug = str_arg(a, "slug")?;
            store()?.manifest(slug)?;
            approvals::request(slug, "delete", a.get("reason").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(json!("Request sent: nothing is deleted until the user confirms it in the Spaces app."))
        }
        other => {
            // `<slug>__<tool>`
            if let Some((slug_u, t)) = other.split_once("__") {
                let st = store()?;
                let slug = st
                    .list()
                    .into_iter()
                    .map(|(s, _)| s)
                    .find(|s| s.replace('-', "_") == slug_u)
                    .ok_or_else(|| anyhow!("tool desconocida «{other}»"))?;
                return supervisor::call_tool(&st, &slug, t, a).await;
            }
            bail!("tool desconocida «{other}»")
        }
    }
}

async fn call_space(a: &Value) -> Result<Value> {
    let slug = str_arg(a, "slug")?;
    let st = supervisor::get().state(slug);
    if st.status != "running" || st.port == 0 {
        bail!("el space no está corriendo: usá run_space primero");
    }
    let path = str_arg(a, "path")?;
    if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
        bail!("«path» tiene que empezar con /");
    }
    let method = a
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_uppercase();
    let method =
        reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| anyhow!("método inválido"))?;
    // Always the space's own port on this computer: never a redirect elsewhere.
    let c = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    let mut rq = c.request(method, format!("http://127.0.0.1:{}{path}", st.port));
    if let Some(h) = a.get("headers").and_then(|h| h.as_object()) {
        for (k, v) in h {
            if let Some(v) = v.as_str() {
                if !k.eq_ignore_ascii_case("host") {
                    rq = rq.header(k.as_str(), v);
                }
            }
        }
    }
    match a.get("body") {
        Some(Value::String(s)) => rq = rq.body(s.clone()),
        Some(Value::Null) | None => {}
        Some(v) => rq = rq.json(v),
    }
    let r = rq.send().await?;
    let status = r.status().as_u16();
    let ct = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let location = r
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let body = r.bytes().await?;
    let text = String::from_utf8_lossy(&body);
    Ok(json!({
        "status": status,
        "content_type": ct,
        "location": location,
        "body": util::clip(&text, 20_000),
        "bytes": body.len(),
    }))
}

/// Answers one JSON-RPC message (None for notifications).
pub async fn handle(msg: &Value, read_only: bool) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = id?;
    let result: Result<Value> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(|v| v.as_str()).unwrap_or(PROTOCOL),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "spaces", "version": crate::VERSION},
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let mut t = tools();
            t.extend(space_tools());
            if read_only {
                t.retain(|x| READ_ONLY.contains(&x["name"].as_str().unwrap_or("")));
            }
            Ok(json!({"tools": t}))
        }
        "tools/call" => {
            let name = msg
                .pointer("/params/name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = msg
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or(json!({}));
            if read_only && !READ_ONLY.contains(&name) {
                Ok(
                    json!({"content": [{"type": "text", "text": "This connection is read-only."}], "isError": true}),
                )
            } else {
                Ok(match call(name, &args).await {
                    Ok(v) => text(v),
                    Err(e) => {
                        json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true})
                    }
                })
            }
        }
        "resources/list" => Ok(json!({"resources": []})),
        "prompts/list" => Ok(json!({"prompts": []})),
        _ => Err(anyhow!("method not found")),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": e.to_string()}})
        }
    })
}

/// Tools allowed on a read-only URL.
pub const READ_ONLY: &[&str] = &[
    "list_templates",
    "list_spaces",
    "get_space",
    "list_files",
    "read_file",
    "space_status",
    "space_logs",
    "list_models",
];

// ---------- `spaces mcp` over stdio ----------

/// `spaces mcp`: reads JSON-RPC lines on stdin and forwards them to the running app (starting
/// `spaces serve` in the background if it isn't), so runs and logs are shared with the app.
pub fn serve_stdio() -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        let mut out = tokio::io::stdout();
        let mut base: Option<String> = None;
        while let Some(line) = lines.next_line().await? {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(line) else {
                let e = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}});
                out.write_all(format!("{e}\n").as_bytes()).await?;
                out.flush().await?;
                continue;
            };
            if msg.get("id").is_none() {
                continue;
            }
            // initialize answers right away (clients time out if the app takes long to start).
            let reply = if msg.get("method").and_then(|m| m.as_str()) == Some("initialize") {
                handle(&msg, false).await
            } else {
                if base.is_none() {
                    base = Some(ensure_app().await.unwrap_or_default());
                }
                Some(forward(base.as_deref().unwrap_or(""), &msg).await)
            };
            if let Some(r) = reply {
                out.write_all(format!("{r}\n").as_bytes()).await?;
                out.flush().await?;
            }
        }
        Ok(())
    })
}

async fn forward(base: &str, msg: &Value) -> Value {
    let fail = |m: String| json!({"jsonrpc": "2.0", "id": msg.get("id"), "error": {"code": -32000, "message": m}});
    if base.is_empty() {
        return fail("Spaces is not running and could not be started (run `spaces serve`).".into());
    }
    let c = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(1800))
        .build()
        .unwrap_or_default();
    match c
        .post(format!("{base}/api/mcp"))
        .header("X-Spaces", "1")
        .json(msg)
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .unwrap_or_else(|e| fail(e.to_string())),
        Err(e) => fail(e.to_string()),
    }
}

/// The running app's address, starting `spaces serve` if nothing answers.
async fn ensure_app() -> Option<String> {
    if let Some(p) = crate::running_port().await {
        return Some(format!("http://127.0.0.1:{p}"));
    }
    let exe = std::env::current_exe().ok()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_0008); // no window, detached
    }
    cmd.spawn().ok()?;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Some(p) = crate::running_port().await {
            return Some(format!("http://127.0.0.1:{p}"));
        }
    }
    None
}
