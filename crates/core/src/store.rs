//! The spaces folder: one subfolder per space with its code, `README.md` and `space.json`.
//! Every path that comes from outside (the UI, an AI over MCP) goes through `Store::resolve`,
//! which only allows relative paths inside the space and never follows a link out of it.

use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::manifest::{self, Manifest};
use crate::{runners, templates, util};

/// Per file and per space limits (uploads from the UI and writes from an AI).
pub const MAX_FILE: usize = 20 * 1024 * 1024;
pub const MAX_SPACE: u64 = 200 * 1024 * 1024;
/// Folders Spaces manages inside a space (environments, caches): hidden from listings and
/// never written by the file tools.
pub const MANAGED: &[&str] = &[".spaces", ".venv", "node_modules", "__pycache__", ".git"];

/// Moves the whole spaces folder to a place that doesn't exist yet (or is an empty folder).
pub fn relocate(from: &Path, to: &Path) -> Result<()> {
    if !to.is_absolute() {
        bail!("elegí una carpeta (ruta completa)");
    }
    let home = util::home_dir();
    if to.starts_with(from) || from.starts_with(to) || to.starts_with(&home) {
        bail!("no puedo mover la carpeta ahí: elegí otra");
    }
    if to.symlink_metadata().is_ok() {
        // Only an empty folder goes away: `remove_dir` refuses one with anything in it.
        std::fs::remove_dir(to)
            .map_err(|_| anyhow!("{} ya existe y no está vacía", to.display()))?;
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(from, to).with_context(|| {
        format!(
            "no pude mover la carpeta a {} (si está en otro disco, movela a mano y elegila en Ajustes)",
            to.display()
        )
    })?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Store {
        Store { root }
    }

    /// The configured folder, created if needed.
    pub fn open(root: &Path) -> Result<Store> {
        std::fs::create_dir_all(root)
            .with_context(|| format!("no pude crear la carpeta {}", root.display()))?;
        let root = root.canonicalize()?;
        Ok(Store { root })
    }

    pub fn dir(&self, slug: &str) -> Result<PathBuf> {
        if !manifest::valid_slug(slug) {
            bail!("nombre de space inválido");
        }
        Ok(self.root.join(slug))
    }

    pub fn exists(&self, slug: &str) -> bool {
        self.dir(slug)
            .map(|d| d.join(manifest::FILE).is_file())
            .unwrap_or(false)
    }

    pub fn manifest(&self, slug: &str) -> Result<Manifest> {
        let p = self.dir(slug)?.join(manifest::FILE);
        let t = std::fs::read_to_string(&p).map_err(|_| anyhow!("no existe el space «{slug}»"))?;
        let m = Manifest::parse(&t)?;
        if m.slug != slug {
            bail!(
                "space.json: el slug «{}» no coincide con la carpeta «{slug}»",
                m.slug
            );
        }
        Ok(m)
    }

    pub fn save_manifest(&self, m: &Manifest) -> Result<()> {
        m.validate()?;
        let p = self.dir(&m.slug)?.join(manifest::FILE);
        util::write_atomic(&p, m.to_json().as_bytes(), false)?;
        Ok(())
    }

    /// Every space, with its manifest or the error that keeps it from loading.
    pub fn list(&self) -> Vec<(String, Result<Manifest>)> {
        let mut out = vec![];
        let Ok(rd) = std::fs::read_dir(&self.root) else {
            return out;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !manifest::valid_slug(&name) || !e.path().join(manifest::FILE).is_file() {
                continue;
            }
            // A space folder that is a link could point anywhere: skip it.
            if e.file_type().map(|t| t.is_symlink()).unwrap_or(true) {
                continue;
            }
            let m = self.manifest(&name);
            out.push((name, m));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Creates a space from its kind's template.
    pub fn create(&self, name: &str, kind: &str, description: &str, port: u16) -> Result<Manifest> {
        let name = name.trim();
        if name.is_empty() {
            bail!("poné un nombre");
        }
        if runners::get(kind).is_none() {
            bail!(
                "tipo desconocido «{kind}» (tipos: {})",
                runners::kinds().join(", ")
            );
        }
        let base = manifest::slugify(name);
        let mut slug = base.clone();
        let mut i = 2;
        while self.dir(&slug)?.exists() {
            slug = format!("{}-{i}", base.chars().take(44).collect::<String>());
            i += 1;
        }
        let dir = self.dir(&slug)?;
        std::fs::create_dir_all(&dir)?;
        for (rel, data) in templates::files(kind) {
            let p = dir.join(&rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, templates::render(&rel, &data, name, &slug, description))?;
        }
        let mut m = templates::manifest(kind, name, &slug, description);
        m.run.port = port;
        self.save_manifest(&m)?;
        Ok(m)
    }

    /// Resolves a path inside a space: relative, no `..`, no managed folders when writing, and
    /// never through a link that leaves the space.
    pub fn resolve(&self, slug: &str, rel: &str, writing: bool) -> Result<PathBuf> {
        let dir = self.dir(slug)?;
        let rel = rel.trim().replace('\\', "/");
        let rel = rel.trim_start_matches("./");
        if rel.is_empty() || rel.len() > 512 {
            bail!("ruta inválida");
        }
        let p = Path::new(rel);
        let mut clean = PathBuf::new();
        for c in p.components() {
            match c {
                Component::Normal(s) => {
                    let s = s.to_string_lossy();
                    if s.contains('\0') {
                        bail!("ruta inválida");
                    }
                    clean.push(s.as_ref());
                }
                Component::CurDir => {}
                _ => bail!("la ruta tiene que ser relativa a la carpeta del space"),
            }
        }
        let first = clean
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_default();
        if writing && MANAGED.contains(&first.as_str()) {
            bail!("«{first}» lo maneja Spaces");
        }
        let full = dir.join(&clean);
        // Check every existing ancestor for links that leave the space.
        let root = dir.canonicalize().unwrap_or(dir.clone());
        let mut probe = full.clone();
        loop {
            if probe.exists() || probe.symlink_metadata().is_ok() {
                let real = probe
                    .canonicalize()
                    .map_err(|_| anyhow!("ruta inválida (un enlace roto)"))?;
                if !real.starts_with(&root) {
                    bail!("la ruta sale de la carpeta del space");
                }
                break;
            }
            if !probe.pop() || probe == dir {
                break;
            }
        }
        Ok(full)
    }

    pub fn read(&self, slug: &str, rel: &str) -> Result<Vec<u8>> {
        let p = self.resolve(slug, rel, false)?;
        let meta = std::fs::metadata(&p).map_err(|_| anyhow!("no existe «{rel}»"))?;
        if !meta.is_file() {
            bail!("«{rel}» no es un archivo");
        }
        if meta.len() as usize > MAX_FILE {
            bail!("«{rel}» es demasiado grande para leerlo (máx. 20 MB)");
        }
        Ok(std::fs::read(&p)?)
    }

    pub fn write(&self, slug: &str, rel: &str, data: &[u8]) -> Result<()> {
        if data.len() > MAX_FILE {
            bail!("el archivo pasa el límite de 20 MB");
        }
        let p = self.resolve(slug, rel, true)?;
        if p.file_name().is_some_and(|n| n == manifest::FILE)
            && p.parent() == Some(&self.dir(slug)?)
        {
            // space.json goes through validation.
            let m = Manifest::parse(std::str::from_utf8(data)?)?;
            if m.slug != slug {
                bail!("space.json: no se puede cambiar el slug");
            }
        }
        let old = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if self.size(slug).saturating_sub(old) + data.len() as u64 > MAX_SPACE {
            bail!("el space pasa el límite de 200 MB");
        }
        util::write_atomic(&p, data, false)?;
        Ok(())
    }

    /// Replaces `old` with `new` once (it must appear exactly once).
    pub fn edit(&self, slug: &str, rel: &str, old: &str, new: &str) -> Result<()> {
        let text =
            String::from_utf8(self.read(slug, rel)?).map_err(|_| anyhow!("«{rel}» no es texto"))?;
        let n = text.matches(old).count();
        if old.is_empty() || n != 1 {
            bail!("el texto a reemplazar tiene que aparecer exactamente una vez (aparece {n})");
        }
        self.write(slug, rel, text.replacen(old, new, 1).as_bytes())
    }

    pub fn delete_file(&self, slug: &str, rel: &str) -> Result<()> {
        let p = self.resolve(slug, rel, true)?;
        if p == self.dir(slug)?.join(manifest::FILE) {
            bail!("space.json no se borra: para borrar el space pedíselo al usuario");
        }
        let meta = std::fs::symlink_metadata(&p).map_err(|_| anyhow!("no existe «{rel}»"))?;
        if meta.is_dir() {
            std::fs::remove_dir_all(&p)?;
        } else {
            std::fs::remove_file(&p)?;
        }
        Ok(())
    }

    /// The files of a space (without the managed folders), up to 2000.
    pub fn files(&self, slug: &str) -> Result<Vec<Value>> {
        let dir = self.dir(slug)?;
        let mut out = vec![];
        let walker = walkdir::WalkDir::new(&dir)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                !(e.depth() == 1 && MANAGED.contains(&e.file_name().to_string_lossy().as_ref()))
                    && e.file_name() != "node_modules"
                    && e.file_name() != "__pycache__"
            });
        for e in walker.flatten() {
            if out.len() >= 2000 {
                break;
            }
            let rel = e
                .path()
                .strip_prefix(&dir)
                .unwrap_or(e.path())
                .to_string_lossy()
                .replace('\\', "/");
            let ft = e.file_type();
            out.push(json!({
                "path": rel,
                "dir": ft.is_dir(),
                "size": if ft.is_file() { e.metadata().map(|m| m.len()).unwrap_or(0) } else { 0 },
            }));
        }
        Ok(out)
    }

    /// Bytes used by a space's own files (without environments and caches).
    pub fn size(&self, slug: &str) -> u64 {
        let Ok(dir) = self.dir(slug) else { return 0 };
        walkdir::WalkDir::new(&dir)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                !(e.depth() == 1 && MANAGED.contains(&e.file_name().to_string_lossy().as_ref()))
            })
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
            .sum()
    }

    /// Removes a space's whole folder. Only the user may ask for it (the UI); an AI only leaves a
    /// request.
    pub fn delete_space(&self, slug: &str) -> Result<()> {
        let dir = self.dir(slug)?;
        if !dir.join(manifest::FILE).is_file() {
            bail!("no existe el space «{slug}»");
        }
        let meta = std::fs::symlink_metadata(&dir)?;
        if meta.file_type().is_symlink() {
            bail!("la carpeta del space es un enlace: no la borro");
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// Ports already taken by spaces (from their manifests).
    pub fn used_ports(&self) -> Vec<u16> {
        self.list()
            .into_iter()
            .filter_map(|(_, m)| m.ok().map(|m| m.run.port))
            .filter(|p| *p != 0)
            .collect()
    }

    /// A free port in 48100–48999 that no other space claims.
    pub fn free_port(&self, avoid: &[u16]) -> u16 {
        let used = self.used_ports();
        let start = manifest::PORT_MIN + (util::now_ms() % 97) as u16;
        for i in 0..=(manifest::PORT_MAX - manifest::PORT_MIN) {
            let p = manifest::PORT_MIN
                + (start - manifest::PORT_MIN + i) % (manifest::PORT_MAX - manifest::PORT_MIN + 1);
            if used.contains(&p) || avoid.contains(&p) {
                continue;
            }
            if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
                return p;
            }
        }
        manifest::PORT_MIN
    }

    /// `README.md` of a space, if it has one.
    pub fn readme(&self, slug: &str) -> String {
        self.read(slug, "README.md")
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let t = tempfile::tempdir().unwrap();
        let s = Store::open(t.path()).unwrap();
        (t, s)
    }

    #[test]
    fn create_list_and_files() {
        let (_t, s) = store();
        let m = s.create("Mi Demo", "gradio", "Una prueba", 48150).unwrap();
        assert_eq!(m.slug, "mi-demo");
        let m2 = s.create("Mi Demo", "static", "", 48151).unwrap();
        assert_eq!(m2.slug, "mi-demo-2");
        assert_eq!(s.list().len(), 2);
        let app = String::from_utf8(s.read("mi-demo", "app.py").unwrap()).unwrap();
        assert!(app.contains("# Mi Demo"));
        let files = s.files("mi-demo").unwrap();
        assert!(files.iter().any(|f| f["path"] == "space.json"));
        assert_eq!(s.used_ports().len(), 2);
    }

    #[test]
    fn relocate_never_overwrites() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("Documents/Spaces");
        let s = Store::open(&from).unwrap();
        s.create("Demo", "static", "", 48150).unwrap();
        let busy = t.path().join("busy");
        std::fs::create_dir(&busy).unwrap();
        std::fs::write(busy.join("mine.txt"), "x").unwrap();
        assert!(relocate(&from, &busy).is_err());
        assert!(relocate(&from, &from.join("inside")).is_err());
        assert!(relocate(&from, Path::new("Spaces")).is_err());
        assert!(from.join("demo/space.json").is_file());
        let to = t.path().join("Spaces");
        std::fs::create_dir(&to).unwrap();
        relocate(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(Store::open(&to).unwrap().list().len(), 1);
    }

    #[test]
    fn paths_stay_inside() {
        let (_t, s) = store();
        s.create("Caja", "static", "", 48160).unwrap();
        assert!(s.resolve("caja", "../x", false).is_err());
        assert!(s.resolve("caja", "/etc/passwd", false).is_err());
        assert!(s.resolve("caja", ".venv/lib", true).is_err());
        assert!(s.resolve("caja", ".spaces/home/x", true).is_err());
        assert!(s.resolve("caja", "src/app.js", true).is_ok());
        s.write("caja", "src/a.txt", b"hola").unwrap();
        assert_eq!(s.read("caja", "./src/a.txt").unwrap(), b"hola");
        s.edit("caja", "src/a.txt", "hola", "chau").unwrap();
        assert_eq!(s.read("caja", "src/a.txt").unwrap(), b"chau");
        assert!(s.edit("caja", "src/a.txt", "zzz", "y").is_err());
        assert!(s.delete_file("caja", "space.json").is_err());
        assert!(s.dir("../caja").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_out_are_refused() {
        let (t, s) = store();
        s.create("Link", "static", "", 48170).unwrap();
        let outside = t.path().join("secret.txt");
        std::fs::write(&outside, "x").unwrap();
        std::os::unix::fs::symlink(&outside, s.dir("link").unwrap().join("leak.txt")).unwrap();
        assert!(s.read("link", "leak.txt").is_err());
        std::os::unix::fs::symlink(t.path(), s.dir("link").unwrap().join("up")).unwrap();
        assert!(s.write("link", "up/new.txt", b"x").is_err());
    }

    #[test]
    fn manifest_writes_are_validated() {
        let (_t, s) = store();
        s.create("Valida", "static", "", 48180).unwrap();
        assert!(s.write("valida", "space.json", b"{not json").is_err());
        let mut m = s.manifest("valida").unwrap();
        m.slug = "otra".into();
        assert!(s
            .write("valida", "space.json", m.to_json().as_bytes())
            .is_err());
    }
}
