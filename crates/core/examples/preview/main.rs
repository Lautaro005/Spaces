//! The app and the landing in your browser, without the desktop shell and without touching an
//! installed Spaces: its own data folder, its own ports and a shelf with sample spaces.
//!
//!   ./preview.sh        (or: cargo run -p spaces-core --example preview)
//!
//! `SPACES_HOME`, `SPACES_PORT`, `SPACES_API_PORT`, `SPACES_REMOTE_PORT` and `SITE_PORT` change the
//! defaults.
use std::path::{Path, PathBuf};

use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use spaces_core::{bridge, http, settings, store::Store};

const SAMPLES: [(&str, &str, &str); 5] = [
    ("Pomodoro", "static", "Timer de foco con descansos."),
    (
        "Eco de voz",
        "gradio",
        "Repite lo que escribís, para probar un modelo.",
    ),
    ("Gastos del mes", "streamlit", "Tus gastos en un gráfico."),
    ("Recortar PDF", "tool", "Una función que tu IA usa por MCP."),
    ("Tablero", "node", "Un servidor chico con página y API."),
];

fn default_env(key: &str, value: &str) -> String {
    let v = std::env::var(key).unwrap_or_else(|_| value.to_string());
    std::env::set_var(key, &v);
    v
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Spaces run through this same program inside their sandbox, as with the real app.
    if args.first().map(String::as_str) == Some("__bridge") {
        std::process::exit(bridge::main(&args[1..]));
    }
    let home = PathBuf::from(
        std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_default(),
    );
    // The spaces go next to the data folder, never inside it: the app refuses that too.
    let base = home.join(".spaces-redesign").join("data");
    let data = default_env("SPACES_HOME", &base.to_string_lossy());
    let port: u16 = default_env("SPACES_PORT", "47995")
        .parse()
        .expect("SPACES_PORT");
    let site: u16 = default_env("SITE_PORT", "47996")
        .parse()
        .expect("SITE_PORT");
    default_env("SPACES_API_PORT", "47997");
    default_env("SPACES_REMOTE_PORT", "47998");
    // What the app offers under "Use with another AI".
    if args.first().map(String::as_str) == Some("mcp") {
        if let Err(e) = spaces_core::mcp::serve_stdio() {
            eprintln!("preview mcp: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = seed(&Path::new(&data).with_file_name("spaces")) {
        eprintln!("preview: {e}");
    }
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    rt.block_on(async move {
        let (app, real) = http::bind(port).await.expect("app port");
        let landing = tokio::net::TcpListener::bind(("127.0.0.1", site)).await;
        println!("\n  App:      http://127.0.0.1:{real}/");
        match landing {
            Ok(l) => {
                println!("  Landing:  http://127.0.0.1:{site}/");
                tokio::spawn(
                    async move { axum::serve(l, axum::Router::new().fallback(page)).await },
                );
            }
            Err(e) => eprintln!("  Landing:  port {site}: {e}"),
        }
        println!("  Data:     {data}\n\n  Ctrl+C to stop.\n");
        if let Err(e) = http::serve(app, real).await {
            eprintln!("preview: {e}");
        }
    });
}

/// Fills the shelf the first time only.
fn seed(dir: &Path) -> anyhow::Result<()> {
    let mut s = settings::load();
    if s.spaces_dir.is_some() {
        return Ok(());
    }
    let st = Store::open(dir)?;
    for (name, kind, description) in SAMPLES {
        let port = if kind == "tool" { 0 } else { st.free_port(&[]) };
        let m = st.create(name, kind, description, port)?;
        if kind == "static" {
            st.write(&m.slug, "index.html", include_bytes!("pomodoro.html"))?;
            st.delete_file(&m.slug, "app.js")?;
            st.delete_file(&m.slug, "style.css")?;
        }
    }
    s.spaces_dir = Some(dir.to_path_buf());
    settings::save(&s);
    Ok(())
}

/// The landing as GitHub Pages serves it (`pages.yml` copies these three files next to it).
async fn page(uri: Uri) -> Response {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = uri.path().trim_start_matches('/').trim_end_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    if path
        .split(['/', '\\'])
        .any(|p| p == ".." || p.contains(':'))
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let file = match path {
        "install.sh" | "install.ps1" | "CHANGELOG.md" => root.join(path),
        _ => root.join("site").join(path),
    };
    let mime = |p: &Path| mime_guess::from_path(p).first_or_octet_stream().to_string();
    match tokio::fs::read(&file).await {
        Ok(b) => (
            [
                (header::CONTENT_TYPE, mime(&file)),
                (header::CACHE_CONTROL, "no-store".into()),
            ],
            b,
        )
            .into_response(),
        Err(_) => {
            let b = tokio::fs::read(root.join("site/404.html"))
                .await
                .unwrap_or_default();
            (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/html")],
                b,
            )
                .into_response()
        }
    }
}
