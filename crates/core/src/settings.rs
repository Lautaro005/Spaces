//! `~/.spaces/settings.json` (0600). Unknown keys are kept, so newer versions never lose older
//! settings.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::util;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// The folder where every space lives (one subfolder each). Empty until the first run.
    pub spaces_dir: Option<PathBuf>,
    /// "system" | "es" | "en"
    pub language: String,
    /// "system" | "light" | "dark"
    pub theme: String,
    /// "auto" (the system's own sandbox) | "docker" (every space with code runs in a container).
    pub isolation: String,
    /// Ollama's address (empty = http://127.0.0.1:11434).
    pub ollama_url: String,
    /// llama.cpp's address (empty = the WorkStudio app on :9931, then llama-server on :8080).
    pub llamacpp_url: String,
    pub onboarded: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            spaces_dir: None,
            language: "system".into(),
            theme: "system".into(),
            isolation: "auto".into(),
            ollama_url: String::new(),
            llamacpp_url: String::new(),
            onboarded: false,
            extra: BTreeMap::new(),
        }
    }
}

fn path() -> PathBuf {
    util::home_dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) {
    if let Ok(t) = serde_json::to_vec_pretty(s) {
        let _ = util::write_atomic(&path(), &t, true);
    }
}

impl Settings {
    /// Is the interface in English? ("system" follows the system language.)
    pub fn english(&self) -> bool {
        match self.language.as_str() {
            "en" => true,
            "es" => false,
            _ => system_english(),
        }
    }

    pub fn public(&self) -> Value {
        json!({
            "spaces_dir": self.spaces_dir,
            "language": self.language,
            "theme": self.theme,
            "isolation": self.isolation,
            "ollama_url": self.ollama_url,
            "llamacpp_url": self.llamacpp_url,
            "onboarded": self.onboarded,
            "english": self.english(),
        })
    }

    /// Applies the fields the UI may change. The spaces folder goes through `set_spaces_dir`.
    pub fn merge(&mut self, patch: &Value) -> anyhow::Result<()> {
        if let Some(v) = patch.get("language").and_then(|v| v.as_str()) {
            if ["system", "es", "en"].contains(&v) {
                self.language = v.into();
            }
        }
        if let Some(v) = patch.get("theme").and_then(|v| v.as_str()) {
            if ["system", "light", "dark"].contains(&v) {
                self.theme = v.into();
            }
        }
        if let Some(v) = patch.get("isolation").and_then(|v| v.as_str()) {
            if ["auto", "docker"].contains(&v) {
                self.isolation = v.into();
            }
        }
        for (key, slot) in [
            ("ollama_url", &mut self.ollama_url),
            ("llamacpp_url", &mut self.llamacpp_url),
        ] {
            if let Some(v) = patch.get(key).and_then(|v| v.as_str()) {
                let v = v.trim().trim_end_matches('/');
                // Model servers must be on this computer: prompts never leave it by accident.
                if !v.is_empty() && !util::is_loopback_url(v) {
                    anyhow::bail!(
                        "la dirección tiene que ser de esta compu (127.0.0.1 o localhost)"
                    );
                }
                *slot = v.to_string();
            }
        }
        Ok(())
    }
}

/// The system language, read once.
pub fn system_english() -> bool {
    use std::sync::OnceLock;
    static E: OnceLock<bool> = OnceLock::new();
    *E.get_or_init(|| {
        let lang = std::env::var("LANG")
            .or_else(|_| std::env::var("LC_ALL"))
            .unwrap_or_default();
        if !lang.is_empty() {
            return !lang.to_ascii_lowercase().starts_with("es");
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(o) = util::command("defaults")
                .args(["read", "-g", "AppleLanguages"])
                .output()
            {
                let t = String::from_utf8_lossy(&o.stdout).to_ascii_lowercase();
                if let Some(first) = t.split('"').nth(1) {
                    return !first.starts_with("es");
                }
            }
        }
        true
    })
}

/// Picks the Spanish or English text.
pub fn tr<'a>(s: &Settings, es: &'a str, en: &'a str) -> &'a str {
    if s.english() {
        en
    } else {
        es
    }
}
