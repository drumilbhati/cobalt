//! Recursive filesystem watcher for detecting external edits made by local
//! AI coding agents running inside the embedded PTY terminal.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

#[derive(Debug, Default, Clone)]
pub struct WorkspaceDiskChanges {
    pub changed_files: Vec<String>,
    pub tree_changed: bool,
}

pub struct WorkspaceWatcher {
    _watcher: RecommendedWatcher,
    changed_files: Arc<Mutex<HashSet<String>>>,
    tree_changed: Arc<AtomicBool>,
}

impl WorkspaceWatcher {
    pub fn start(root: &Path) -> Result<Self> {
        let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let changed_files: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let tree_changed = Arc::new(AtomicBool::new(false));

        let files_cb = changed_files.clone();
        let tree_cb = tree_changed.clone();
        let root_cb = canonical_root.clone();

        let mut watcher =
            notify::recommended_watcher(move |res: std::result::Result<Event, notify::Error>| {
                let Ok(event) = res else {
                    return;
                };
                let is_structural =
                    matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_));
                let is_modify = matches!(
                    event.kind,
                    EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                );
                if !is_modify {
                    return;
                }

                for path in event.paths {
                    let Some(rel) = relative_if_tracked(&root_cb, &path) else {
                        continue;
                    };
                    if is_structural {
                        tree_cb.store(true, Ordering::Relaxed);
                    }
                    if let Ok(mut set) = files_cb.lock() {
                        set.insert(rel);
                    }
                }
            })
            .context("failed creating workspace filesystem watcher")?;

        watcher
            .watch(&canonical_root, RecursiveMode::Recursive)
            .with_context(|| format!("failed watching workspace {}", canonical_root.display()))?;

        Ok(Self {
            _watcher: watcher,
            changed_files,
            tree_changed,
        })
    }

    pub fn drain_changes(&self) -> WorkspaceDiskChanges {
        let tree_changed = self.tree_changed.swap(false, Ordering::Relaxed);
        let mut files: Vec<String> = self
            .changed_files
            .lock()
            .map(|mut set| set.drain().collect())
            .unwrap_or_default();
        files.sort();
        WorkspaceDiskChanges {
            changed_files: files,
            tree_changed,
        }
    }
}

fn relative_if_tracked(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok().or_else(|| {
        let canonical = path.canonicalize().ok()?;
        canonical
            .strip_prefix(root)
            .ok()
            .map(PathBuf::from)
            .map(|_| path)
    });
    let rel_buf = match rel {
        Some(r) if r != path => r.to_path_buf(),
        _ => path
            .canonicalize()
            .ok()
            .and_then(|c| c.strip_prefix(root).ok().map(PathBuf::from))?,
    };
    if rel_buf.as_os_str().is_empty() {
        return None;
    }
    for comp in rel_buf.components() {
        if let Component::Normal(name) = comp {
            let s = name.to_string_lossy();
            if matches!(
                s.as_ref(),
                ".git"
                    | "target"
                    | "node_modules"
                    | "__pycache__"
                    | ".venv"
                    | "dist"
                    | "build"
                    | "Cargo.lock"
                    | ".DS_Store"
            ) || s.ends_with(".pyc")
            {
                return None;
            }
        }
    }
    Some(rel_buf.to_string_lossy().replace('\\', "/"))
}
