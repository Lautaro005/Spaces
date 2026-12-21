//! The starting template of each kind of space (`crates/core/templates/<kind>/`), embedded in the
//! binary. `{{name}}`, `{{slug}}` and `{{description}}` are replaced when a space is created.

use serde_json::json;

use crate::manifest::{Manifest, ToolDef};

#[derive(rust_embed::RustEmbed)]
#[folder = "templates/"]
struct Templates;

/// (relative path, raw content) of a kind's template.
pub fn files(kind: &str) -> Vec<(String, Vec<u8>)> {
    let prefix = format!("{kind}/");
    let mut out: Vec<(String, Vec<u8>)> = Templates::iter()
        .filter_map(|p| {
            let rel = p.strip_prefix(&prefix)?.to_string();
            Templates::get(&p).map(|f| (rel, f.data.into_owned()))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Text files get the placeholders replaced; the values are escaped for where they land
/// (Python/JS strings, HTML, TOML), so a name with quotes can't break the template.
pub fn render(path: &str, data: &[u8], name: &str, slug: &str, description: &str) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(data) else {
        return data.to_vec();
    };
    let ext = path.rsplit('.').next().unwrap_or("");
    let esc = |s: &str| -> String {
        match ext {
            "html" => crate::util::escape_html(s),
            "py" | "js" | "toml" => s
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', " ")
                .replace('`', "'")
                .replace("${", "$ {"),
            _ => s.replace('\n', " "),
        }
    };
    text.replace("{{name}}", &esc(name))
        .replace("{{slug}}", slug)
        .replace("{{description}}", &esc(description))
        .into_bytes()
}

/// The manifest a new space of this kind starts with.
pub fn manifest(kind: &str, name: &str, slug: &str, description: &str) -> Manifest {
    let today = crate::util::today();
    let runner = crate::runners::get(kind);
    let mut m = Manifest {
        name: name.to_string(),
        slug: slug.to_string(),
        description: description.to_string(),
        kind: kind.to_string(),
        icon: runner.map(|r| r.icon.to_string()).unwrap_or_default(),
        created: today.clone(),
        updated: today,
        ..Default::default()
    };
    // Local models only by default: Claude Code, Codex and Gemini use the user's subscriptions,
    // so a space gets them only when someone adds them on purpose.
    if kind != "docker" {
        m.models = vec!["ollama:*".into(), "llamacpp:*".into()];
    }
    if kind == "tool" {
        m.tools = vec![
            ToolDef {
                name: "word_count".into(),
                description: "Counts the words and characters of a text.".into(),
                input_schema: json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}),
            },
            ToolDef {
                name: "slugify".into(),
                description: "Turns a text into a URL-safe slug.".into(),
                input_schema: json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}),
            },
        ];
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_escaped() {
        let out = render(
            "app.py",
            b"title=\"{{name}}\"",
            "a\" + __import__('os')",
            "x",
            "",
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "title=\"a\\\" + __import__('os')\""
        );
        let out = render("index.html", b"<h1>{{name}}</h1>", "<script>", "x", "");
        assert_eq!(String::from_utf8(out).unwrap(), "<h1>&lt;script&gt;</h1>");
    }

    #[test]
    fn dotfiles_are_embedded() {
        assert!(files("gradio").iter().any(|(p, _)| p == ".gitignore"));
    }
}
