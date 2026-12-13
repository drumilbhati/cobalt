//! Workspace-scoped LSP server lifecycle manager.
//!
//! Spawns and caches one LSP server per `(workspace_id, server_family)` on demand,
//! handles `didOpen` / `didChange` / `didClose`, and degrades gracefully when a
//! language server binary is not installed locally.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use lsp_types::{CompletionItem, Diagnostic, Hover, LocationLink, Position};
use tracing::warn;

use crate::catalog::{language_spec_for_path, missing_server_hint, resolve_server_command};
use crate::client::LspServerClient;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspServerStatus {
    Ready { server_name: String },
    Starting { server_name: String },
    NotInstalled { server_family: String, hint: String },
    Unsupported,
    Error(String),
}

impl LspServerStatus {
    pub fn short_label(&self) -> String {
        match self {
            Self::Ready { server_name } => format!("LSP: {server_name}"),
            Self::Starting { server_name } => format!("LSP: {server_name} (starting)"),
            Self::NotInstalled { server_family, .. } => format!("LSP: {server_family} not found"),
            Self::Unsupported => "LSP: off".to_string(),
            Self::Error(msg) => {
                let snippet: String = msg.chars().take(48).collect();
                format!("LSP error: {snippet}")
            }
        }
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct ServerKey {
    workspace_id: String,
    server_family: String,
}

#[derive(Clone)]
enum ServerEntry {
    Starting { server_name: String },
    Ready(Arc<LspServerClient>),
    NotInstalled { server_family: String, hint: String },
    Failed(String),
}

struct OpenDocState {
    version: i32,
    text: String,
    synced_with_server: bool,
}

#[derive(Default)]
struct ManagerInner {
    workspaces: HashMap<String, PathBuf>,
    servers: HashMap<ServerKey, ServerEntry>,
    docs: HashMap<(String, String), OpenDocState>,
    missing_cache: HashSet<String>,
}

/// Thread-safe LSP orchestrator shared across open IDE workspaces.
#[derive(Clone, Default)]
pub struct LspManager {
    inner: Arc<Mutex<ManagerInner>>,
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_workspace(&self, workspace_id: impl Into<String>, root: impl AsRef<Path>) {
        self.inner
            .lock()
            .unwrap()
            .workspaces
            .insert(workspace_id.into(), root.as_ref().to_path_buf());
    }

    /// Registers a document and lazily kicks off LSP server initialization in the background.
    pub fn open_document(
        &self,
        workspace_id: &str,
        rel_path: &str,
        text: String,
    ) -> LspServerStatus {
        let Some(spec) = language_spec_for_path(Path::new(rel_path)) else {
            return LspServerStatus::Unsupported;
        };

        let key = ServerKey {
            workspace_id: workspace_id.to_string(),
            server_family: spec.server_family.to_string(),
        };

        let (workspace_root, existing_entry) = {
            let mut inner = self.inner.lock().unwrap();
            inner.docs.insert(
                (workspace_id.to_string(), rel_path.to_string()),
                OpenDocState {
                    version: 1,
                    text: text.clone(),
                    synced_with_server: false,
                },
            );
            let root = inner.workspaces.get(workspace_id).cloned();
            let entry = inner.servers.get(&key).cloned();
            (root, entry)
        };

        let Some(root) = workspace_root else {
            return LspServerStatus::Error("Workspace root not registered".to_string());
        };

        match existing_entry {
            Some(ServerEntry::Ready(client)) => {
                let full_path = root.join(rel_path);
                let client_clone = client.clone();
                let lang_id = spec.language_id.to_string();
                let manager = self.clone();
                let ws_id = workspace_id.to_string();
                let rel = rel_path.to_string();
                tokio::spawn(async move {
                    if client_clone
                        .did_open(&full_path, &lang_id, 1, text)
                        .await
                        .is_ok()
                    {
                        if let Some(doc) = manager.inner.lock().unwrap().docs.get_mut(&(ws_id, rel))
                        {
                            doc.synced_with_server = true;
                        }
                    }
                });
                LspServerStatus::Ready {
                    server_name: client.server_name().to_string(),
                }
            }
            Some(ServerEntry::Starting { server_name }) => {
                LspServerStatus::Starting { server_name }
            }
            Some(ServerEntry::NotInstalled {
                server_family,
                hint,
            }) => LspServerStatus::NotInstalled {
                server_family,
                hint,
            },
            Some(ServerEntry::Failed(err)) => LspServerStatus::Error(err),
            None => self.spawn_server_for_key(key, root, spec.server_family),
        }
    }

    fn spawn_server_for_key(
        &self,
        key: ServerKey,
        root: PathBuf,
        server_family: &str,
    ) -> LspServerStatus {
        let Some(cmd) = resolve_server_command(&language_spec_for_family(server_family).unwrap_or(
            crate::catalog::LanguageSpec {
                language_id: "text",
                server_family: "text",
                candidates: &[],
            },
        )) else {
            self.inner
                .lock()
                .unwrap()
                .missing_cache
                .insert(server_family.to_string());
            return LspServerStatus::NotInstalled {
                server_family: server_family.to_string(),
                hint: missing_server_hint(server_family).to_string(),
            };
        };

        let server_name = cmd.display_name.clone();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.servers.insert(
                key.clone(),
                ServerEntry::Starting {
                    server_name: server_name.clone(),
                },
            );
        }

        let manager = self.clone();
        tokio::spawn(async move {
            match LspServerClient::spawn_and_initialize(
                &cmd.program,
                &cmd.args,
                &server_name,
                &root,
            )
            .await
            {
                Ok(client) => {
                    let client = Arc::new(client);
                    let docs_to_sync: Vec<(String, String, i32, String)> = {
                        let mut inner = manager.inner.lock().unwrap();
                        inner
                            .servers
                            .insert(key.clone(), ServerEntry::Ready(client.clone()));
                        let mut pending = Vec::new();
                        for ((ws_id, rel_path), doc) in inner.docs.iter_mut() {
                            if ws_id == &key.workspace_id {
                                if let Some(spec) = language_spec_for_path(Path::new(rel_path)) {
                                    if spec.server_family == key.server_family
                                        && !doc.synced_with_server
                                    {
                                        doc.synced_with_server = true;
                                        pending.push((
                                            rel_path.clone(),
                                            spec.language_id.to_string(),
                                            doc.version,
                                            doc.text.clone(),
                                        ));
                                    }
                                }
                            }
                        }
                        pending
                    };

                    for (rel_path, lang_id, version, text) in docs_to_sync {
                        let full = root.join(rel_path);
                        let _ = client.did_open(&full, &lang_id, version, text).await;
                    }
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    warn!(server = %server_name, error = %msg, "LSP server initialization failed");
                    let entry = if msg.contains("Unknown binary")
                        || msg.contains("is not installed for the toolchain")
                    {
                        ServerEntry::NotInstalled {
                            server_family: key.server_family.clone(),
                            hint: missing_server_hint(&key.server_family).to_string(),
                        }
                    } else {
                        ServerEntry::Failed(msg)
                    };
                    manager.inner.lock().unwrap().servers.insert(key, entry);
                }
            }
        });

        LspServerStatus::Starting {
            server_name: cmd.display_name,
        }
    }

    pub async fn change_document(&self, workspace_id: &str, rel_path: &str, text: String) {
        let Some(spec) = language_spec_for_path(Path::new(rel_path)) else {
            return;
        };

        let (client_opt, full_path_opt, version, already_synced) = {
            let mut inner = self.inner.lock().unwrap();
            let root = inner.workspaces.get(workspace_id).cloned();
            let key = ServerKey {
                workspace_id: workspace_id.to_string(),
                server_family: spec.server_family.to_string(),
            };
            let client = match inner.servers.get(&key) {
                Some(ServerEntry::Ready(c)) => Some(c.clone()),
                _ => None,
            };
            let doc = inner
                .docs
                .entry((workspace_id.to_string(), rel_path.to_string()))
                .or_insert_with(|| OpenDocState {
                    version: 0,
                    text: String::new(),
                    synced_with_server: false,
                });
            doc.version += 1;
            doc.text = text.clone();
            let synced = doc.synced_with_server;
            if client.is_some() && !synced {
                doc.synced_with_server = true;
            }
            (client, root.map(|r| r.join(rel_path)), doc.version, synced)
        };

        if let (Some(client), Some(full_path)) = (client_opt, full_path_opt) {
            if already_synced {
                let _ = client.did_change(&full_path, version, text).await;
            } else {
                let _ = client
                    .did_open(&full_path, spec.language_id, version, text)
                    .await;
            }
        }
    }

    pub async fn close_document(&self, workspace_id: &str, rel_path: &str) {
        let Some(spec) = language_spec_for_path(Path::new(rel_path)) else {
            return;
        };
        let (client_opt, full_path_opt) = {
            let mut inner = self.inner.lock().unwrap();
            inner
                .docs
                .remove(&(workspace_id.to_string(), rel_path.to_string()));
            let root = inner.workspaces.get(workspace_id).cloned();
            let key = ServerKey {
                workspace_id: workspace_id.to_string(),
                server_family: spec.server_family.to_string(),
            };
            let client = match inner.servers.get(&key) {
                Some(ServerEntry::Ready(c)) => Some(c.clone()),
                _ => None,
            };
            (client, root.map(|r| r.join(rel_path)))
        };

        if let (Some(client), Some(full_path)) = (client_opt, full_path_opt) {
            let _ = client.did_close(&full_path).await;
        }
    }

    pub fn status_for_file(&self, workspace_id: &str, rel_path: &str) -> LspServerStatus {
        let Some(spec) = language_spec_for_path(Path::new(rel_path)) else {
            return LspServerStatus::Unsupported;
        };
        let inner = self.inner.lock().unwrap();
        let key = ServerKey {
            workspace_id: workspace_id.to_string(),
            server_family: spec.server_family.to_string(),
        };
        match inner.servers.get(&key) {
            Some(ServerEntry::Ready(c)) => LspServerStatus::Ready {
                server_name: c.server_name().to_string(),
            },
            Some(ServerEntry::Starting { server_name }) => LspServerStatus::Starting {
                server_name: server_name.clone(),
            },
            Some(ServerEntry::NotInstalled {
                server_family,
                hint,
            }) => LspServerStatus::NotInstalled {
                server_family: server_family.clone(),
                hint: hint.clone(),
            },
            Some(ServerEntry::Failed(err)) => LspServerStatus::Error(err.clone()),
            None => LspServerStatus::NotInstalled {
                server_family: spec.server_family.to_string(),
                hint: missing_server_hint(spec.server_family).to_string(),
            },
        }
    }

    pub async fn completions(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: Position,
        text: Option<String>,
        trigger_character: Option<String>,
    ) -> Result<Vec<CompletionItem>> {
        if let Some(latest_text) = text {
            let needs_sync = {
                let inner = self.inner.lock().unwrap();
                inner
                    .docs
                    .get(&(workspace_id.to_string(), rel_path.to_string()))
                    .map(|doc| doc.text != latest_text || !doc.synced_with_server)
                    .unwrap_or(true)
            };
            if needs_sync {
                self.change_document(workspace_id, rel_path, latest_text)
                    .await;
            }
        }
        let Some((client, full_path)) = self.ready_client_and_path(workspace_id, rel_path) else {
            return Ok(Vec::new());
        };
        client
            .completion(&full_path, position, trigger_character)
            .await
    }

    pub async fn hover(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: Position,
    ) -> Result<Option<Hover>> {
        let Some((client, full_path)) = self.ready_client_and_path(workspace_id, rel_path) else {
            return Ok(None);
        };
        client.hover(&full_path, position).await
    }

    pub async fn definition(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: Position,
    ) -> Result<Vec<LocationLink>> {
        let Some((client, full_path)) = self.ready_client_and_path(workspace_id, rel_path) else {
            return Ok(Vec::new());
        };
        client.definition(&full_path, position).await
    }

    pub fn diagnostics(&self, workspace_id: &str, rel_path: &str) -> Vec<Diagnostic> {
        let Some((client, full_path)) = self.ready_client_and_path(workspace_id, rel_path) else {
            return Vec::new();
        };
        client.diagnostics_for(&full_path)
    }

    fn ready_client_and_path(
        &self,
        workspace_id: &str,
        rel_path: &str,
    ) -> Option<(Arc<LspServerClient>, PathBuf)> {
        let spec = language_spec_for_path(Path::new(rel_path))?;
        let inner = self.inner.lock().unwrap();
        let root = inner.workspaces.get(workspace_id)?;
        let key = ServerKey {
            workspace_id: workspace_id.to_string(),
            server_family: spec.server_family.to_string(),
        };
        match inner.servers.get(&key) {
            Some(ServerEntry::Ready(client)) => Some((client.clone(), root.join(rel_path))),
            _ => None,
        }
    }
}

fn language_spec_for_family(family: &str) -> Option<crate::catalog::LanguageSpec> {
    let sample = match family {
        "rust" => "a.rs",
        "python" => "a.py",
        "go" => "a.go",
        "typescript" => "a.ts",
        "cpp" => "a.cpp",
        "java" => "a.java",
        "csharp" => "a.cs",
        "kotlin" => "a.kt",
        "swift" => "a.swift",
        "ruby" => "a.rb",
        "php" => "a.php",
        "yaml" => "a.yaml",
        "bash" => "a.sh",
        "zig" => "a.zig",
        _ => return None,
    };
    language_spec_for_path(Path::new(sample))
}
