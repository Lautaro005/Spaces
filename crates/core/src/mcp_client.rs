//! A minimal MCP client over stdio (JSON-RPC, one message per line): starts a server, initializes
//! it, calls one tool and closes it. Used for OpenCue's `send_to_agent`.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::util;

pub async fn call(
    program: &str,
    args: &[String],
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value> {
    let exe = util::which(program).ok_or_else(|| anyhow!("{program} no está instalado"))?;
    let mut child = util::tokio_command(exe)
        .args(args)
        .current_dir(util::user_home())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("sin stdin"))?;
    let mut lines =
        BufReader::new(child.stdout.take().ok_or_else(|| anyhow!("sin stdout"))?).lines();
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "spaces", "version": crate::VERSION}}})
    .to_string()
        + "\n";
    stdin.write_all(init.as_bytes()).await?;
    tokio::time::timeout(Duration::from_secs(30), wait_for(&mut lines, 1))
        .await
        .map_err(|_| anyhow!("{program} no respondió"))??;
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string() + "\n";
    stdin.write_all(note.as_bytes()).await?;
    let req = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}).to_string() + "\n";
    stdin.write_all(req.as_bytes()).await?;
    let r = tokio::time::timeout(timeout, wait_for(&mut lines, 2))
        .await
        .map_err(|_| anyhow!("{program} tardó demasiado"))??;
    let _ = child.kill().await;
    Ok(r)
}

async fn wait_for<R: tokio::io::AsyncBufRead + Unpin>(
    lines: &mut tokio::io::Lines<R>,
    id: i64,
) -> Result<Value> {
    while let Some(l) = lines.next_line().await? {
        let Ok(v) = serde_json::from_str::<Value>(&l) else {
            continue;
        };
        if v["id"].as_i64() == Some(id) {
            if let Some(e) = v.get("error") {
                bail!("{}", e["message"].as_str().unwrap_or("error"));
            }
            return Ok(v["result"].clone());
        }
    }
    bail!("el servidor MCP se cerró")
}
