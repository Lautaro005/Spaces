//! What the user allowed each space, and the requests waiting for them.
//!
//! A space's `space.json` can *ask* for internet; an AI can *ask* to delete a space or run a
//! Docker one. None of that happens until the user says yes in the app: the answers live here
//! (`~/.spaces/approvals.json`, 0600), outside every space folder, where no space can write.

use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::util;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Grant {
    pub network: bool,
    pub docker: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Request {
    pub id: String,
    pub slug: String,
    /// "network" | "docker" | "delete"
    pub kind: String,
    pub reason: String,
    pub created: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Data {
    pub grants: BTreeMap<String, Grant>,
    pub pending: Vec<Request>,
}

fn path() -> std::path::PathBuf {
    util::home_dir().join("approvals.json")
}

fn lock() -> &'static Mutex<()> {
    static L: Mutex<()> = Mutex::new(());
    &L
}

pub fn load() -> Data {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(d: &Data) -> Result<()> {
    util::write_atomic(&path(), &serde_json::to_vec_pretty(d)?, true)?;
    Ok(())
}

fn update<T>(f: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
    let _g = lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut d = load();
    let r = f(&mut d)?;
    save(&d)?;
    Ok(r)
}

pub fn grant(slug: &str) -> Grant {
    load().grants.get(slug).cloned().unwrap_or_default()
}

/// Leaves a request for the user (once per space and kind). Returns its id.
pub fn request(slug: &str, kind: &str, reason: &str) -> Result<String> {
    if !["network", "docker", "delete"].contains(&kind) {
        bail!("pedido desconocido");
    }
    update(|d| {
        if let Some(r) = d.pending.iter().find(|r| r.slug == slug && r.kind == kind) {
            return Ok(r.id.clone());
        }
        let id = util::new_id();
        d.pending.push(Request {
            id: id.clone(),
            slug: slug.into(),
            kind: kind.into(),
            reason: util::clip(reason.trim(), 500),
            created: chrono::Local::now().to_rfc3339(),
        });
        Ok(id)
    })
}

pub fn pending() -> Vec<Request> {
    load().pending
}

/// The user's answer. Returns the request (the caller deletes the space for an approved
/// `delete`).
pub fn answer(id: &str, approve: bool) -> Result<Request> {
    update(|d| {
        let i = d
            .pending
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| anyhow::anyhow!("ese pedido ya no existe"))?;
        let r = d.pending.remove(i);
        if approve {
            let g = d.grants.entry(r.slug.clone()).or_default();
            match r.kind.as_str() {
                "network" => g.network = true,
                "docker" => g.docker = true,
                _ => {}
            }
        }
        Ok(r)
    })
}

/// Sets a permission directly (the switches in a space's page).
pub fn set(slug: &str, network: Option<bool>, docker: Option<bool>) -> Result<Grant> {
    update(|d| {
        let g = d.grants.entry(slug.into()).or_default();
        if let Some(v) = network {
            g.network = v;
        }
        if let Some(v) = docker {
            g.docker = v;
        }
        let out = g.clone();
        d.pending.retain(|r| {
            !(r.slug == slug
                && ((r.kind == "network" && network.is_some())
                    || (r.kind == "docker" && docker.is_some())))
        });
        Ok(out)
    })
}

/// Forgets everything about a space (after it is deleted).
pub fn forget(slug: &str) {
    let _ = update(|d| {
        d.grants.remove(slug);
        d.pending.retain(|r| r.slug != slug);
        Ok(())
    });
}

pub fn public() -> Value {
    let d = load();
    json!({"grants": d.grants, "pending": d.pending})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_answers() {
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("SPACES_HOME", t.path());
        let id = request("demo", "network", "lee una API").unwrap();
        assert_eq!(request("demo", "network", "otra vez").unwrap(), id);
        assert!(!grant("demo").network);
        let r = answer(&id, true).unwrap();
        assert_eq!(r.kind, "network");
        assert!(grant("demo").network);
        assert!(answer(&id, true).is_err());
        let id = request("demo", "delete", "").unwrap();
        answer(&id, false).unwrap();
        set("demo", Some(false), Some(true)).unwrap();
        assert_eq!(
            grant("demo"),
            Grant {
                network: false,
                docker: true
            }
        );
        forget("demo");
        assert_eq!(grant("demo"), Grant::default());
        assert!(request("demo", "root", "").is_err());
    }
}
