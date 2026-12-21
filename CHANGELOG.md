# Changelog

All notable changes to Spaces. Dates are YYYY-MM-DD.

## [0.1.0] — 2026-12-21

First version.

### New
- **Spaces: your local AI mini apps.** Create, keep and run small apps made with AI on your own computer, in a folder
  you choose (each space is a subfolder with its code, a README and a `space.json`).
- **Six kinds of space:** static pages (served by Spaces, nothing to install), Gradio, Streamlit, Node, Docker and
  tools (functions without an interface that an AI calls over MCP). Each starts from a template that works.
- **Isolated by default.** A space only sees its own folder and has no internet: sandbox-exec on macOS, bubblewrap on
  Linux, an AppContainer on Windows, or Docker for every space if you choose it in Settings. Internet access, Docker and
  deleting a space need your OK in the app; an AI can only ask.
- **Models without keys in the space.** Spaces offers the same models as AI WorkStudio (Claude Code, Codex, Gemini CLI,
  Ollama, llama.cpp and OpenCue agents) through a local OpenAI-compatible API with a token per space, and only the ones
  the space's `space.json` lists.
- **MCP for your AI:** `spaces mcp` (stdio) or by URL through Tailscale Funnel, ngrok or Cloudflare with a secret token.
  It can list, create, read, edit and delete spaces, run and stop them, read logs, test them (open the page like a user
  and report errors, or call it with inputs), list and use models, and call each tool space as `<space>__<tool>`.
- **The app:** a gallery with each space's type and status, a page per space with the live app, its log, files,
  `space.json`, tools and permissions, and Settings (folder, language, theme, isolation, models and "Use with another
  AI"). Spanish and English, light and dark, in the "Tierra + tinta" palette of the AI WorkStudio family.
- **The `spaces` command:** `spaces` / `spaces start` (the app), `spaces serve` (only the server, for AI WorkStudio),
  `spaces mcp`, `spaces update`, `spaces uninstall`, `spaces --version`.
- **One-line install** for macOS, Linux and Windows; every download is checked against the release's
  `SHA256SUMS.txt`. Releases are tagged and published automatically when the version changes on `main`.
