// Spaces desktop app and command line.
//
//   spaces              opens the app (or focuses it if it is open); `spaces start` does the same
//   spaces serve        runs only the local server (http://127.0.0.1:47990), for a browser or AI WorkStudio
//   spaces mcp          Spaces as an MCP server over stdio (starts the server if it isn't running)
//   spaces --version
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use spaces_core::{checker, http, DEFAULT_PORT, VERSION};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const HELP: &str = "Spaces — your local AI mini apps

Usage:
  spaces                     open the app (same as `spaces start`)
  spaces serve [--port N] [--open]
                             run only the local server (default port 47990)
  spaces mcp                 Spaces as an MCP server over stdio
  spaces update              install the latest release
  spaces uninstall           remove the app (your spaces stay in their folder)
  spaces --version
";

fn port_arg(args: &[String]) -> u16 {
    args.iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse().ok())
        .or_else(|| {
            std::env::var("SPACES_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
        })
        .unwrap_or(DEFAULT_PORT)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("mcp") => {
            if let Err(e) = spaces_core::mcp::serve_stdio() {
                eprintln!("spaces mcp: {e}");
                std::process::exit(1);
            }
        }
        Some("serve") => serve(&args[1..]),
        // Internal: runs inside a space's sandbox and carries its output and connections.
        Some("__bridge") => std::process::exit(spaces_core::bridge::main(&args[1..])),
        Some("update") => update(false),
        Some("uninstall") => update(true),
        Some("--version") | Some("-V") | Some("version") => println!("spaces {VERSION}"),
        Some("--help") | Some("-h") | Some("help") => print!("{HELP}"),
        Some("start") => desktop(port_arg(&args[1..])),
        _ => desktop(port_arg(&args)),
    }
}

fn serve(args: &[String]) {
    let port = port_arg(args);
    let open = args.iter().any(|a| a == "--open");
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    rt.block_on(async move {
        // Another port asked for explicitly: only that one counts.
        let running = if port == DEFAULT_PORT {
            spaces_core::running_port().await
        } else {
            http::running_on(port).await.then_some(port)
        };
        if let Some(p) = running {
            println!("Spaces is already running at http://127.0.0.1:{p}/");
            return;
        }
        let (listener, real) = match http::bind(port).await {
            Ok(x) => x,
            Err(e) => {
                eprintln!("spaces: {e}");
                std::process::exit(1);
            }
        };
        let url = format!("http://127.0.0.1:{real}/");
        println!("Spaces {VERSION} running at {url}  (Ctrl+C to stop)");
        if open {
            let _ = spaces_core::open_url(&url);
        }
        if let Err(e) = http::serve(listener, real).await {
            eprintln!("spaces: {e}");
        }
    });
}

/// `spaces update` and `spaces uninstall` run the same installer the app came from.
fn update(uninstall: bool) {
    let status = if cfg!(windows) {
        let script = if uninstall {
            "& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.ps1))) -Uninstall"
        } else {
            "irm https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.ps1 | iex"
        };
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .status()
    } else {
        let flag = if uninstall { " -s -- --uninstall" } else { "" };
        std::process::Command::new("sh")
            .args([
                "-c",
                &format!("curl -fsSL https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.sh | sh{flag}"),
            ])
            .status()
    };
    std::process::exit(status.map(|s| s.code().unwrap_or(1)).unwrap_or(1));
}

static CHECKS: AtomicU32 = AtomicU32::new(0);

/// `check_space` with the app open: loads the page in a hidden window with the check script and
/// reads the report from its title.
fn install_checker(handle: tauri::AppHandle) {
    checker::set_checker(Box::new(move |url: String| {
        let handle = handle.clone();
        Box::pin(async move {
            let label = format!("check-{}", CHECKS.fetch_add(1, Ordering::Relaxed));
            let parsed: tauri::Url = url.parse().ok()?;
            let origin = format!("http://127.0.0.1:{}/", parsed.port().unwrap_or(80));
            let w = WebviewWindowBuilder::new(&handle, &label, WebviewUrl::External(parsed))
                .title("Spaces check")
                .visible(false)
                .focused(false)
                .skip_taskbar(true)
                .inner_size(1100.0, 760.0)
                .initialization_script(checker::INIT_SCRIPT)
                // The check window stays on the space's own page.
                .on_navigation(move |u| u.as_str().starts_with(&origin) || u.scheme() == "about")
                .build()
                .ok()?;
            let mut report = None;
            for _ in 0..80 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                if let Ok(t) = w.title() {
                    if let Some(r) = checker::decode_title(&t) {
                        report = Some(r);
                        break;
                    }
                }
            }
            let _ = w.destroy();
            report
        })
    }));
}

fn desktop(port: u16) {
    // The server runs on its own runtime; the window loads it like any page.
    let rt = Arc::new(tokio::runtime::Runtime::new().expect("tokio"));
    let (real, started_here) = rt.block_on(async {
        if let Some(p) = spaces_core::running_port().await {
            // `spaces serve` (or WorkStudio) already runs one: use it.
            return (p, false);
        }
        let (listener, real) = http::bind(port).await.expect("no free port");
        tokio::spawn(async move {
            let _ = http::serve(listener, real).await;
        });
        (real, true)
    });
    let base = format!("http://127.0.0.1:{real}/");
    let platform = if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(windows) {
        "win"
    } else {
        "linux"
    };
    let start = format!("{base}?desktop={platform}");

    let rt_keep = rt.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let _ = &rt_keep;
            let handle = app.handle().clone();
            spaces_core::set_picker(Box::new(move |title| {
                use tauri_plugin_dialog::DialogExt;
                handle
                    .dialog()
                    .file()
                    .set_title(title)
                    .blocking_pick_folder()
                    .and_then(|p| p.into_path().ok())
            }));
            let qh = app.handle().clone();
            spaces_core::set_quitter(Box::new(move || qh.exit(0)));
            if started_here {
                // Only the process that runs the server can drive the check windows.
                install_checker(app.handle().clone());
            }
            let url: tauri::Url = start.parse().expect("url");
            let base_c = base.clone();
            // Only macOS changes the builder below.
            #[allow(unused_mut)]
            let mut b = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Spaces")
                .inner_size(1320.0, 860.0)
                .min_inner_size(820.0, 560.0)
                .disable_drag_drop_handler()
                .on_navigation(move |u| {
                    let s = u.as_str();
                    if s.starts_with(&base_c) || s.starts_with("about:") {
                        return true;
                    }
                    // Links to the web (and a space opened "in the browser") go to the browser.
                    if s.starts_with("http://")
                        || s.starts_with("https://")
                        || s.starts_with("mailto:")
                    {
                        let _ = spaces_core::open_url(s);
                    }
                    false
                });
            #[cfg(target_os = "macos")]
            {
                b = b
                    .title_bar_style(tauri::TitleBarStyle::Overlay)
                    .hidden_title(true);
            }
            b.build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while running Spaces")
        .run(move |_, e| {
            // Stop the spaces and the tunnel this process started.
            if let tauri::RunEvent::Exit = e {
                if started_here {
                    rt.block_on(async {
                        spaces_core::supervisor::stop_all().await;
                        spaces_core::remote::stop().await;
                    });
                }
            }
        });
}
