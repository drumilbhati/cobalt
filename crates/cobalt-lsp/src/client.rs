//! Async Language Server Protocol (LSP) JSON-RPC 2.0 client communicating over
//! `stdin`/`stdout` with `Content-Length` framing.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use lsp_types::{
    ClientCapabilities, CompletionClientCapabilities, CompletionContext, CompletionItem,
    CompletionItemCapability, CompletionParams, CompletionResponse, CompletionTriggerKind,
    Diagnostic, DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    GotoCapability, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverClientCapabilities,
    HoverParams, InitializeParams, InitializedParams, Location, LocationLink, MarkupKind, Position,
    PublishDiagnosticsClientCapabilities, PublishDiagnosticsParams, Range,
    TextDocumentClientCapabilities, TextDocumentContentChangeEvent, TextDocumentIdentifier,
    TextDocumentItem, TextDocumentPositionParams, Uri, VersionedTextDocumentIdentifier,
    WorkspaceFolder,
};
use serde_json::{json, Value};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tracing::{debug, warn};
use url::Url;

type PendingMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>;
type DiagnosticsMap = Arc<Mutex<HashMap<String, Vec<Diagnostic>>>>;

/// Live async connection to one spawned LSP child process.
pub struct LspServerClient {
    server_name: String,
    stdin: Arc<AsyncMutex<ChildStdin>>,
    next_id: AtomicI64,
    pending: PendingMap,
    diagnostics: DiagnosticsMap,
    _child: Arc<Mutex<Child>>,
    _reader_task: tokio::task::JoinHandle<()>,
}

impl LspServerClient {
    /// Spawns `program` with `args`, performs the LSP `initialize` + `initialized`
    /// handshake for `workspace_root`, and returns a ready client.
    pub async fn spawn_and_initialize(
        program: &Path,
        args: &[String],
        server_name: impl Into<String>,
        workspace_root: &Path,
    ) -> Result<Self> {
        let server_name = server_name.into();
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(augmented_path) = augmented_lsp_path() {
            cmd.env("PATH", augmented_path);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed spawning LSP server `{}`", program.display()))?;

        let stdin = Arc::new(AsyncMutex::new(
            child.stdin.take().context("missing LSP stdin pipe")?,
        ));
        let stdout = child.stdout.take().context("missing LSP stdout pipe")?;
        let stderr = child.stderr.take();

        let stderr_lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        if let Some(stderr_pipe) = stderr {
            let captured = stderr_lines.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr_pipe);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    let trimmed = line.trim().to_string();
                    if !trimmed.is_empty() {
                        let mut guard = captured.lock().unwrap();
                        if guard.len() >= 12 {
                            guard.remove(0);
                        }
                        guard.push(trimmed);
                    }
                    line.clear();
                }
            });
        }

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: DiagnosticsMap = Arc::new(Mutex::new(HashMap::new()));

        let pending_reader = pending.clone();
        let diagnostics_reader = diagnostics.clone();
        let server_label = server_name.clone();
        let stdin_for_replies = stdin.clone();
        let workspace_uri = path_to_uri(workspace_root).ok();
        let stderr_on_close = stderr_lines.clone();

        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(msg)) = read_lsp_frame(&mut reader).await {
                dispatch_incoming_message(
                    &server_label,
                    msg,
                    &pending_reader,
                    &diagnostics_reader,
                    &stdin_for_replies,
                    workspace_uri.as_ref(),
                );
            }
            // Brief yield so stderr collector flushes any final line before we read it.
            tokio::time::sleep(Duration::from_millis(25)).await;
            let stderr_tail = stderr_on_close.lock().unwrap().join(" | ");
            let close_reason = if stderr_tail.is_empty() {
                "LSP server closed stdout unexpectedly".to_string()
            } else {
                stderr_tail
            };
            // Fail any inflight callers when stdout closes.
            let mut map = pending_reader.lock().unwrap();
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(anyhow!("{close_reason}")));
            }
        });

        let client = Self {
            server_name,
            stdin,
            next_id: AtomicI64::new(1),
            pending,
            diagnostics,
            _child: Arc::new(Mutex::new(child)),
            _reader_task: reader_task,
        };

        if let Err(err) = client.initialize(workspace_root).await {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let stderr_tail = stderr_lines.lock().unwrap().join(" | ");
            if stderr_tail.is_empty() {
                return Err(err);
            }
            return Err(anyhow!("{err}: {stderr_tail}"));
        }
        Ok(client)
    }

    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    async fn initialize(&self, workspace_root: &Path) -> Result<()> {
        let root_uri = path_to_uri(workspace_root)?;
        let root_name = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();

        #[allow(deprecated)]
        let params = InitializeParams {
            process_id: Some(std::process::id()),
            workspace_folders: Some(vec![WorkspaceFolder {
                uri: root_uri.clone(),
                name: root_name,
            }]),
            root_uri: Some(root_uri),
            capabilities: ClientCapabilities {
                text_document: Some(TextDocumentClientCapabilities {
                    completion: Some(CompletionClientCapabilities {
                        completion_item: Some(CompletionItemCapability {
                            snippet_support: Some(false),
                            documentation_format: Some(vec![
                                MarkupKind::Markdown,
                                MarkupKind::PlainText,
                            ]),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    hover: Some(HoverClientCapabilities {
                        content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                        ..Default::default()
                    }),
                    definition: Some(GotoCapability {
                        link_support: Some(true),
                        ..Default::default()
                    }),
                    publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                        related_information: Some(true),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let _init_res = self
            .request(
                "initialize",
                serde_json::to_value(params)?,
                Duration::from_secs(12),
            )
            .await?;

        self.notify("initialized", serde_json::to_value(InitializedParams {})?)
            .await?;
        Ok(())
    }

    pub async fn did_open(
        &self,
        path: &Path,
        language_id: &str,
        version: i32,
        text: String,
    ) -> Result<()> {
        let uri = path_to_uri(path)?;
        let params = DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri,
                language_id: language_id.to_string(),
                version,
                text,
            },
        };
        self.notify("textDocument/didOpen", serde_json::to_value(params)?)
            .await
    }

    pub async fn did_change(&self, path: &Path, version: i32, text: String) -> Result<()> {
        let uri = path_to_uri(path)?;
        let params = DidChangeTextDocumentParams {
            text_document: VersionedTextDocumentIdentifier { uri, version },
            content_changes: vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text,
            }],
        };
        self.notify("textDocument/didChange", serde_json::to_value(params)?)
            .await
    }

    pub async fn did_close(&self, path: &Path) -> Result<()> {
        let uri = path_to_uri(path)?;
        let params = DidCloseTextDocumentParams {
            text_document: TextDocumentIdentifier { uri },
        };
        self.notify("textDocument/didClose", serde_json::to_value(params)?)
            .await
    }

    pub async fn completion(
        &self,
        path: &Path,
        position: Position,
        trigger_character: Option<String>,
    ) -> Result<Vec<CompletionItem>> {
        let uri = path_to_uri(path)?;
        let context = match trigger_character.as_deref() {
            Some(ch) if matches!(ch, "." | ":" | ">" | "/" | "@") => Some(CompletionContext {
                trigger_kind: CompletionTriggerKind::TRIGGER_CHARACTER,
                trigger_character: Some(ch.to_string()),
            }),
            _ => Some(CompletionContext {
                trigger_kind: CompletionTriggerKind::INVOKED,
                trigger_character: None,
            }),
        };
        let params = CompletionParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            context,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };

        let raw = self
            .request(
                "textDocument/completion",
                serde_json::to_value(params)?,
                Duration::from_secs(3),
            )
            .await?;

        if raw.is_null() {
            return Ok(Vec::new());
        }
        let parsed: CompletionResponse = serde_json::from_value(raw)?;
        Ok(match parsed {
            CompletionResponse::Array(items) => items,
            CompletionResponse::List(list) => list.items,
        })
    }

    pub async fn hover(&self, path: &Path, position: Position) -> Result<Option<Hover>> {
        let uri = path_to_uri(path)?;
        let params = HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: Default::default(),
        };

        let raw = self
            .request(
                "textDocument/hover",
                serde_json::to_value(params)?,
                Duration::from_secs(3),
            )
            .await?;

        if raw.is_null() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(raw)?))
    }

    pub async fn definition(&self, path: &Path, position: Position) -> Result<Vec<LocationLink>> {
        let uri = path_to_uri(path)?;
        let params = GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };

        let raw = self
            .request(
                "textDocument/definition",
                serde_json::to_value(params)?,
                Duration::from_secs(3),
            )
            .await?;

        if raw.is_null() {
            return Ok(Vec::new());
        }
        let parsed: GotoDefinitionResponse = serde_json::from_value(raw)?;
        Ok(match parsed {
            GotoDefinitionResponse::Scalar(loc) => vec![location_to_link(loc)],
            GotoDefinitionResponse::Array(locs) => locs.into_iter().map(location_to_link).collect(),
            GotoDefinitionResponse::Link(links) => links,
        })
    }

    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        let Ok(uri) = path_to_uri(path) else {
            return Vec::new();
        };
        let key = uri.as_str().to_string();
        self.diagnostics
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        let _ = self
            .request("shutdown", Value::Null, Duration::from_secs(1))
            .await;
        let _ = self.notify("exit", Value::Null).await;
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        if let Err(err) = self.write_json(&payload).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(err);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(anyhow!("LSP response channel dropped for `{method}`")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow!("LSP request `{method}` timed out"))
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_json(&payload).await
    }

    async fn write_json(&self, value: &Value) -> Result<()> {
        let mut guard = self.stdin.lock().await;
        write_lsp_frame(&mut *guard, value).await
    }
}

fn location_to_link(loc: Location) -> LocationLink {
    LocationLink {
        origin_selection_range: None,
        target_uri: loc.uri,
        target_range: loc.range,
        target_selection_range: Range::new(loc.range.start, loc.range.end),
    }
}

fn augmented_lsp_path() -> Option<std::ffi::OsString> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
        dirs.push(home.join("go").join("bin"));
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(std::path::PathBuf::from("/opt/homebrew/bin"));
        dirs.push(std::path::PathBuf::from("/usr/local/bin"));
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&existing) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    std::env::join_paths(dirs).ok()
}

fn dispatch_incoming_message(
    server_label: &str,
    msg: Value,
    pending: &PendingMap,
    diagnostics: &DiagnosticsMap,
    stdin: &Arc<AsyncMutex<ChildStdin>>,
    workspace_uri: Option<&Uri>,
) {
    if let Some(id_val) = msg.get("id").filter(|v| !v.is_null()).cloned() {
        // Server->client JSON-RPC request: acknowledge cleanly so servers like
        // rust-analyzer / pyright / jdtls never block waiting on capability/config replies.
        if let Some(method) = msg.get("method").and_then(|m| m.as_str()) {
            let result = match method {
                "workspace/configuration" => {
                    let count = msg
                        .pointer("/params/items")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(1);
                    Value::Array(vec![Value::Null; count])
                }
                "workspace/workspaceFolders" => match workspace_uri {
                    Some(uri) => json!([{ "uri": uri.as_str(), "name": "workspace" }]),
                    None => Value::Array(Vec::new()),
                },
                _ => Value::Null,
            };
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": result,
            });
            let stdin_clone = stdin.clone();
            tokio::spawn(async move {
                let mut guard = stdin_clone.lock().await;
                let _ = write_lsp_frame(&mut *guard, &reply).await;
            });
            debug!(server = %server_label, method = %method, "replied to server->client request");
            return;
        }
        if let Some(id) = id_val.as_i64() {
            if let Some(tx) = pending.lock().unwrap().remove(&id) {
                if let Some(err_obj) = msg.get("error") {
                    let err_msg = err_obj
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("LSP error");
                    let _ = tx.send(Err(anyhow!("{err_msg}")));
                } else {
                    let result = msg.get("result").cloned().unwrap_or(Value::Null);
                    let _ = tx.send(Ok(result));
                }
            }
        }
        return;
    }

    if let Some(method) = msg.get("method").and_then(|m| m.as_str()) {
        if method == "textDocument/publishDiagnostics" {
            if let Some(params_val) = msg.get("params") {
                match serde_json::from_value::<PublishDiagnosticsParams>(params_val.clone()) {
                    Ok(params) => {
                        diagnostics
                            .lock()
                            .unwrap()
                            .insert(params.uri.as_str().to_string(), params.diagnostics);
                    }
                    Err(err) => {
                        warn!(server = %server_label, error = %err, "failed parsing publishDiagnostics");
                    }
                }
            }
        }
    }
}

pub fn path_to_uri(path: &Path) -> Result<Uri> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let canonical = abs.canonicalize().unwrap_or(abs);
    let url = Url::from_file_path(&canonical).map_err(|_| {
        anyhow!(
            "cannot convert path `{}` to file:// URI",
            canonical.display()
        )
    })?;
    url.as_str()
        .parse::<Uri>()
        .map_err(|e| anyhow!("invalid LSP URI: {e}"))
}

pub fn uri_to_path(uri: &Uri) -> Option<std::path::PathBuf> {
    Url::parse(uri.as_str())
        .ok()
        .and_then(|u| u.to_file_path().ok())
}

/// Writes one `Content-Length: ...\r\n\r\n<json>` LSP frame.
pub async fn write_lsp_frame<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one `Content-Length` framed JSON-RPC message; returns `Ok(None)` cleanly on EOF.
pub async fn read_lsp_frame<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Option<Value>> {
    let mut content_length: Option<usize> = None;

    loop {
        let mut line = String::new();
        let bytes = reader.read_line(&mut line).await?;
        if bytes == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((key, val)) = trimmed.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                content_length = Some(
                    val.trim()
                        .parse::<usize>()
                        .context("invalid LSP Content-Length header")?,
                );
            }
        }
    }

    let len = content_length.ok_or_else(|| anyhow!("LSP frame missing Content-Length header"))?;
    if len > 32 * 1024 * 1024 {
        bail!("LSP frame exceeded 32 MiB limit ({len} bytes)");
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let val: Value = serde_json::from_slice(&buf)?;
    Ok(Some(val))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_and_parses_lsp_messages_round_trip() {
        let mut wire = Vec::new();
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///tmp/ws" }
        });
        write_lsp_frame(&mut wire, &msg).await.unwrap();
        let mut reader = BufReader::new(&wire[..]);
        let decoded = read_lsp_frame(&mut reader).await.unwrap().unwrap();
        assert_eq!(decoded, msg);
        assert!(read_lsp_frame(&mut reader).await.unwrap().is_none());
    }
}
