# Changelog

All notable changes to Spaces. Dates are YYYY-MM-DD.

## [0.1.3] — 2026-12-23

### Added
- **Settings → Permissions.** Everything Spaces may touch, in one place: your spaces folder and whether the system lets
  the app in, what each space can do (internet, Docker) with its pending requests, the other folders the app reads or
  writes, and URL access.
- On macOS, a spaces folder in Desktop, Documents, Downloads, iCloud Drive or another drive can be moved to `~/Spaces`
  with a click, where macOS doesn't ask.
- URL access knows Lumina, which can now hold the family's Tailscale URL too.
- `./preview.sh` opens the app and the landing in a browser from a checkout, with its own data and ports.

### Changed
- **New look for the app and the website.** Your spaces are cartridges on a shelf: a plugged-in cartridge is a space
  that is running. New type, colours and logo, shared with the rest of the AI WorkStudio family; light and dark.
- Settings is split into tabs, the app works on narrow windows and phones, and dialogs, tabs and switches work with the
  keyboard and screen readers.

### Fixed
- **macOS no longer asks for the same folder several times in a row.** With the spaces folder in a protected place, every
  refresh of the app asked again while the first question was still open. Spaces now asks once and waits; if you say no,
  it says so and offers to open System Settings.

## [0.1.2] — 2026-12-22

### Fixed
- **Python and Node spaces start on macOS.** Gradio, Streamlit, Node and tool spaces failed while installing with
  "Operation not permitted" (`failed to canonicalize path …/.spaces/python/…` or `EPERM … lstat '…/.spaces'`): the
  sandbox didn't let uv and Node look at the folders on the way to their own files. They can now see that those folders
  exist, and nothing else: what is in them and the rest of your home folder stay closed. Static spaces were not affected.
- **Tool spaces run on macOS.** Every call failed with "invalid port in network address": a tool has no port and the
  sandbox profile was made with port 0.

### Security
- On macOS a space can no longer read the other spaces when your spaces folder is outside your home folder (for
  example in `/Users/Shared`). Inside the home folder they were already closed.
- On macOS the sandbox profile is now made with real paths, so it also covers a home folder reached through a link.

### Internal
- CI runs a Gradio, a Streamlit, a Node and a tool space in the real sandbox on macOS too (before, only a tool space on
  Linux), and checks that a space can't list the other spaces.

## [0.1.1] — 2026-12-21

### Fixed
- **The Tailscale URL works from cloud AIs.** Spaces now publishes on Funnel's port 443, so the URL has no port
  (`https://<computer>.<tailnet>.ts.net/<token>/mcp`), like brain's. The URLs with `:10000` or `:8443` failed with
  "not found" in Claude.ai and other cloud agents. The Funnel port setting is gone. URLs pasted with the old `/spaces`
  path still work.

### New
- **One Tailscale URL for the family.** Tailscale gives one such URL per computer, so brain, Spaces and AI WorkStudio
  take turns: if another app has it, Settings says which one and lets you **use it in Spaces** (the other app turns
  its own URL access off by itself and says so) or keep it there. When another app takes it from Spaces, Spaces turns
  its URL access off and tells you who took it. The apps agree through `~/.workstudio-family/funnel.json`.
- **Connect through AI WorkStudio.** When WorkStudio is installed, Settings → Use with another AI recommends its URL,
  which carries Spaces, brain and the rest of the family at once, with a button to open it.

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
