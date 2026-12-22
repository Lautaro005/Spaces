# Security Policy

Spaces runs code that an AI wrote on your computer, runs a local HTTP server and an MCP server, and installs and updates
itself, so security reports are taken seriously and handled privately.

## Supported versions

| Version | Supported |
|---|---|
| Latest release (`0.1.x`) | ✅ |
| Older | ❌ — please update first (`spaces update`) |

## Reporting a vulnerability

**Do not open a public issue, discussion or pull request for security problems.**

Report privately through GitHub: the repository's **Security** tab →
[**Report a vulnerability**](https://github.com/Lautaro005/Spaces/security/advisories/new).

Please include the version (`spaces --version`), your operating system, how you installed Spaces, steps to reproduce
and the impact you expect. Remove tokens and personal data from logs.

- Acknowledgement within **7 days**, an initial assessment within **14 days**
- A fix or mitigation plan for confirmed issues, coordinated with you before disclosure (90 days by default)
- Credit in the advisory and release notes, if you want it

## Security model

- **Every space is isolated.** It runs in a sandbox that can write only inside its own folder and can't read the rest
  of your home folder: `sandbox-exec` on macOS, `bubblewrap` on Linux (its own network namespace, only system folders
  read-only, a clean environment), an AppContainer on Windows (access only to its folder and the runtimes), or Docker
  (no capabilities, `no-new-privileges`, memory/CPU/process limits, port published only on `127.0.0.1`). Spaces' own
  data (`~/.spaces`: approvals, tokens, logs) is outside every sandbox.
- **No internet unless you allow it.** Without the permission a space reaches only itself and Spaces' models API.
  Installing dependencies (`uv sync`, `npm install --ignore-scripts`) may download; a custom setup command needs the
  permission. Docker spaces have a network in 0.1.0 because the port has to be published.
- **Permissions are yours.** What a `space.json` asks for counts only after you approve it in the app. An AI over MCP
  can only request internet, Docker or deleting a space; the app shows the request and you answer it.
- **No keys in a space.** Spaces get models through a local OpenAI-compatible API on its own port (`47992`), separate
  from the admin API, with a token per space and only the models their `space.json` lists. `*` means local models
  only; Claude Code, Codex, Gemini and OpenCue have to be named one by one.
- **Loopback only.** The server binds to `127.0.0.1` (port 47990). It rejects requests whose `Host` is not
  `127.0.0.1`/`localhost` on that port (DNS rebinding) and every change needs the `X-Spaces: 1` header, which a web
  page can't send cross-origin without a preflight the server never approves. The UI has a strict CSP and can only be
  framed by pages on this computer.
- **Paths stay inside the space.** Absolute paths, `..`, symbolic links out and Spaces' managed folders are refused;
  files are limited to 20 MB and a space to 200 MB through the API.
- **Access by URL** is off by default, uses a long random token in the URL (regenerating it cuts the old one), is
  read-only by default and never writes the token to logs.
- **Supply chain.** Actions are pinned by SHA, Dependabot opens update PRs, CI runs spaces in the real macOS and Linux sandboxes and checks
  that they can't read outside their folder, and runs `cargo audit`, `npm audit` and
  gitleaks, and the installers refuse a download that doesn't match the release's `SHA256SUMS.txt`.

## Known limits

- The macOS sandbox lets a space write in the system's per-user temporary folder (`/private/var/folders`), see the names
  (not the contents) of what is directly in your home folder, and check that the folders on the way to its own files and
  to Python, uv and Node exist (since 0.1.2: without it Python and Node can't start).
- The Windows AppContainer backend is new: CI checks file isolation, but it has had little real-world use. If it
  doesn't work on your machine, choose Docker in Settings.
- The macOS app is not notarized; the install script clears the quarantine flag.
