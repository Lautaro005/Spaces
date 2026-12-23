<p align="center"><img src="assets/logo.svg" width="88" alt=""></p>

<h1 align="center">Spaces</h1>

<p align="center"><b>Your local AI mini apps.</b><br>
Create, keep and run small apps made with AI on your own computer, each one isolated in its own folder,<br>
and let your agents build, test and use them over MCP. macOS, Windows and Linux.</p>

<p align="center">
<a href="https://lautaro005.github.io/Spaces/">Website</a> ·
<a href="https://lautaro005.github.io/Spaces/docs.html">Docs</a> ·
<a href="https://github.com/Lautaro005/Spaces/releases">Releases</a> ·
<a href="CHANGELOG.md">Changelog</a> ·
<a href="SECURITY.md">Security</a>
</p>

<p align="center">
<a href="https://github.com/Lautaro005/Spaces/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/Lautaro005/Spaces?color=111111&label=release"></a>
<a href="https://github.com/Lautaro005/Spaces/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Lautaro005/Spaces/actions/workflows/ci.yml/badge.svg"></a>
<img alt="Platforms" src="https://img.shields.io/badge/macOS%20·%20Windows%20·%20Linux-111111">
<a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache--2.0%20%2B%20Commons%20Clause-f2549f"></a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/space-dark.png">
  <img alt="Spaces: a Pomodoro space running inside the app, without internet" src="assets/space-light.png">
</picture>

## Install

macOS / Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.ps1 | iex
```

The app goes to `/Applications/Spaces.app` on macOS (or `~/Applications` with `--user`), to `~/.local/opt/spaces` with
a menu entry on Linux, and to your user's programs on Windows. You also get the `spaces` command. Every download is
checked against the release's `SHA256SUMS.txt` before anything is installed. No build for your platform? Add
`-s -- --build` to compile from source (needs git, Node and Rust).

On Linux, spaces are isolated with **bubblewrap**: `sudo apt install bubblewrap` (or your distribution's package).
Python spaces need [uv](https://docs.astral.sh/uv/), Node spaces need Node.js, Docker spaces need Docker.

## What it does

| | |
|---|---|
| **Your folder** | You choose where spaces live. Each space is a subfolder with its code, a `README.md` and a `space.json` (name, description, type, command, port, models, permissions, version, tools). |
| **Six kinds** | `static` (HTML/CSS/JS served by Spaces), `gradio`, `streamlit`, `node`, `docker` and `tool` (functions an AI calls over MCP). Each starts from a template that works. |
| **Isolated** | A space only sees its own folder and has no internet: sandbox-exec on macOS, bubblewrap on Linux, an AppContainer on Windows, or Docker. Internet, Docker and deleting a space need your OK. |
| **Models, no keys** | The same models as AI WorkStudio (Claude Code, Codex, Gemini CLI, Ollama, llama.cpp, OpenCue agents) through a local OpenAI-compatible API with a token per space, limited to what its `space.json` lists. |
| **MCP** | Your AI can create, edit, run, stop, test (open the page like a user and report errors), read logs, use models and call tool spaces as `<space>__<tool>`. Locally with `spaces mcp`, or by URL through Tailscale Funnel, ngrok or Cloudflare. |
| **The app** | A shelf where a plugged-in cartridge is a space that is running, a page per space with the live app, log, files, `space.json`, tools and permissions, and Settings with every permission in one place. Spanish and English, light and dark. |

## The `spaces` command

```text
spaces                 open the app (same as `spaces start`)
spaces serve           only the local server on http://127.0.0.1:47990 (for a browser or AI WorkStudio)
spaces mcp             Spaces as an MCP server over stdio
spaces update          install the latest release
spaces uninstall       remove the app (your spaces stay)
spaces --version
```

## Use it from your AI

Add Spaces to any MCP client (Claude Desktop, Claude Code, Codex, Cursor…):

```json
{ "mcpServers": { "spaces": { "command": "spaces", "args": ["mcp"] } } }
```

Then ask for something like *"make me a space that turns a recipe into a shopping list, using my local model"*. AI
WorkStudio includes Spaces in its catalog and in its shared MCP. For agents in the cloud, turn on **Settings → Use with
another AI → By URL**.

## A space

```json
{
  "schema": 1,
  "name": "Recipe to list",
  "slug": "recipe-to-list",
  "type": "gradio",
  "version": "0.1.0",
  "run": { "command": [], "setup": [], "port": 48120, "env": {} },
  "models": ["ollama:*", "llamacpp:*"],
  "permissions": { "network": false },
  "tools": []
}
```

An empty `command` uses the type's default (`uv run python app.py` for Gradio, `npm start` for Node…). Inside the space,
`SPACES_API_URL` + `SPACES_TOKEN` (also as `OPENAI_BASE_URL` / `OPENAI_API_KEY`) reach the models, and `PORT` is the
port to listen on.

## Ports

| Port | What |
|---|---|
| 47990 | The app and its API (`GET /api/status` → `"app": "spaces"`). If busy, the real port is written to `~/.spaces/port`. |
| 47991 | MCP by URL (only when access by URL is on) |
| 47992 | Models API for the spaces |
| 48100–48999 | The spaces themselves |

## Develop

```bash
cd apps/desktop && npm ci && npm run build && cd ../..
./preview.sh                         # app and landing in the browser, with sample spaces and its own data
cargo run -p spaces -- serve        # the server with the built UI
cd apps/desktop && npm run dev       # the UI with hot reload on :1450 (proxies /api to :47990)
cargo test --workspace
```

Linux needs `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev` to build the app. See
[CLAUDE.md](CLAUDE.md) for how the code is organized.

## License

Apache-2.0 with the Commons Clause: you can use, change and share it, not sell it. See [LICENSE](LICENSE).
