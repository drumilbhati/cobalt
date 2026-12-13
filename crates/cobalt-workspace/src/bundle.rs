//! Safe pure-Rust `.tar.gz` bundle verification and hydration into an
//! isolated per-session local workspace directory.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{ensure_git_baseline, ProblemWorkspace};

/// Returns `$HOME/.cobalt/workspaces` (or temp fallback).
pub fn default_workspace_cache_root() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".cobalt").join("workspaces")
}

/// Verifies `bundle_bytes` SHA-256, unpacks it safely into
/// `<cache_root>/<session_id>/`, initializes a clean git baseline, and opens
/// the hydrated `ProblemWorkspace`.
pub fn hydrate_from_tar_gz(
    session_id: Uuid,
    bundle_bytes: &[u8],
    expected_sha256: &str,
    cache_root: &Path,
) -> Result<ProblemWorkspace> {
    let actual_sha = hex::encode(Sha256::digest(bundle_bytes));
    if !actual_sha.eq_ignore_ascii_case(expected_sha256.trim()) {
        bail!("bundle SHA-256 mismatch: expected {expected_sha256}, got {actual_sha}");
    }

    let dest = cache_root.join(session_id.to_string());
    if dest.exists() {
        std::fs::remove_dir_all(&dest)
            .with_context(|| format!("failed clearing existing workspace {}", dest.display()))?;
    }
    std::fs::create_dir_all(&dest)
        .with_context(|| format!("failed creating workspace dir {}", dest.display()))?;

    unpack_tar_gz(bundle_bytes, &dest)?;
    ProblemWorkspace::open(&dest)
}

/// Hydrates an archived starter + solution workspace cleanly so `git diff`
/// compares the saved solution against the exact starter baseline commit.
pub fn hydrate_solution_archive(
    workspace_id: Uuid,
    starter_bytes: &[u8],
    starter_sha256: &str,
    solution_bytes: &[u8],
    solution_sha256: &str,
    cache_root: &Path,
) -> Result<ProblemWorkspace> {
    let actual_starter = hex::encode(Sha256::digest(starter_bytes));
    if !actual_starter.eq_ignore_ascii_case(starter_sha256.trim()) {
        bail!("starter bundle SHA-256 mismatch: expected {starter_sha256}, got {actual_starter}");
    }
    let actual_solution = hex::encode(Sha256::digest(solution_bytes));
    if !actual_solution.eq_ignore_ascii_case(solution_sha256.trim()) {
        bail!(
            "solution bundle SHA-256 mismatch: expected {solution_sha256}, got {actual_solution}"
        );
    }

    let dest = cache_root.join(workspace_id.to_string());
    if dest.exists() {
        std::fs::remove_dir_all(&dest)
            .with_context(|| format!("failed clearing existing workspace {}", dest.display()))?;
    }
    std::fs::create_dir_all(&dest)?;

    unpack_tar_gz(starter_bytes, &dest)?;
    let _base_commit = ensure_git_baseline(&dest)?;
    unpack_tar_gz(solution_bytes, &dest)?;
    ProblemWorkspace::open(&dest)
}

/// Packages all non-ignored files in `root` into a deterministic POSIX USTAR `.tar.gz`
/// archive and returns `(tar_gz_bytes, sha256_hex)`.
pub fn pack_dir_to_tar_gz(root: &Path) -> Result<(Vec<u8>, String)> {
    let mut rel_paths = Vec::new();
    collect_packable_files(root, root, &mut rel_paths)?;
    rel_paths.sort();

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    for rel in rel_paths {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let data = std::fs::read(root.join(&rel))
            .with_context(|| format!("failed reading {} while packing archive", rel.display()))?;
        write_ustar_entry(&mut encoder, &rel_str, &data)?;
    }
    encoder.write_all(&[0u8; 1024])?;
    let bytes = encoder.finish()?;
    let sha = hex::encode(Sha256::digest(&bytes));
    Ok((bytes, sha))
}

fn collect_packable_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(
            name,
            ".git"
                | "target"
                | "node_modules"
                | "__pycache__"
                | ".venv"
                | "dist"
                | "build"
                | ".DS_Store"
                | "Cargo.lock"
                | ".cobalt-scaffold.md"
        ) || name.ends_with(".pyc")
        {
            continue;
        }
        if path.is_dir() {
            collect_packable_files(root, &path, out)?;
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
        }
    }
    Ok(())
}

fn write_ustar_entry(out: &mut impl Write, rel_path: &str, data: &[u8]) -> Result<()> {
    let (name, prefix) = if rel_path.len() <= 100 {
        (rel_path, "")
    } else if let Some((p, n)) = rel_path.rsplit_once('/') {
        if p.len() <= 155 && n.len() <= 100 {
            (n, p)
        } else {
            bail!("path exceeds POSIX USTAR length limit: {rel_path}");
        }
    } else {
        bail!("path exceeds POSIX USTAR length limit: {rel_path}");
    };

    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal(&mut header[100..108], 0o644, 7);
    write_octal(&mut header[108..116], 0, 7);
    write_octal(&mut header[116..124], 0, 7);
    write_octal(&mut header[124..136], data.len() as u64, 11);
    write_octal(&mut header[136..148], 0, 11);
    header[148..156].fill(b' ');
    header[156] = b'0';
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
        out.write_all(&vec![0u8; 512 - rem])?;
    }
    Ok(())
}

fn write_octal(buf: &mut [u8], value: u64, digits: usize) {
    let formatted = format!("{value:0digits$o}");
    let bytes = formatted.as_bytes();
    let copy_len = bytes.len().min(buf.len().saturating_sub(1));
    buf[..copy_len].copy_from_slice(&bytes[..copy_len]);
    buf[copy_len] = 0;
}

/// Pure-Rust POSIX USTAR `.tar.gz` unpacker with strict path-traversal checks.
pub fn unpack_tar_gz(bytes: &[u8], dest_dir: &Path) -> Result<()> {
    let mut decoder = GzDecoder::new(bytes);
    let mut tar_bytes = Vec::new();
    decoder
        .read_to_end(&mut tar_bytes)
        .context("failed decompressing gzip bundle")?;

    let mut offset = 0usize;
    while offset + 512 <= tar_bytes.len() {
        let header = &tar_bytes[offset..offset + 512];
        offset += 512;

        if header.iter().all(|&b| b == 0) {
            break;
        }

        let name = read_cstr(&header[0..100]);
        let prefix = read_cstr(&header[345..500]);
        let full_rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };

        let size = parse_octal(&header[124..136])?;
        let typeflag = header[156];

        let padded_size = size.div_ceil(512) * 512;
        if offset + padded_size > tar_bytes.len() {
            bail!("truncated tar entry for `{full_rel}`");
        }
        let content = &tar_bytes[offset..offset + size];
        offset += padded_size;

        let rel_path = sanitize_relative_path(&full_rel)?;
        match typeflag {
            b'0' | 0 => {
                let target = dest_dir.join(&rel_path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target, content)
                    .with_context(|| format!("failed writing {}", target.display()))?;
            }
            b'5' => {
                std::fs::create_dir_all(dest_dir.join(&rel_path))?;
            }
            // Ignore PAX extended headers if any, reject symlinks/hardlinks.
            b'x' | b'g' => {}
            b'1' | b'2' => bail!("symlinks/hardlinks are not permitted in problem bundles"),
            _ => {}
        }
    }

    Ok(())
}

fn sanitize_relative_path(raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim_start_matches("./");
    let path = Path::new(trimmed);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("unsafe path inside problem bundle: `{raw}`");
            }
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("empty path inside problem bundle");
    }
    Ok(clean)
}

fn read_cstr(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn parse_octal(slice: &[u8]) -> Result<usize> {
    let s = read_cstr(slice);
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    usize::from_str_radix(trimmed, 8).with_context(|| format!("invalid octal tar size `{trimmed}`"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;
    use tempfile::tempdir;

    fn make_single_file_tar_gz(path: &str, data: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        let mut hdr = [0u8; 512];
        hdr[..path.len()].copy_from_slice(path.as_bytes());
        hdr[100..108].copy_from_slice(b"0000644\0");
        let sz = format!("{:011o}\0", data.len());
        hdr[124..136].copy_from_slice(sz.as_bytes());
        hdr[148..156].fill(b' ');
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let sum: u32 = hdr.iter().map(|&b| b as u32).sum();
        hdr[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        enc.write_all(&hdr).unwrap();
        enc.write_all(data).unwrap();
        let rem = data.len() % 512;
        if rem != 0 {
            enc.write_all(&vec![0u8; 512 - rem]).unwrap();
        }
        enc.write_all(&[0u8; 1024]).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn unpacks_valid_bundle_and_rejects_traversal_and_bad_sha() {
        let dir = tempdir().unwrap();
        let bytes = make_single_file_tar_gz("src/main.py", b"print('ok')\n");
        unpack_tar_gz(&bytes, dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/main.py")).unwrap(),
            "print('ok')\n"
        );

        let evil = make_single_file_tar_gz("../evil.txt", b"boom");
        assert!(unpack_tar_gz(&evil, dir.path()).is_err());

        assert!(hydrate_from_tar_gz(Uuid::new_v4(), &bytes, "0000", dir.path()).is_err());
    }

    #[test]
    fn packs_and_hydrates_starter_plus_solution_archive_with_diff() {
        let src = tempdir().unwrap();
        let mut ws = ProblemWorkspace::open_scaffolding(
            src.path(),
            "test-topic",
            "Test Topic",
            crate::ProblemArchetype::Concurrency,
            "rust",
            45,
            "# Scaffold",
        )
        .unwrap();
        ws.write_file("PROBLEM.md", "# Test Topic\nSolve me.")
            .unwrap();
        ws.write_file("src/lib.rs", "pub fn ans() -> i32 { 0 }\n")
            .unwrap();
        ws.finalize_scaffold().unwrap();

        let (starter_bytes, starter_sha) = pack_dir_to_tar_gz(src.path()).unwrap();

        ws.write_file("src/lib.rs", "pub fn ans() -> i32 { 42 }\n")
            .unwrap();
        let (solution_bytes, solution_sha) = pack_dir_to_tar_gz(src.path()).unwrap();

        let dst_cache = tempdir().unwrap();
        let reopened = hydrate_solution_archive(
            Uuid::new_v4(),
            &starter_bytes,
            &starter_sha,
            &solution_bytes,
            &solution_sha,
            dst_cache.path(),
        )
        .unwrap();

        let patch = reopened.generate_unified_patch().unwrap();
        assert!(patch.contains("-pub fn ans() -> i32 { 0 }"));
        assert!(patch.contains("+pub fn ans() -> i32 { 42 }"));
    }
}
