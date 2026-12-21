//! `space.json`: what a space is and how it runs. The AI writes it; Spaces validates it on every
//! read and write. Permissions written here are only a request: they count once the user approves
//! them in the app (`approvals.rs`).

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA: u32 = 1;
pub const FILE: &str = "space.json";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Run {
    /// The command that starts the space, as a list (no shell). Empty = the type's default.
    pub command: Vec<String>,
    /// What prepares it once (install dependencies). Empty = the type's default.
    pub setup: Vec<String>,
    /// Port on 127.0.0.1 (48100–48999). 0 = Spaces picks one.
    pub port: u16,
    /// Extra environment variables (no secrets: they are visible in the folder).
    pub env: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Permissions {
    /// Internet access (and access to other programs on this computer).
    pub network: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    pub slug: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub version: String,
    pub run: Run,
    /// Model ids the space may use through the local API (`ollama:gemma3`, `llamacpp:*`, `*`).
    pub models: Vec<String>,
    pub permissions: Permissions,
    /// Functions a space of type `tool` exposes (also allowed in other types, called by stdio).
    pub tools: Vec<ToolDef>,
    /// Phosphor icon name for the gallery.
    pub icon: String,
    /// Docker image for the `docker` type when there is no Dockerfile.
    pub image: String,
    pub created: String,
    pub updated: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Manifest {
    fn default() -> Self {
        Manifest {
            schema: SCHEMA,
            name: String::new(),
            slug: String::new(),
            description: String::new(),
            kind: "static".into(),
            version: "0.1.0".into(),
            run: Run::default(),
            models: vec![],
            permissions: Permissions::default(),
            tools: vec![],
            icon: String::new(),
            image: String::new(),
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

pub const PORT_MIN: u16 = 48100;
pub const PORT_MAX: u16 = 48999;

/// A folder-safe slug: lowercase ASCII letters, digits and dashes, 2–48 characters.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' | 'Á' | 'À' | 'Ä' | 'Â' => 'a',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'Ó' | 'Ò' | 'Ö' | 'Ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
            'ñ' | 'Ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut out: String = out.trim_matches('-').chars().take(48).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() < 2 {
        out = format!("space-{}", &crate::util::new_id()[..6]);
    }
    out
}

pub fn valid_slug(s: &str) -> bool {
    (2..=48).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

fn valid_model(m: &str) -> bool {
    m == "*"
        || (m.len() <= 160
            && m.contains(':')
            && !m.chars().any(|c| c.is_control() || c.is_whitespace()))
}

impl Manifest {
    /// Checks a manifest. Unknown types are rejected so a typo never runs with the wrong runner.
    pub fn validate(&self) -> Result<()> {
        if self.schema == 0 || self.schema > SCHEMA {
            bail!("space.json: schema {} no es compatible", self.schema);
        }
        if self.name.trim().is_empty() || self.name.len() > 120 {
            bail!("space.json: el nombre tiene que tener entre 1 y 120 caracteres");
        }
        if !valid_slug(&self.slug) {
            bail!("space.json: slug inválido (minúsculas, números y guiones)");
        }
        if crate::runners::get(&self.kind).is_none() {
            bail!(
                "space.json: tipo desconocido «{}» (tipos: {})",
                self.kind,
                crate::runners::kinds().join(", ")
            );
        }
        if self.description.len() > 2000 {
            bail!("space.json: la descripción es demasiado larga");
        }
        if self.run.port != 0 && !(PORT_MIN..=PORT_MAX).contains(&self.run.port) {
            bail!("space.json: el puerto tiene que estar entre {PORT_MIN} y {PORT_MAX}");
        }
        for part in self.run.command.iter().chain(self.run.setup.iter()) {
            if part.contains('\0') || part.len() > 1000 {
                bail!("space.json: comando inválido");
            }
        }
        if self.run.command.len() > 64 || self.run.setup.len() > 64 {
            bail!("space.json: comando demasiado largo");
        }
        for (k, v) in &self.run.env {
            let ok_key = !k.is_empty()
                && k.len() <= 64
                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !k.starts_with("SPACES_");
            if !ok_key || v.len() > 4000 || v.contains('\0') {
                bail!("space.json: variable de entorno inválida «{k}»");
            }
            if is_reserved_env(k) {
                bail!("space.json: «{k}» la pone Spaces, no se puede cambiar");
            }
        }
        if self.models.len() > 32 || !self.models.iter().all(|m| valid_model(m)) {
            bail!("space.json: lista de modelos inválida (ids como «ollama:gemma3», «llamacpp:*» o «*»)");
        }
        if self.tools.len() > 64 {
            bail!("space.json: demasiadas tools");
        }
        for t in &self.tools {
            let ok = !t.name.is_empty()
                && t.name.len() <= 48
                && t.name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !ok {
                bail!("space.json: nombre de tool inválido «{}»", t.name);
            }
        }
        if self.image.len() > 200
            || self
                .image
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            bail!("space.json: imagen de Docker inválida");
        }
        Ok(())
    }

    pub fn parse(text: &str) -> Result<Manifest> {
        let m: Manifest = serde_json::from_str(text)
            .map_err(|e| anyhow::anyhow!("space.json no es JSON válido: {e}"))?;
        m.validate()?;
        Ok(m)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// Does this space allow `model`? `ollama:*` = any Ollama model; `*` = any model that runs on
    /// this computer (Ollama, llama.cpp). Claude Code, Codex, Gemini and OpenCue use the user's
    /// accounts, so they must be named on purpose (`claude:*`, `codex:gpt-6-sol`…).
    pub fn allows_model(&self, model: &str) -> bool {
        let local = model.starts_with("ollama:") || model.starts_with("llamacpp:");
        self.models.iter().any(|m| {
            (m == "*" && local)
                || m == model
                || m.strip_suffix('*')
                    .is_some_and(|prefix| !prefix.is_empty() && model.starts_with(prefix))
        })
    }
}

/// Variables Spaces sets itself.
pub fn is_reserved_env(k: &str) -> bool {
    matches!(
        k,
        "HOME"
            | "USERPROFILE"
            | "TMPDIR"
            | "TMP"
            | "TEMP"
            | "PATH"
            | "PORT"
            | "LD_PRELOAD"
            | "LD_LIBRARY_PATH"
            | "DYLD_INSERT_LIBRARIES"
            | "DYLD_LIBRARY_PATH"
            | "PYTHONPATH"
            | "NODE_OPTIONS"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Resumidor de PDFs"), "resumidor-de-pdfs");
        assert_eq!(slugify("  Ñandú — día 1 "), "nandu-dia-1");
        assert!(slugify("!!").starts_with("space-"));
        assert!(valid_slug("a1-b"));
        assert!(!valid_slug("-a"));
        assert!(!valid_slug("A"));
        assert!(!valid_slug("../x"));
    }

    #[test]
    fn validation() {
        let mut m = Manifest {
            name: "x".into(),
            slug: "xx".into(),
            kind: "gradio".into(),
            ..Default::default()
        };
        m.validate().unwrap();
        m.kind = "php".into();
        assert!(m.validate().is_err());
        m.kind = "static".into();
        m.run.port = 80;
        assert!(m.validate().is_err());
        m.run.port = 48200;
        m.run.env.insert("PATH".into(), "/evil".into());
        assert!(m.validate().is_err());
        m.run.env.clear();
        m.run.env.insert("SPACES_TOKEN".into(), "x".into());
        assert!(m.validate().is_err());
        m.run.env.clear();
        m.models = vec!["ollama:*".into()];
        m.validate().unwrap();
        assert!(m.allows_model("ollama:gemma3"));
        assert!(!m.allows_model("claude:opus"));
        m.models = vec!["*".into()];
        assert!(m.allows_model("llamacpp:qwen"));
        assert!(!m.allows_model("claude:opus"));
        m.models = vec!["claude:*".into()];
        assert!(m.allows_model("claude:opus"));
        m.models = vec!["no spaces allowed".into()];
        assert!(m.validate().is_err());
    }

    #[test]
    fn unknown_fields_survive() {
        let t = r#"{"schema":1,"name":"a","slug":"ab","type":"static","future":{"x":1}}"#;
        let m = Manifest::parse(t).unwrap();
        assert!(m.to_json().contains("future"));
    }
}
