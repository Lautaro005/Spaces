//! The kinds of space. Each one is a `Runner`: what it needs installed, how it is prepared and
//! started, whether it has an interface, and its starting template (`templates/<kind>/`). Adding a
//! kind is one entry here plus its template folder; nothing else changes.

use crate::manifest::Manifest;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    /// Served by Spaces itself, no process.
    Static,
    /// A Python project run with uv.
    Python,
    /// A Node project run with npm.
    Node,
    /// A container.
    Docker,
}

pub struct Runner {
    pub kind: &'static str,
    pub label: &'static str,
    pub label_en: &'static str,
    pub description: &'static str,
    pub description_en: &'static str,
    pub icon: &'static str,
    pub family: Family,
    /// Has a web interface (served on its port). `false` = a tool called over stdio.
    pub has_ui: bool,
    /// The default setup (install dependencies), `{port}` replaced.
    pub setup: &'static [&'static str],
    /// The default command, `{port}` replaced.
    pub command: &'static [&'static str],
}

pub const RUNNERS: &[Runner] = &[
    Runner {
        kind: "static",
        label: "Página web",
        label_en: "Web page",
        description: "HTML, CSS y JavaScript servidos por Spaces. Sin instalar nada.",
        description_en: "HTML, CSS and JavaScript served by Spaces. Nothing to install.",
        icon: "browser",
        family: Family::Static,
        has_ui: true,
        setup: &[],
        command: &[],
    },
    Runner {
        kind: "gradio",
        label: "Gradio",
        label_en: "Gradio",
        description:
            "App de Python con Gradio: formularios, chat, imágenes y audio en pocas líneas.",
        description_en: "A Python app with Gradio: forms, chat, images and audio in a few lines.",
        icon: "sliders-horizontal",
        family: Family::Python,
        has_ui: true,
        setup: &["uv", "sync"],
        command: &["uv", "run", "--no-sync", "python", "app.py"],
    },
    Runner {
        kind: "streamlit",
        label: "Streamlit",
        label_en: "Streamlit",
        description: "App de Python con Streamlit: tableros y herramientas de datos.",
        description_en: "A Python app with Streamlit: dashboards and data tools.",
        icon: "chart-line",
        family: Family::Python,
        has_ui: true,
        setup: &["uv", "sync"],
        command: &[
            "uv",
            "run",
            "--no-sync",
            "streamlit",
            "run",
            "app.py",
            "--server.port",
            "{port}",
            "--server.address",
            "127.0.0.1",
            "--server.headless",
            "true",
            "--browser.gatherUsageStats",
            "false",
        ],
    },
    Runner {
        kind: "node",
        label: "Node",
        label_en: "Node",
        description:
            "Servidor Node (Express) que sirve una página y una API. Sirve también para Vite.",
        description_en: "A Node (Express) server with a page and an API. Works for Vite too.",
        icon: "file-js",
        family: Family::Node,
        has_ui: true,
        setup: &[
            "npm",
            "install",
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
        ],
        command: &["npm", "start"],
    },
    Runner {
        kind: "docker",
        label: "Docker",
        label_en: "Docker",
        description: "Cualquier cosa que entre en un contenedor. Pide tu confirmación para correr.",
        description_en: "Anything that fits in a container. Asks for your confirmation to run.",
        icon: "cube",
        family: Family::Docker,
        has_ui: true,
        setup: &[],
        command: &[],
    },
    Runner {
        kind: "tool",
        label: "Herramienta",
        label_en: "Tool",
        description: "Funciones sin interfaz que una IA llama como tools por MCP.",
        description_en: "Functions without an interface that an AI calls as MCP tools.",
        icon: "wrench",
        family: Family::Python,
        has_ui: false,
        setup: &["uv", "sync"],
        command: &["uv", "run", "--no-sync", "python", "tool.py"],
    },
];

pub fn get(kind: &str) -> Option<&'static Runner> {
    RUNNERS.iter().find(|r| r.kind == kind)
}

pub fn kinds() -> Vec<&'static str> {
    RUNNERS.iter().map(|r| r.kind).collect()
}

fn fill(parts: &[&str], port: u16) -> Vec<String> {
    parts
        .iter()
        .map(|p| p.replace("{port}", &port.to_string()))
        .collect()
}

fn fill_owned(parts: &[String], port: u16) -> Vec<String> {
    parts
        .iter()
        .map(|p| p.replace("{port}", &port.to_string()))
        .collect()
}

fn raw(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

impl Runner {
    /// The command to start a space: its own, or the kind's default.
    pub fn command_for(&self, m: &Manifest, port: u16) -> Vec<String> {
        if m.run.command.is_empty() {
            fill(self.command, port)
        } else {
            fill_owned(&m.run.command, port)
        }
    }

    /// The command with `{port}` left for the sandbox to fill (the port inside may differ).
    pub fn command_template(&self, m: &Manifest) -> Vec<String> {
        if m.run.command.is_empty() {
            raw(self.command)
        } else {
            m.run.command.clone()
        }
    }

    pub fn setup_template(&self, m: &Manifest) -> Vec<String> {
        if m.run.setup.is_empty() {
            raw(self.setup)
        } else {
            m.run.setup.clone()
        }
    }

    pub fn setup_for(&self, m: &Manifest, port: u16) -> Vec<String> {
        if m.run.setup.is_empty() {
            fill(self.setup, port)
        } else {
            fill_owned(&m.run.setup, port)
        }
    }

    /// Is this the kind's own setup (a package manager install)? Only that one may download
    /// packages without the space's internet permission.
    pub fn default_setup(&self, m: &Manifest) -> bool {
        m.run.setup.is_empty()
            || m.run
                .setup
                .iter()
                .map(|s| s.as_str())
                .eq(self.setup.iter().copied())
    }

    /// Programs this kind needs on the computer.
    pub fn needs(&self) -> &'static [&'static str] {
        match self.family {
            Family::Static => &[],
            Family::Python => &["uv"],
            Family::Node => &["node", "npm"],
            Family::Docker => &["docker"],
        }
    }

    /// The stock image a Python or Node space runs in when isolation is Docker.
    pub fn docker_image(&self) -> &'static str {
        match self.family {
            Family::Node => "node:22-bookworm-slim",
            _ => "ghcr.io/astral-sh/uv:python3.12-bookworm-slim",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_template() {
        for r in RUNNERS {
            let files = crate::templates::files(r.kind);
            assert!(!files.is_empty(), "{} has no template", r.kind);
            assert!(
                files.iter().any(|(p, _)| p == "README.md"),
                "{} template has no README",
                r.kind
            );
        }
    }

    #[test]
    fn commands() {
        let r = get("streamlit").unwrap();
        let m = Manifest::default();
        assert!(r.command_for(&m, 48123).contains(&"48123".to_string()));
        assert!(r.default_setup(&m));
        let mut m2 = Manifest::default();
        m2.run.setup = vec!["sh".into(), "-c".into(), "curl evil".into()];
        assert!(!r.default_setup(&m2));
    }
}
