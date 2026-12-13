//! Local disk fallback cache (`~/.cobalt/archive/`) backing up scaffolded
//! starters & user solutions alongside MinIO + PostgreSQL.

use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;
use cobalt_protocol::SavedWorkspaceSummary;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub fn archive_cache_root() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".cobalt").join("archive")
}

fn index_path() -> PathBuf {
    archive_cache_root().join("index.json")
}

pub fn load_local_index() -> Vec<SavedWorkspaceSummary> {
    let path = index_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_local_starter(summary: SavedWorkspaceSummary, starter_bytes: &[u8]) -> Result<()> {
    let root = archive_cache_root();
    let ws_dir = root.join(summary.id.to_string());
    std::fs::create_dir_all(&ws_dir)?;
    std::fs::write(ws_dir.join("starter.tar.gz"), starter_bytes)?;

    let mut items = load_local_index();
    items.retain(|it| it.id != summary.id);
    items.insert(0, summary);
    std::fs::create_dir_all(&root)?;
    std::fs::write(index_path(), serde_json::to_vec_pretty(&items)?)?;
    Ok(())
}

pub fn save_local_solution(
    id: Uuid,
    unified_patch: &str,
    solution_bytes: &[u8],
    tests_passed: Option<bool>,
) -> Result<()> {
    let root = archive_cache_root();
    let ws_dir = root.join(id.to_string());
    std::fs::create_dir_all(&ws_dir)?;
    std::fs::write(ws_dir.join("solution.tar.gz"), solution_bytes)?;

    let mut items = load_local_index();
    if let Some(entry) = items.iter_mut().find(|it| it.id == id) {
        entry.status = "solved".to_string();
        entry.tests_passed = tests_passed;
        entry.unified_patch = Some(unified_patch.to_string());
        entry.updated_at = Utc::now();
        std::fs::write(index_path(), serde_json::to_vec_pretty(&items)?)?;
    }
    Ok(())
}

pub fn read_local_bundle(id: Uuid, kind: &str) -> Result<(Vec<u8>, String)> {
    let file = match kind {
        "solution" => archive_cache_root()
            .join(id.to_string())
            .join("solution.tar.gz"),
        _ => archive_cache_root()
            .join(id.to_string())
            .join("starter.tar.gz"),
    };
    let bytes = std::fs::read(&file)
        .with_context(|| format!("missing local archive bundle {}", file.display()))?;
    let sha = hex::encode(Sha256::digest(&bytes));
    Ok((bytes, sha))
}
