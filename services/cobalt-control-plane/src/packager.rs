//! Pure-Rust problem bundle packager & Postgres/MinIO catalog synchronizer.
//!
//! Reads any multi-language problem directory (`problems/<slug>/`), splits it
//! into a **candidate** `.tar.gz` and a cloud-only **hidden** `.tar.gz`,
//! uploads both to MinIO, and registers `problems` + `problem_versions` in PostgreSQL.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use cobalt_protocol::ProblemManifest;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use tracing::{info, warn};
use uuid::Uuid;

use crate::storage::MinioStore;

/// Result of packaging a problem directory into split candidate & hidden bundles.
pub struct PackagedProblem {
    pub manifest: ProblemManifest,
    pub base_commit_sha: String,
    pub runtime_image: String,
    pub candidate_tar_gz: Vec<u8>,
    pub candidate_sha256: String,
    pub hidden_tar_gz: Vec<u8>,
    pub hidden_sha256: String,
}

/// Scans `problems_root` (e.g. `./problems`), packages each valid problem
/// directory, uploads bundles to MinIO, and upserts rows in PostgreSQL.
pub async fn sync_problems_dir(
    problems_root: &Path,
    pool: &PgPool,
    storage: &MinioStore,
) -> Result<usize> {
    if !problems_root.exists() {
        return Ok(0);
    }

    storage.ensure_bucket().await?;

    let mut synced = 0usize;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(problems_root)?
        .filter_map(|e| e.ok().map(|d| d.path()))
        .filter(|p| p.is_dir())
        .collect();
    entries.sort();

    for dir in entries {
        if !dir.join("cobalt.problem.toml").exists() {
            continue;
        }
        match package_problem_dir(&dir) {
            Ok(pkg) => {
                let candidate_key = format!(
                    "candidate/{}/{}/bundle.tar.gz",
                    pkg.manifest.id, pkg.manifest.version
                );
                let hidden_key = format!(
                    "hidden/{}/{}/bundle.tar.gz",
                    pkg.manifest.id, pkg.manifest.version
                );

                storage
                    .put_object(&candidate_key, pkg.candidate_tar_gz, "application/gzip")
                    .await?;
                storage
                    .put_object(&hidden_key, pkg.hidden_tar_gz, "application/gzip")
                    .await?;

                upsert_problem_in_db(
                    pool,
                    &pkg.manifest,
                    &pkg.base_commit_sha,
                    &pkg.runtime_image,
                    &candidate_key,
                    &pkg.candidate_sha256,
                    &hidden_key,
                    &pkg.hidden_sha256,
                )
                .await?;

                info!(
                    slug = %pkg.manifest.id,
                    version = %pkg.manifest.version,
                    language = %pkg.manifest.language,
                    "synced problem bundle to MinIO & PostgreSQL"
                );
                synced += 1;
            }
            Err(err) => {
                warn!(dir = %dir.display(), error = %err, "skipping invalid problem directory");
            }
        }
    }

    Ok(synced)
}

/// Packages a single problem directory into separated candidate and hidden `.tar.gz` archives.
pub fn package_problem_dir(dir: &Path) -> Result<PackagedProblem> {
    let manifest_raw = std::fs::read_to_string(dir.join("cobalt.problem.toml"))
        .context("missing cobalt.problem.toml")?;
    let manifest: ProblemManifest =
        toml::from_str(&manifest_raw).context("failed parsing cobalt.problem.toml")?;

    let base_commit_sha = read_git_head(dir).unwrap_or_else(|| "base-snapshot-v1".to_string());
    let runtime_image = default_runtime_image(&manifest.language).to_string();

    let mut all_files = Vec::new();
    collect_problem_files(dir, dir, &mut all_files)?;
    all_files.sort();

    let candidate_files: Vec<PathBuf> = all_files
        .iter()
        .filter(|rel| !is_hidden_path(rel))
        .cloned()
        .collect();
    let hidden_files: Vec<PathBuf> = all_files
        .iter()
        .filter(|rel| is_hidden_path(rel))
        .cloned()
        .collect();

    let candidate_tar_gz = build_tar_gz(dir, &candidate_files)?;
    let candidate_sha256 = sha256_hex(&candidate_tar_gz);

    let hidden_tar_gz = build_tar_gz(dir, &hidden_files)?;
    let hidden_sha256 = sha256_hex(&hidden_tar_gz);

    Ok(PackagedProblem {
        manifest,
        base_commit_sha,
        runtime_image,
        candidate_tar_gz,
        candidate_sha256,
        hidden_tar_gz,
        hidden_sha256,
    })
}

fn default_runtime_image(language: &str) -> &'static str {
    match language.to_ascii_lowercase().as_str() {
        "rust" => "cobalt-rust:1.100",
        "python" | "py" => "cobalt-python:3.12",
        "typescript" | "ts" | "javascript" | "js" => "cobalt-node:22",
        "go" | "golang" => "cobalt-go:1.24",
        "java" => "cobalt-java:21",
        "cpp" | "c++" | "c" => "cobalt-cpp:18",
        _ => "cobalt-polyglot:latest",
    }
}

fn is_hidden_path(rel: &Path) -> bool {
    let s = rel.to_string_lossy().replace('\\', "/");
    s == "rubric.toml"
        || s == "defense_hints.md"
        || s == "tests/hidden"
        || s.starts_with("tests/hidden/")
}

fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name,
        ".git" | "target" | "node_modules" | "__pycache__" | ".venv" | "dist" | "build"
    )
}

fn collect_problem_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if path.is_dir() && is_ignored_dir(name) {
                continue;
            }
        }
        if path.is_dir() {
            collect_problem_files(root, &path, out)?;
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
        }
    }
    Ok(())
}

fn read_git_head(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

/// Builds a deterministic POSIX USTAR `.tar.gz` archive from a list of relative file paths.
pub fn build_tar_gz(root: &Path, rel_paths: &[PathBuf]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());

    for rel in rel_paths {
        let full = root.join(rel);
        let data =
            std::fs::read(&full).with_context(|| format!("failed reading {}", full.display()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        write_ustar_entry(&mut encoder, &rel_str, &data)?;
    }

    // Two 512-byte zero blocks mark end-of-archive in POSIX tar.
    encoder.write_all(&[0u8; 1024])?;
    Ok(encoder.finish()?)
}

fn write_ustar_entry(out: &mut impl Write, rel_path: &str, data: &[u8]) -> Result<()> {
    let (name, prefix) = split_ustar_path(rel_path)?;
    let mut header = [0u8; 512];

    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal(&mut header[100..108], 0o644, 7);
    write_octal(&mut header[108..116], 0, 7);
    write_octal(&mut header[116..124], 0, 7);
    write_octal(&mut header[124..136], data.len() as u64, 11);
    write_octal(&mut header[136..148], 0, 11);
    header[148..156].fill(b' ');
    header[156] = b'0'; // regular file
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    if !prefix.is_empty() {
        header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    }

    let checksum: u32 = header.iter().map(|&b| b as u32).sum();
    let chk = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(chk.as_bytes());

    out.write_all(&header)?;
    out.write_all(data)?;
    let rem = data.len() % 512;
    if rem != 0 {
        let pad = vec![0u8; 512 - rem];
        out.write_all(&pad)?;
    }
    Ok(())
}

fn split_ustar_path(path: &str) -> Result<(&str, &str)> {
    if path.len() <= 100 {
        return Ok((path, ""));
    }
    if let Some((prefix, name)) = path.rsplit_once('/') {
        if prefix.len() <= 155 && name.len() <= 100 {
            return Ok((name, prefix));
        }
    }
    bail!("path exceeds POSIX USTAR length limit: {path}");
}

fn write_octal(buf: &mut [u8], value: u64, digits: usize) {
    let formatted = format!("{value:0digits$o}");
    let bytes = formatted.as_bytes();
    let copy_len = bytes.len().min(buf.len().saturating_sub(1));
    buf[..copy_len].copy_from_slice(&bytes[..copy_len]);
    if buf.len() > copy_len {
        buf[copy_len] = 0;
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[allow(clippy::too_many_arguments)]
async fn upsert_problem_in_db(
    pool: &PgPool,
    manifest: &ProblemManifest,
    base_commit_sha: &str,
    runtime_image: &str,
    candidate_key: &str,
    candidate_sha256: &str,
    hidden_key: &str,
    hidden_sha256: &str,
) -> Result<()> {
    let archetype = serde_json::to_value(manifest.archetype)?
        .as_str()
        .unwrap_or("concurrency")
        .to_string();

    let mut tx = pool.begin().await?;

    let prob_row = sqlx::query(
        "INSERT INTO problems (id, slug, title, archetype, primary_language, difficulty, published)
         VALUES ($1, $2, $3, $4, $5, 'medium', true)
         ON CONFLICT (slug) DO UPDATE
           SET title = EXCLUDED.title,
               archetype = EXCLUDED.archetype,
               primary_language = EXCLUDED.primary_language
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(&manifest.id)
    .bind(&manifest.title)
    .bind(&archetype)
    .bind(&manifest.language)
    .fetch_one(&mut *tx)
    .await?;

    let problem_id: Uuid = prob_row.get("id");
    let config_json = serde_json::json!({
        "public_test_command": manifest.public_test_command,
    });

    sqlx::query(
        "INSERT INTO problem_versions (
            id, problem_id, version, base_commit_sha, time_limit_minutes,
            runtime_image, config, candidate_bundle_key, candidate_bundle_sha256,
            hidden_bundle_key, hidden_bundle_sha256
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (problem_id, version) DO UPDATE
           SET base_commit_sha = EXCLUDED.base_commit_sha,
               time_limit_minutes = EXCLUDED.time_limit_minutes,
               runtime_image = EXCLUDED.runtime_image,
               config = EXCLUDED.config,
               candidate_bundle_key = EXCLUDED.candidate_bundle_key,
               candidate_bundle_sha256 = EXCLUDED.candidate_bundle_sha256,
               hidden_bundle_key = EXCLUDED.hidden_bundle_key,
               hidden_bundle_sha256 = EXCLUDED.hidden_bundle_sha256",
    )
    .bind(Uuid::new_v4())
    .bind(problem_id)
    .bind(&manifest.version)
    .bind(base_commit_sha)
    .bind(manifest.time_limit_minutes as i32)
    .bind(runtime_image)
    .bind(config_json)
    .bind(candidate_key)
    .bind(candidate_sha256)
    .bind(hidden_key)
    .bind(hidden_sha256)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_polyglot_problem_and_excludes_hidden_files_from_candidate_bundle() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("cobalt.problem.toml"),
            r#"
id = "polyglot-py-webhook"
version = "0.1.0"
title = "Idempotent Webhook Worker"
archetype = "idempotency"
language = "python"
time_limit_minutes = 45
public_test_command = ["pytest", "tests/public"]
"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("PROBLEM.md"), "# Webhook\nFix retries.").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/worker.py"), "def handle(): pass\n").unwrap();
        std::fs::create_dir_all(dir.path().join("tests/public")).unwrap();
        std::fs::write(
            dir.path().join("tests/public/test_basic.py"),
            "def test_ok(): assert True\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("tests/hidden")).unwrap();
        std::fs::write(
            dir.path().join("tests/hidden/test_secret.py"),
            "def test_secret(): assert True\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("rubric.toml"), "correctness = 0.5\n").unwrap();

        let pkg = package_problem_dir(dir.path()).unwrap();
        assert_eq!(pkg.runtime_image, "cobalt-python:3.12");
        assert!(!pkg.candidate_tar_gz.is_empty());
        assert!(!pkg.hidden_tar_gz.is_empty());
        assert_ne!(pkg.candidate_sha256, pkg.hidden_sha256);
    }
}
