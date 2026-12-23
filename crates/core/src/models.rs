//! The models Spaces can use — the same ones as AI WorkStudio's chat, with the same ids:
//! `claude:<model>` (Claude Code), `codex:<model>` (Codex), `gemini:<model>` (Gemini CLI),
//! `ollama:<model>`, `llamacpp:<model>` and `opencue:<agent>`.
//!
//! When WorkStudio is installed its choices count here too: the models hidden in Settings →
//! Models (`chat_hidden_models`) are left out and the ones added by id (`chat_custom_models`)
//! are added. Without WorkStudio, Spaces finds the same providers on its own.
//!
//! Ollama and llama.cpp speak the OpenAI format already: requests go through as they are (also
//! streaming). The CLIs run with the user's own login, without tools, in an empty folder, and
//! their answer comes back in the OpenAI format.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use axum::body::Body;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

use crate::settings::Settings;
use crate::util;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub group: String,
    /// Runs on this computer (Ollama, llama.cpp).
    pub local: bool,
}

const CLAUDE_MODELS: &[(&str, &str)] = &[
    ("sonnet", "Sonnet · latest"),
    ("opus", "Opus · latest"),
    ("haiku", "Haiku · latest"),
];

const CODEX_MODELS: &[(&str, &str)] = &[("", "Codex · default")];

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(3))
        .build()
        .unwrap_or_default()
}

fn quick() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(1500))
        .build()
        .unwrap_or_default()
}

/// Where WorkStudio keeps its settings.
pub(crate) fn workstudio_settings() -> PathBuf {
    std::env::var("WORKSTUDIO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| util::user_home().join(".workstudio"))
        .join("settings.json")
}

/// WorkStudio's settings (`~/.workstudio/settings.json`), if it is installed.
pub fn workstudio() -> Value {
    std::fs::read_to_string(workstudio_settings())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn ollama_base(s: &Settings) -> String {
    if !s.ollama_url.is_empty() {
        return s.ollama_url.clone();
    }
    std::env::var("OLLAMA_HOST")
        .ok()
        .map(|h| {
            if h.starts_with("http") {
                h
            } else {
                format!("http://{h}")
            }
        })
        .filter(|u| util::is_loopback_url(u))
        .unwrap_or_else(|| "http://127.0.0.1:11434".into())
        .trim_end_matches('/')
        .to_string()
}

/// llama.cpp: Spaces' own setting, then WorkStudio's, then the WorkStudio app (:9931) and
/// llama-server (:8080).
async fn llamacpp_base(s: &Settings, ws: &Value) -> Option<String> {
    let mut cands: Vec<String> = vec![];
    if !s.llamacpp_url.is_empty() {
        cands.push(s.llamacpp_url.clone());
    }
    if let Some(u) = ws.get("llamacpp_url").and_then(|v| v.as_str()) {
        let u = u.trim().trim_end_matches('/');
        if !u.is_empty() && util::is_loopback_url(u) {
            cands.push(u.to_string());
        }
    }
    cands.push("http://127.0.0.1:9931".into());
    cands.push("http://127.0.0.1:8080".into());
    for c in cands {
        let c = c.trim_end_matches('/').trim_end_matches("/v1").to_string();
        if let Ok(r) = quick().get(format!("{c}/health")).send().await {
            if r.status().is_success() || r.status().as_u16() == 503 {
                return Some(c);
            }
        }
    }
    None
}

fn llamacpp_key(ws: &Value) -> Option<String> {
    ws.get("llamacpp_api_key")
        .and_then(|v| v.as_str())
        .filter(|k| !k.is_empty())
        .map(|k| k.to_string())
}

async fn ollama_models(s: &Settings) -> Vec<Model> {
    let Ok(r) = quick()
        .get(format!("{}/api/tags", ollama_base(s)))
        .send()
        .await
    else {
        return vec![];
    };
    let v: Value = r.json().await.unwrap_or(Value::Null);
    v["models"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["name"].as_str())
                .filter(|n| !n.contains("embed"))
                .map(|n| Model {
                    id: format!("ollama:{n}"),
                    name: n.to_string(),
                    group: "Ollama".into(),
                    local: true,
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn llamacpp_models(s: &Settings, ws: &Value) -> Vec<Model> {
    let Some(base) = llamacpp_base(s, ws).await else {
        return vec![];
    };
    let mut rq = quick().get(format!("{base}/v1/models"));
    if let Some(k) = llamacpp_key(ws) {
        rq = rq.bearer_auth(k);
    }
    let Ok(r) = rq.send().await else {
        return vec![];
    };
    let v: Value = r.json().await.unwrap_or(Value::Null);
    v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str())
                .map(|n| Model {
                    id: format!("llamacpp:{n}"),
                    name: n.to_string(),
                    group: "llama.cpp".into(),
                    local: true,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// OpenCue's database, read-only (the agents list).
pub(crate) fn opencue_db() -> PathBuf {
    if let Ok(h) = std::env::var("OPENCUE_HOME") {
        return PathBuf::from(h).join("opencue.db");
    }
    if cfg!(target_os = "macos") {
        util::user_home().join("Library/Application Support/opencue/opencue.db")
    } else if cfg!(windows) {
        dirs::config_dir()
            .unwrap_or_default()
            .join("opencue")
            .join("data")
            .join("opencue.db")
    } else {
        dirs::data_dir()
            .unwrap_or_default()
            .join("opencue")
            .join("opencue.db")
    }
}

fn opencue_agents() -> Vec<(String, String)> {
    let db = opencue_db();
    let Some(sqlite) = util::which("sqlite3") else {
        return vec![];
    };
    if !db.is_file() {
        return vec![];
    }
    let out = util::command(sqlite)
        .args([
            "-readonly",
            "-json",
            &db.to_string_lossy(),
            "SELECT id, name FROM agents ORDER BY name",
        ])
        .output();
    let Ok(o) = out else { return vec![] };
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some((
                        x["id"].as_str()?.to_string(),
                        x["name"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cache() -> &'static Mutex<Option<(Instant, Vec<Model>)>> {
    static C: Mutex<Option<(Instant, Vec<Model>)>> = Mutex::new(None);
    &C
}

/// Every model available now (cached for 10 s).
pub async fn list(s: &Settings) -> Vec<Model> {
    if let Some((t, v)) = cache().lock().unwrap().as_ref() {
        if t.elapsed() < Duration::from_secs(10) {
            return v.clone();
        }
    }
    let ws = workstudio();
    let mut out: Vec<Model> = vec![];
    if util::which("claude").is_some() {
        for (id, name) in CLAUDE_MODELS {
            out.push(Model {
                id: format!("claude:{id}"),
                name: name.to_string(),
                group: "Claude Code".into(),
                local: false,
            });
        }
    }
    if util::which("codex").is_some() {
        for (id, name) in CODEX_MODELS {
            out.push(Model {
                id: format!("codex:{id}"),
                name: name.to_string(),
                group: "Codex".into(),
                local: false,
            });
        }
    }
    if util::which("gemini").is_some() {
        out.push(Model {
            id: "gemini:".into(),
            name: "Gemini".into(),
            group: "Gemini".into(),
            local: false,
        });
    }
    let (o, l) = tokio::join!(ollama_models(s), llamacpp_models(s, &ws));
    out.extend(o);
    out.extend(l);
    for (_, name) in tokio::task::spawn_blocking(opencue_agents)
        .await
        .unwrap_or_default()
    {
        out.push(Model {
            id: format!("opencue:{name}"),
            name,
            group: "OpenCue".into(),
            local: false,
        });
    }
    // WorkStudio's choices.
    if let Some(custom) = ws.get("chat_custom_models").and_then(|v| v.as_array()) {
        for c in custom {
            let Some(id) = c["id"].as_str() else { continue };
            if out.iter().any(|m| m.id == id) || !id.contains(':') {
                continue;
            }
            let (prov, rest) = id.split_once(':').unwrap_or(("", id));
            out.push(Model {
                id: id.to_string(),
                name: c["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(rest)
                    .to_string(),
                group: group_of(prov).into(),
                local: matches!(prov, "ollama" | "llamacpp"),
            });
        }
    }
    if let Some(hidden) = ws.get("chat_hidden_models").and_then(|v| v.as_array()) {
        let hidden: Vec<&str> = hidden.iter().filter_map(|h| h.as_str()).collect();
        out.retain(|m| !hidden.contains(&m.id.as_str()));
    }
    *cache().lock().unwrap() = Some((Instant::now(), out.clone()));
    out
}

fn group_of(prov: &str) -> &'static str {
    match prov {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "ollama" => "Ollama",
        "llamacpp" => "llama.cpp",
        "opencue" => "OpenCue",
        _ => "Other",
    }
}

/// The conversation as text, for the CLIs (system prompt apart).
fn transcript(req: &Value) -> (String, String) {
    let mut system = String::new();
    let mut parts: Vec<String> = vec![];
    for m in req["messages"].as_array().cloned().unwrap_or_default() {
        let role = m["role"].as_str().unwrap_or("user");
        let content = match &m["content"] {
            Value::String(s) => s.clone(),
            Value::Array(a) => a
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if role == "system" {
            system.push_str(&content);
            system.push('\n');
        } else {
            parts.push(format!(
                "{}: {content}",
                if role == "assistant" {
                    "Assistant"
                } else {
                    "User"
                }
            ));
        }
    }
    let prompt = if parts.len() == 1 {
        parts[0]
            .split_once(": ")
            .map(|(_, c)| c.to_string())
            .unwrap_or_default()
    } else {
        parts.join("\n\n")
    };
    (system.trim().to_string(), prompt)
}

/// An OpenAI-format answer (or a one-chunk stream) from plain text.
fn openai_answer(model: &str, text: &str, stream: bool) -> Response {
    let id = format!("chatcmpl-{}", util::new_id());
    let created = util::now();
    if stream {
        let chunk = json!({"id": id, "object": "chat.completion.chunk", "created": created, "model": model,
            "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": null}]});
        let end = json!({"id": id, "object": "chat.completion.chunk", "created": created, "model": model,
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
        let body = format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n");
        return (
            [
                ("content-type", "text/event-stream"),
                ("cache-control", "no-cache"),
            ],
            body,
        )
            .into_response();
    }
    Json(json!({
        "id": id, "object": "chat.completion", "created": created, "model": model,
        "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
    }))
    .into_response()
}

/// Passes a request on to an OpenAI-compatible server and streams the answer back as is.
async fn passthrough(
    url: String,
    key: Option<String>,
    mut req: Value,
    name: &str,
) -> Result<Response> {
    req["model"] = json!(name);
    let mut rq = http().post(url).json(&req);
    if let Some(k) = key {
        rq = rq.bearer_auth(k);
    }
    let r = rq
        .send()
        .await
        .map_err(|e| anyhow!("el servidor del modelo no respondió: {e}"))?;
    let status = r.status();
    let ct = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let body = Body::from_stream(r.bytes_stream());
    let mut resp = Response::new(body);
    *resp.status_mut() = axum::http::StatusCode::from_u16(status.as_u16())
        .unwrap_or(axum::http::StatusCode::BAD_GATEWAY);
    resp.headers_mut().insert(
        "content-type",
        ct.parse().unwrap_or("application/json".parse().unwrap()),
    );
    Ok(resp)
}

fn work_dir() -> PathBuf {
    let d = util::home_dir().join("cli-work");
    let _ = std::fs::create_dir_all(&d);
    d
}

async fn run_cli(program: &str, args: Vec<String>, stdin: Option<String>) -> Result<String> {
    let exe = util::which(program).ok_or_else(|| anyhow!("{program} no está instalado"))?;
    let mut cmd = util::tokio_command(exe);
    cmd.args(&args)
        .current_dir(work_dir())
        .stdin(if stdin.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    if let (Some(text), Some(mut w)) = (stdin, child.stdin.take()) {
        use tokio::io::AsyncWriteExt;
        let _ = w.write_all(text.as_bytes()).await;
    }
    let out = tokio::time::timeout(Duration::from_secs(900), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("{program} tardó demasiado"))??;
    if !out.status.success() {
        bail!(
            "{program} terminó con error: {}",
            util::clip(String::from_utf8_lossy(&out.stderr).trim(), 400)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Answers a chat request with the given model.
pub async fn complete(s: &Settings, model: &str, req: Value) -> Result<Response> {
    let (prov, name) = model
        .split_once(':')
        .ok_or_else(|| anyhow!("id de modelo inválido"))?;
    let stream = req["stream"].as_bool().unwrap_or(false);
    match prov {
        "ollama" => {
            passthrough(
                format!("{}/v1/chat/completions", ollama_base(s)),
                None,
                req,
                name,
            )
            .await
        }
        "llamacpp" => {
            let ws = workstudio();
            let base = llamacpp_base(s, &ws)
                .await
                .ok_or_else(|| anyhow!("llama.cpp no está corriendo (ni en :9931 ni en :8080)"))?;
            passthrough(
                format!("{base}/v1/chat/completions"),
                llamacpp_key(&ws),
                req,
                name,
            )
            .await
        }
        "claude" => {
            let (system, prompt) = transcript(&req);
            let mut a = vec![
                "-p".to_string(),
                "--output-format".into(),
                "json".into(),
                "--tools".into(),
                "".into(),
                "--strict-mcp-config".into(),
                "--disable-slash-commands".into(),
            ];
            if !name.is_empty() {
                a.extend(["--model".into(), name.into()]);
            }
            if !system.is_empty() {
                a.extend(["--append-system-prompt".into(), system]);
            }
            let out = run_cli("claude", a, Some(prompt)).await?;
            let v: Value = serde_json::from_str(out.trim()).unwrap_or(Value::Null);
            let text = v["result"].as_str().map(|s| s.to_string()).unwrap_or(out);
            Ok(openai_answer(model, &text, stream))
        }
        "codex" => {
            let (system, prompt) = transcript(&req);
            let full = if system.is_empty() {
                prompt
            } else {
                format!("{system}\n\n{prompt}")
            };
            let mut a = vec![
                "exec".to_string(),
                "--json".into(),
                "--skip-git-repo-check".into(),
                "-s".into(),
                "read-only".into(),
                "-c".into(),
                "approval_policy=\"never\"".into(),
            ];
            if !name.is_empty() {
                a.extend(["-m".into(), name.trim_start_matches("latest:").into()]);
            }
            a.push("-".into());
            let out = run_cli("codex", a, Some(full)).await?;
            let mut text = String::new();
            for line in out.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let item = &v["item"];
                if v["type"] == "item.completed"
                    && (item["type"] == "agent_message" || item["item_type"] == "agent_message")
                {
                    if let Some(t) = item["text"].as_str() {
                        text = t.to_string();
                    }
                }
            }
            Ok(openai_answer(model, &text, stream))
        }
        "gemini" => {
            let (system, prompt) = transcript(&req);
            let full = if system.is_empty() {
                prompt
            } else {
                format!("{system}\n\n{prompt}")
            };
            let mut a = vec!["-p".to_string(), full];
            if !name.is_empty() {
                a.extend(["-m".into(), name.into()]);
            }
            let out = run_cli("gemini", a, None).await?;
            Ok(openai_answer(model, out.trim(), stream))
        }
        "opencue" => {
            let (system, prompt) = transcript(&req);
            let full = if system.is_empty() {
                prompt
            } else {
                format!("{system}\n\n{prompt}")
            };
            let text = opencue(name, &full).await?;
            Ok(openai_answer(model, &text, stream))
        }
        _ => bail!("proveedor desconocido «{prov}»"),
    }
}

/// Sends a message to an OpenCue agent through `opencue mcp-serve` (as another agent: OpenCue
/// doesn't let an agent write to itself).
async fn opencue(agent: &str, message: &str) -> Result<String> {
    let agents = tokio::task::spawn_blocking(opencue_agents)
        .await
        .unwrap_or_default();
    let target = agents
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(agent))
        .ok_or_else(|| anyhow!("no encontré el agente «{agent}» en OpenCue"))?;
    let from = agents
        .iter()
        .find(|(id, _)| id != &target.0)
        .unwrap_or(target)
        .0
        .clone();
    let r = crate::mcp_client::call(
        "opencue",
        &["mcp-serve".into(), "--agent".into(), from],
        "send_to_agent",
        json!({"agent": target.1, "message": message}),
        Duration::from_secs(960),
    )
    .await?;
    let text: String = r["content"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    if r["isError"].as_bool().unwrap_or(false) {
        bail!("{text}");
    }
    let prefix = format!("[{}]:", target.1);
    Ok(text
        .trim()
        .strip_prefix(&prefix)
        .unwrap_or(text.trim())
        .trim()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcripts() {
        let (s, p) = transcript(&json!({"messages": [
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "Hola"}
        ]}));
        assert_eq!(s, "Be brief.");
        assert_eq!(p, "Hola");
        let (_, p) = transcript(&json!({"messages": [
            {"role": "user", "content": "a"},
            {"role": "assistant", "content": [{"type": "text", "text": "b"}]},
            {"role": "user", "content": "c"}
        ]}));
        assert_eq!(p, "User: a\n\nAssistant: b\n\nUser: c");
    }
}
