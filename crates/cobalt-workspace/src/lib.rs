//! Problem workspace management: loading `cobalt.problem.toml`, hydrating an
//! isolated git repository, capturing lightweight snapshots, generating unified
//! `.patch` diffs against the base commit, and executing local public tests.

pub mod bundle;
pub mod watcher;

pub use watcher::{WorkspaceDiskChanges, WorkspaceWatcher};

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use cobalt_protocol::{ProblemArchetype, ProblemManifest};
use sha2::{Digest, Sha256};

/// Result of running the problem's local public test command.
#[derive(Debug, Clone)]
pub struct LocalTestRun {
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

/// Active local problem workspace backed by a git repository.
#[derive(Debug, Clone)]
pub struct ProblemWorkspace {
    root: PathBuf,
    manifest: ProblemManifest,
    brief_markdown: String,
    base_commit: String,
}

impl ProblemWorkspace {
    /// Parses `cobalt.problem.toml` from `root` without initializing a git baseline.
    pub fn read_manifest(root: impl AsRef<Path>) -> Result<ProblemManifest> {
        let manifest_path = root.as_ref().join("cobalt.problem.toml");
        let manifest_raw = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed to read {}", manifest_path.display()))?;
        let mut manifest: ProblemManifest =
            toml::from_str(&manifest_raw).context("failed to parse cobalt.problem.toml")?;
        manifest.language = manifest.language.trim().to_ascii_lowercase();
        Ok(manifest)
    }

    /// Opens an existing problem directory, parses `cobalt.problem.toml` and
    /// `PROBLEM.md`, and initializes a local git baseline if none exists yet.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let manifest = Self::read_manifest(&root)?;

        let brief_path = root.join("PROBLEM.md");
        let brief_markdown = std::fs::read_to_string(&brief_path).unwrap_or_else(|_| {
            format!("# {}\n\nNo PROBLEM.md found in workspace.", manifest.title)
        });

        let base_commit = ensure_git_baseline(&root)?;

        Ok(Self {
            root,
            manifest,
            brief_markdown,
            base_commit,
        })
    }

    /// Initializes an empty workspace directory for interactive AI scaffolding
    /// before `cobalt.problem.toml` or `.git` exist yet.
    pub fn open_scaffolding(
        root: impl AsRef<Path>,
        topic_slug: &str,
        title: &str,
        archetype: ProblemArchetype,
        language: &str,
        time_limit_minutes: u32,
        scaffold_prompt_markdown: &str,
    ) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        if root.exists() {
            std::fs::remove_dir_all(&root)?;
        }
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join(".cobalt-scaffold.md"), scaffold_prompt_markdown)?;

        let normalized_lang = language.trim().to_ascii_lowercase();
        let manifest = ProblemManifest {
            id: topic_slug.to_string(),
            version: "0.1.0".to_string(),
            title: title.to_string(),
            archetype,
            language: normalized_lang.clone(),
            time_limit_minutes,
            public_test_command: default_public_test_command(&normalized_lang),
        };

        let brief_markdown = format!(
            "# {title}\n\n_Scaffolding starter repository in `{normalized_lang}`..._\n\nThis **Spec** pane will automatically display `PROBLEM.md` once it is generated."
        );

        Ok(Self {
            root,
            manifest,
            brief_markdown,
            base_commit: "scaffolding".to_string(),
        })
    }

    /// Finalizes AI scaffolding by removing `.cobalt-scaffold.md`, ensuring
    /// `cobalt.problem.toml` and `PROBLEM.md` exist, and committing the clean
    /// starter baseline in `.git`.
    pub fn finalize_scaffold(&mut self) -> Result<()> {
        let _ = std::fs::remove_file(self.root.join(".cobalt-scaffold.md"));

        let manifest_path = self.root.join("cobalt.problem.toml");
        if !manifest_path.exists() {
            let toml_text = toml::to_string_pretty(&self.manifest)
                .context("failed serializing fallback cobalt.problem.toml")?;
            std::fs::write(&manifest_path, toml_text)?;
        }

        self.manifest = Self::read_manifest(&self.root)?;
        let brief_path = self.root.join("PROBLEM.md");
        self.brief_markdown = std::fs::read_to_string(&brief_path).unwrap_or_else(|_| {
            format!(
                "# {}\n\nScaffolded in `{}`.",
                self.manifest.title, self.manifest.language
            )
        });
        if !brief_path.exists() {
            std::fs::write(&brief_path, &self.brief_markdown)?;
        }

        self.base_commit = ensure_git_baseline(&self.root)?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &ProblemManifest {
        &self.manifest
    }

    pub fn brief_markdown(&self) -> &str {
        &self.brief_markdown
    }

    /// Re-reads `PROBLEM.md` from disk and updates `brief_markdown` if it exists
    /// and differs from the cached copy.
    pub fn reload_brief_if_changed(&mut self) -> Option<String> {
        let brief_path = self.root.join("PROBLEM.md");
        let on_disk = std::fs::read_to_string(&brief_path).ok()?;
        if on_disk.trim().is_empty() || on_disk == self.brief_markdown {
            return None;
        }
        self.brief_markdown = on_disk.clone();
        Some(on_disk)
    }

    pub fn base_commit(&self) -> &str {
        &self.base_commit
    }

    /// Lists workspace source/test files relative to the workspace root
    /// (excluding `.git`).
    pub fn list_files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        collect_files(&self.root, &self.root, &mut files)?;
        files.sort();
        Ok(files)
    }

    fn resolve_safe_path(&self, rel_path: impl AsRef<Path>) -> Result<PathBuf> {
        let rel = rel_path.as_ref();
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            })
        {
            bail!("invalid workspace-relative path: {}", rel.display());
        }
        Ok(self.root.join(rel))
    }

    /// Reads a file relative to the workspace root.
    pub fn read_file(&self, rel_path: impl AsRef<Path>) -> Result<String> {
        let full = self.resolve_safe_path(rel_path)?;
        std::fs::read_to_string(&full).with_context(|| format!("failed to read {}", full.display()))
    }

    /// Writes a file relative to the workspace root, creating parent directories as needed.
    pub fn write_file(&self, rel_path: impl AsRef<Path>, content: &str) -> Result<()> {
        let full = self.resolve_safe_path(rel_path)?;
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full, content)
            .with_context(|| format!("failed to write {}", full.display()))
    }

    /// Captures a lightweight git tree object hash (`git write-tree` on a temp
    /// index or working tree snapshot) without mutating HEAD.
    pub fn capture_tree_snapshot(&self) -> Result<String> {
        // Stage all tracked/untracked workspace files into a temporary index
        // so we never clobber the candidate's real git staging area.
        let temp_index = self.root.join(".git").join("cobalt-snapshot.index");
        let _ = std::fs::remove_file(&temp_index);

        let add = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_INDEX_FILE", &temp_index)
            .args(["add", "-A"])
            .output()
            .context("failed to execute git add for snapshot")?;

        if !add.status.success() {
            bail!(
                "git add snapshot failed: {}",
                String::from_utf8_lossy(&add.stderr)
            );
        }

        let tree = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_INDEX_FILE", &temp_index)
            .args(["write-tree"])
            .output()
            .context("failed to execute git write-tree")?;

        let _ = std::fs::remove_file(&temp_index);

        if !tree.status.success() {
            bail!(
                "git write-tree failed: {}",
                String::from_utf8_lossy(&tree.stderr)
            );
        }

        Ok(String::from_utf8_lossy(&tree.stdout).trim().to_string())
    }

    /// Generates a unified diff (`.patch`) from `base_commit` to the current
    /// working tree (including untracked files via temporary index).
    pub fn generate_unified_patch(&self) -> Result<String> {
        if !self.root.join(".git").exists() || self.base_commit == "scaffolding" {
            return Ok(String::new());
        }
        let temp_index = self.root.join(".git").join("cobalt-patch.index");
        let _ = std::fs::remove_file(&temp_index);

        let add = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_INDEX_FILE", &temp_index)
            .args(["add", "-A"])
            .output()
            .context("failed to stage files for patch generation")?;

        if !add.status.success() {
            bail!(
                "git add for patch failed: {}",
                String::from_utf8_lossy(&add.stderr)
            );
        }

        let diff = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_INDEX_FILE", &temp_index)
            .args(["diff", "--cached", &self.base_commit])
            .output()
            .context("failed to execute git diff")?;

        let _ = std::fs::remove_file(&temp_index);

        if !diff.status.success() {
            bail!("git diff failed: {}", String::from_utf8_lossy(&diff.stderr));
        }

        Ok(String::from_utf8_lossy(&diff.stdout).into_owned())
    }

    /// Computes SHA-256 hex digest of a generated patch string.
    pub fn patch_sha256(patch: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(patch.as_bytes());
        hex::encode(hasher.finalize())
    }

    /// Runs the configured local public test command asynchronously.
    /// Local test runs are strictly for candidate convenience, never trusted for scoring.
    pub async fn run_public_tests(&self) -> Result<LocalTestRun> {
        let (program, args) = self
            .manifest
            .public_test_command
            .split_first()
            .context("public_test_command is empty")?;

        let start = Instant::now();
        let output = tokio::process::Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .output()
            .await
            .with_context(|| format!("failed to launch public test command `{program}`"))?;

        Ok(LocalTestRun {
            passed: output.status.success(),
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            duration_ms: start.elapsed().as_millis() as u64,
        })
    }
}

pub(crate) fn ensure_git_baseline(root: &Path) -> Result<String> {
    if !root.join(".git").exists() {
        run_git(root, &["init"])?;
        write_workspace_git_excludes(root)?;
        run_git(root, &["config", "user.name", "Cobalt Workspace"])?;
        run_git(root, &["config", "user.email", "workspace@cobalt.local"])?;
        run_git(root, &["add", "-A"])?;
        run_git(root, &["commit", "-m", "cobalt: base problem snapshot"])?;
    } else {
        write_workspace_git_excludes(root)?;
    }
    let head = run_git(root, &["rev-parse", "HEAD"])?;
    Ok(head.trim().to_string())
}

fn write_workspace_git_excludes(root: &Path) -> Result<()> {
    let exclude_path = root.join(".git").join("info").join("exclude");
    if let Some(parent) = exclude_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let rules = "\
target/
Cargo.lock
node_modules/
__pycache__/
*.pyc
.venv/
dist/
build/
.DS_Store
";
    std::fs::write(exclude_path, rules)?;
    Ok(())
}

fn run_git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {:?}", args))?;
    if !out.status.success() {
        bail!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn default_public_test_command(language: &str) -> Vec<String> {
    match language.trim().to_ascii_lowercase().as_str() {
        "rust" => vec!["cargo".into(), "test".into()],
        "python" => vec!["pytest".into(), "-q".into()],
        "go" => vec!["go".into(), "test".into(), "./...".into()],
        "typescript" | "javascript" => vec!["npm".into(), "test".into()],
        "cpp" | "c" => vec![
            "sh".into(),
            "-c".into(),
            "cmake -B build && cmake --build build && ctest --test-dir build --output-on-failure"
                .into(),
        ],
        "java" => vec!["mvn".into(), "test".into()],
        "csharp" => vec!["dotnet".into(), "test".into()],
        "kotlin" => vec!["gradle".into(), "test".into()],
        "swift" => vec!["swift".into(), "test".into()],
        "ruby" => vec!["bundle".into(), "exec".into(), "rspec".into()],
        "php" => vec!["./vendor/bin/phpunit".into()],
        _ => vec![
            "echo".into(),
            "configure public_test_command in cobalt.problem.toml".into(),
        ],
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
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
            collect_files(root, &path, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_path_buf());
        }
    }
    Ok(())
}

/// Copies a starter problem directory into `dst`, skipping `.git` and build artifacts.
pub fn copy_template_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(
            name,
            ".git" | "target" | "node_modules" | "__pycache__" | ".venv" | "dist" | "build"
        ) {
            continue;
        }
        let target = dst.join(name);
        if path.is_dir() {
            copy_template_dir(&path, &target)?;
        } else if path.is_file() {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_sample_problem(dir: &Path) {
        std::fs::write(
            dir.join("cobalt.problem.toml"),
            r#"
id = "sample-race"
version = "1.0.0"
title = "Sample Concurrency Fix"
archetype = "concurrency"
language = "rust"
time_limit_minutes = 45
public_test_command = ["echo", "ok"]
"#,
        )
        .unwrap();
        std::fs::write(dir.join("PROBLEM.md"), "# Sample Problem\nFix the race.").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n").unwrap();
    }

    #[test]
    fn opens_snapshots_and_generates_patch() {
        let dir = tempdir().unwrap();
        write_sample_problem(dir.path());

        let ws = ProblemWorkspace::open(dir.path()).unwrap();
        assert_eq!(ws.manifest().id, "sample-race");
        let snap1 = ws.capture_tree_snapshot().unwrap();

        ws.write_file("src/lib.rs", "pub fn value() -> i32 { 42 }\n")
            .unwrap();
        ws.write_file("Cargo.lock", "lockfile\n").unwrap();
        ws.write_file("target/.rustc_info.json", "{}\n").unwrap();
        assert!(ws.write_file("../escape.txt", "nope").is_err());
        let snap2 = ws.capture_tree_snapshot().unwrap();
        assert_ne!(snap1, snap2);

        let patch = ws.generate_unified_patch().unwrap();
        assert!(patch.contains("-pub fn value() -> i32 { 1 }"));
        assert!(patch.contains("+pub fn value() -> i32 { 42 }"));
        assert!(!patch.contains("Cargo.lock"));
        assert!(!patch.contains(".rustc_info.json"));
    }
}
