//! Safe pure-Rust `.tar.gz` bundle verification and hydration into an
//! isolated per-session local workspace directory.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::ProblemWorkspace;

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
}
