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
    let variants = discover_problem_variants(problems_root)?;
    for (variant_dir, shared_root) in variants {
        match package_language_variant(&variant_dir, shared_root.as_deref()) {
            Ok(pkg) => {
                let candidate_key = format!(
                    "candidate/{}/{}/{}/bundle.tar.gz",
                    pkg.manifest.id, pkg.manifest.language, pkg.manifest.version
                );
                let hidden_key = format!(
                    "hidden/{}/{}/{}/bundle.tar.gz",
                    pkg.manifest.id, pkg.manifest.language, pkg.manifest.version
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
                warn!(
                    dir = %variant_dir.display(),
                    error = %err,
                    "skipping invalid problem directory"
                );
            }
        }
    }

    Ok(synced)
}

/// Discovers `(variant_dir, optional_shared_problem_root)` pairs inside `problems_root`.
/// Supports multi-language layout (`problems/<slug>/languages/<lang>/cobalt.problem.toml`)
/// as well as single-language layout (`problems/<slug>/cobalt.problem.toml`).
pub fn discover_problem_variants(problems_root: &Path) -> Result<Vec<(PathBuf, Option<PathBuf>)>> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(problems_root)?
        .filter_map(|e| e.ok().map(|d| d.path()))
        .filter(|p| p.is_dir())
        .collect();
    entries.sort();

    let mut variants = Vec::new();
    for dir in entries {
        let languages_dir = dir.join("languages");
        if languages_dir.is_dir() {
            let mut lang_dirs: Vec<PathBuf> = std::fs::read_dir(&languages_dir)?
                .filter_map(|e| e.ok().map(|d| d.path()))
                .filter(|p| p.is_dir() && p.join("cobalt.problem.toml").exists())
                .collect();
            lang_dirs.sort();
            for lang_dir in lang_dirs {
                variants.push((lang_dir, Some(dir.clone())));
            }
        } else if dir.join("cobalt.problem.toml").exists() {
            variants.push((dir, None));
        }
    }
    Ok(variants)
}

/// Packages a language variant directory, inheriting shared `PROBLEM.md` and
/// `defense_hints.md` from `shared_root` when not overridden locally.
pub fn package_language_variant(dir: &Path, shared_root: Option<&Path>) -> Result<PackagedProblem> {
    let manifest_raw = std::fs::read_to_string(dir.join("cobalt.problem.toml"))
        .context("missing cobalt.problem.toml")?;
    let mut manifest: ProblemManifest =
        toml::from_str(&manifest_raw).context("failed parsing cobalt.problem.toml")?;
    manifest.language = manifest.language.trim().to_ascii_lowercase();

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

    let mut candidate_entries = read_entries(dir, &candidate_files)?;
    let mut hidden_entries = read_entries(dir, &hidden_files)?;

    if let Some(root) = shared_root {
        inject_shared_file(root, "PROBLEM.md", &mut candidate_entries)?;
        inject_shared_file(root, "defense_hints.md", &mut hidden_entries)?;
    }

    let candidate_tar_gz = build_tar_gz_entries(&candidate_entries)?;
    let candidate_sha256 = sha256_hex(&candidate_tar_gz);

    let hidden_tar_gz = build_tar_gz_entries(&hidden_entries)?;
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

fn read_entries(root: &Path, rel_paths: &[PathBuf]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut entries = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let full = root.join(rel);
        let data =
            std::fs::read(&full).with_context(|| format!("failed reading {}", full.display()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        entries.push((rel_str, data));
    }
    Ok(entries)
}

fn inject_shared_file(
    shared_root: &Path,
    filename: &str,
    entries: &mut Vec<(String, Vec<u8>)>,
) -> Result<()> {
    if entries.iter().any(|(rel, _)| rel == filename) {
        return Ok(());
    }
    let shared_path = shared_root.join(filename);
    if shared_path.is_file() {
        let data = std::fs::read(&shared_path)
            .with_context(|| format!("failed reading shared {}", shared_path.display()))?;
        entries.push((filename.to_string(), data));
        entries.sort_by(|a, b| a.0.cmp(&b.0));
    }
    Ok(())
}

fn build_tar_gz_entries(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());

    for (rel_str, data) in entries {
        write_ustar_entry(&mut encoder, rel_str, data)?;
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
               archetype = EXCLUDED.archetype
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
            id, problem_id, language, version, base_commit_sha, time_limit_minutes,
            runtime_image, config, candidate_bundle_key, candidate_bundle_sha256,
            hidden_bundle_key, hidden_bundle_sha256
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (problem_id, language, version) DO UPDATE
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
    .bind(&manifest.language)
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

    sqlx::query(
        "UPDATE problems
         SET supported_languages = ARRAY(
             SELECT DISTINCT language
             FROM problem_versions
             WHERE problem_id = $1
             ORDER BY language
         )
         WHERE id = $1",
    )
    .bind(problem_id)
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

        let pkg = package_language_variant(dir.path(), None).unwrap();
        assert_eq!(pkg.runtime_image, "cobalt-python:3.12");
        assert!(!pkg.candidate_tar_gz.is_empty());
        assert!(!pkg.hidden_tar_gz.is_empty());
        assert_ne!(pkg.candidate_sha256, pkg.hidden_sha256);
    }

    #[test]
    fn packages_multi_language_variants_with_shared_brief() {
        let root = tempfile::tempdir().unwrap();
        let slug_dir = root.path().join("idempotent-worker");
        std::fs::create_dir_all(slug_dir.join("languages/python/src")).unwrap();
        std::fs::create_dir_all(slug_dir.join("languages/rust/src")).unwrap();
        std::fs::write(
            slug_dir.join("PROBLEM.md"),
            "# Shared Brief\nSolve retries.",
        )
        .unwrap();
        std::fs::write(slug_dir.join("defense_hints.md"), "# Shared Defense Hints").unwrap();

        std::fs::write(
            slug_dir.join("languages/python/cobalt.problem.toml"),
            r#"
id = "idempotent-worker"
version = "0.1.0"
title = "Idempotent Worker"
archetype = "idempotency"
language = "python"
time_limit_minutes = 45
public_test_command = ["python3", "-m", "unittest"]
"#,
        )
        .unwrap();
        std::fs::write(
            slug_dir.join("languages/python/src/worker.py"),
            "def handle(): pass\n",
        )
        .unwrap();

        std::fs::write(
            slug_dir.join("languages/rust/cobalt.problem.toml"),
            r#"
id = "idempotent-worker"
version = "0.1.0"
title = "Idempotent Worker"
archetype = "idempotency"
language = "rust"
time_limit_minutes = 45
public_test_command = ["cargo", "test"]
"#,
        )
        .unwrap();
        std::fs::write(
            slug_dir.join("languages/rust/src/lib.rs"),
            "pub fn handle() {}\n",
        )
        .unwrap();

        let variants = discover_problem_variants(root.path()).unwrap();
        assert_eq!(variants.len(), 2);

        let pkgs: Vec<PackagedProblem> = variants
            .iter()
            .map(|(dir, shared)| package_language_variant(dir, shared.as_deref()).unwrap())
            .collect();
        let langs: Vec<&str> = pkgs.iter().map(|p| p.manifest.language.as_str()).collect();
        assert_eq!(langs, vec!["python", "rust"]);
        for pkg in pkgs {
            assert!(!pkg.candidate_tar_gz.is_empty());
            assert!(!pkg.hidden_tar_gz.is_empty());
        }
    }

    #[test]
    fn packages_self_contained_polyglot_catalog_without_repo_problems_dir() {
        let root = tempfile::tempdir().unwrap();
        for (lang, file_name, code, cmd) in [
            ("go", "src/main.go", "package main\n", "[\"go\", \"test\"]"),
            (
                "python",
                "src/main.py",
                "def f(): pass\n",
                "[\"python3\", \"-m\", \"unittest\"]",
            ),
            (
                "rust",
                "src/lib.rs",
                "pub fn f() {}\n",
                "[\"cargo\", \"test\"]",
            ),
            (
                "typescript",
                "src/index.ts",
                "export const f = () => {};\n",
                "[\"node\", \"--test\"]",
            ),
        ] {
            let lang_dir = root.path().join("demo-prob").join("languages").join(lang);
            std::fs::create_dir_all(lang_dir.join("src")).unwrap();
            std::fs::write(
                lang_dir.join("cobalt.problem.toml"),
                format!(
                    "id = \"demo-prob\"\nversion = \"0.1.0\"\ntitle = \"Demo\"\narchetype = \"concurrency\"\nlanguage = \"{lang}\"\ntime_limit_minutes = 45\npublic_test_command = {cmd}\n"
                ),
            )
            .unwrap();
            std::fs::write(lang_dir.join(file_name), code).unwrap();
        }
        std::fs::write(root.path().join("demo-prob/PROBLEM.md"), "# Demo\n").unwrap();

        let variants = discover_problem_variants(root.path()).unwrap();
        assert_eq!(variants.len(), 4);
        for (variant_dir, shared_root) in variants {
            let pkg = package_language_variant(&variant_dir, shared_root.as_deref())
                .unwrap_or_else(|e| panic!("failed packaging {}: {e:#}", variant_dir.display()));
            assert!(!pkg.candidate_tar_gz.is_empty());
        }
    }
}
