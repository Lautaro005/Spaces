# Spaces — guía para agentes

Contexto técnico para cualquier agente que trabaje en este repo. La documentación para usuarios está en
[`README.md`](README.md) (en inglés, es la cara del repo) y la política de seguridad en [`SECURITY.md`](SECURITY.md).

> **Después de cualquier cambio visible:** agregá la entrada en `CHANGELOG.md` (en inglés, `## [X.Y.Z] — fecha`).

Spaces es la app de mini apps locales de la familia AI WorkStudio (brain, OpenBlocks, Lumina, OpenCue, WorkStudio):
crea, guarda y corre apps chicas hechas con IA, cada una aislada en su carpeta, y las expone por MCP.

## Estructura

```
crates/core/            spaces-core: todo lo que no es ventana
  src/http.rs           servidor axum (UI embebida + /api), guard (Host + X-Spaces: 1), bind/serve
  src/store.rs          la carpeta de spaces: crear, listar, leer/escribir con rutas validadas, límites
  src/manifest.rs       space.json (validación, slug, allows_model)
  src/runners.rs        un runner por tipo (static, gradio, streamlit, node, docker, tool): comando y setup
  src/templates.rs      plantillas de crates/core/templates/<tipo>/ (rust-embed, {{name}} escapado por extensión)
  src/sandbox.rs        cómo se lanza cada space: sandbox-exec (macOS), bwrap (Linux), AppContainer, Docker
  src/winsandbox.rs     AppContainer de Windows (solo cfg(windows))
  src/bridge.rs         `spaces __bridge` / bin spaces-bridge: corre adentro del sandbox y multiplexa stdout,
                        stderr, stdin y conexiones TCP por stdio (frames kind|id|len)
  src/supervisor.rs     arranca/para spaces, setup (solo si cambia la clave de setup), logs, call_tool
  src/modelapi.rs       API de modelos para los spaces en 47992 (token por space, OpenAI-compatible)
  src/models.rs         modelos: Claude Code, Codex, Gemini, Ollama, llama.cpp, OpenCue; lee ~/.workstudio
  src/statics.rs        servidor de los spaces estáticos (CSP, sin red salvo permiso, /_spaces → API de modelos)
  src/mcp.rs            herramientas MCP + `spaces mcp` (stdio que reenvía a POST /api/mcp, arranca `spaces serve`)
  src/checker.rs        check_space: ventana oculta con script que escribe el informe en el título; o chequeo HTTP
  src/remote.rs         MCP por URL (47991) con túnel: Tailscale Funnel (puerto 443, sin puerto en la URL), ngrok, Cloudflare
  src/approvals.rs      permisos aprobados y pedidos pendientes (~/.spaces/approvals.json)
  src/settings.rs       ~/.spaces/settings.json
  src/access.rs         acceso a la carpeta de spaces (macOS/TCC): un solo intento a la vez, estado y lugares que usa la app
  examples/preview/     app + landing en el navegador sin Tauri (`./preview.sh`: 47995 y 47996, datos en ~/.spaces-redesign)
apps/desktop/           la app: React + Vite (src/) y Tauri 2 (src-tauri/, binario `spaces`)
.github/                ci.yml, release.yml (tag automático), pages.yml, scripts/ (check_version, check_i18n, smoke.sh)
site/                   landing (GitHub Pages)
install.sh, install.ps1 instaladores de una línea
```

## Contratos que otras apps usan (no romper)

- Servidor en `127.0.0.1:47990`; si está ocupado, el puerto real va a `~/.spaces/port`. Health: `GET /api/status`
  con `"app": "spaces"` y `version`. Cerrar: `POST /api/quit` con `X-Spaces: 1`.
- `spaces serve` (solo servidor, lo usa WorkStudio), `spaces start` (la app), `spaces mcp`, `spaces update`,
  `spaces uninstall`, `spaces --version` → `spaces X.Y.Z`. Datos en `~/.spaces` (`SPACES_HOME` en tests).
- WorkStudio tiene a Spaces en su catálogo y en su MCP conjunto como `spaces__<tool>`.
- MCP por URL: puerto 47991; Funnel en el 443 (la URL sin puerto: con 8443/10000 las IAs de la nube daban «not found»).
  Hay una sola URL así por compu: brain, OpenBlocks, Lumina, Spaces y WorkStudio se la turnan con `~/.workstudio-family/funnel.json`
  (`{"owner", "at"}`): la app que la toma escribe la marca y las otras, al verla más nueva que la suya, apagan su acceso
  por URL (`displaced_by`). Sin `takeover` nunca se toma la de otra app (`fatal` = `funnel_taken:<app>`). Mismo
  código en brain (`remote.py`) y WorkStudio (`remote.rs`): mantener los nombres, el archivo y los puertos iguales.

## Gotchas

- **Los permisos del manifiesto no valen solos:** `permissions.network` en space.json es un pedido; lo que vale es
  `approvals.json`. Ninguna herramienta MCP puede aprobar: solo pide (`request_permission`). No agregar un camino así.
- **Carpeta protegida en macOS** (`access.rs`): leer Escritorio/Documentos/Descargas bloquea hasta que el usuario contesta, y
  cada lectura nueva es otro aviso. Todo acceso a la carpeta pasa por `http::store()` / `mcp::store()`, que usan
  `access::gate`; mientras espera responden 409 `folder_waiting` (o `folder_denied`) sin tocar el disco. No llamar a
  `Store::open` por afuera. Con firma ad hoc el permiso se pierde en cada versión (el `cdhash` cambia): se arregla con
  los secrets `MACOS_CERTIFICATE` y `MACOS_CERTIFICATE_PASSWORD`, que `release.yml` ya acepta.
- **Borrar un space** desde MCP es un pedido que el usuario aprueba en la app; desde la UI es directo (confirmó ahí).
- **API de modelos separada** del admin (47992 vs 47990): un space nunca tiene que poder llegar a la API de admin.
  `*` en `models` = solo locales (ollama, llamacpp); las CLIs se nombran explícitas.
- **El bridge** es lo único que corre adentro del sandbox además del comando del space. En Linux el AppImage trae sus
  librerías y adentro de bwrap no se ven: por eso existe el binario chico `spaces-bridge` (release:
  `spaces-bridge-linux-x86_64`, install.sh lo pone al lado del AppImage y exporta `SPACES_BRIDGE`). `sandbox::spaces_exe`
  lo busca (env, al lado del ejecutable, al lado de `$APPIMAGE`) y si no, usa el propio `spaces`.
- **Perfil de macOS:** uv y Node resuelven sus rutas con `realpath`, que hace `lstat` de cada carpeta del camino. Todo lo
  que se permita leer en `mac_profile` necesita además `file-read-metadata` (literal, nunca `subpath`) de sus carpetas
  padre; sin eso, «Operation not permitted» / `EPERM lstat`. Lo arma `parents()`. Las rutas del perfil van canonicalizadas.
- **Proxy y certificados:** durante el setup (o con permiso de internet) el space recibe las variables de proxy y CA
  del usuario (`sandbox::NET_VARS`) y los archivos de CA se montan de solo lectura. Sin red, no.
- **Python:** Spaces instala Python 3.12 con uv una vez en `~/.spaces/python` (fuera del sandbox, `--no-bin`) y los
  spaces corren con `UV_PYTHON_DOWNLOADS=never`. Gradio 6 no acepta `show_api` en `launch()`.
- **UI:** el texto en español es la clave; cada `t("…")` necesita su inglés en `apps/desktop/src/lib/en.ts`
  (`node .github/scripts/check_i18n.mjs` lo verifica en CI). Diseño en `DESIGN.md` (cartuchos en un estante, variables de
  `styles.css`, base común con WorkStudio), íconos Phosphor, sin `confirm()`/`alert()` (usar `ask()` y `toast()`).
- **CSP de la UI** (`http::UI_CSP`): los spaces se muestran en iframes de su propio puerto (`frame-src 127.0.0.1:*`).
- **Probar en Linux:** `cargo build -p spaces` y `.github/scripts/smoke.sh target/debug/spaces` (servidor, MCP,
  space estático, tool aislado y spaces Gradio, Streamlit y Node de punta a punta; corre también en macOS con
  sandbox-exec, y necesita `uv` y `node`). Para la UI: `HOME=/tmp/x target/debug/spaces serve` y Playwright.
  Windows: `cargo check -p spaces-core --target x86_64-pc-windows-gnu` (con mingw) y el test ignorado
  `appcontainer_sees_only_its_folder` que corre el CI en Windows.

## Release

Subir la versión en `Cargo.toml` (workspace), `apps/desktop/src-tauri/tauri.conf.json`, `apps/desktop/package.json`
(+ `package-lock.json`) y agregar `## [X.Y.Z]` en `CHANGELOG.md`. Al mergear a `main`, `release.yml` crea el tag
`vX.Y.Z` solo, arma los instaladores de los tres sistemas, sube `spaces-bridge-linux-x86_64` y `SHA256SUMS.txt`, y
publica. No crear tags a mano. `python3 .github/scripts/check_version.py` verifica que las versiones coincidan.
