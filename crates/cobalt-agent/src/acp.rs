//! ACP (Agent Client Protocol) JSON-RPC transport over `stdin`/`stdout`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

use crate::{AgentEvent, AgentInput, AgentTransport};

/// Launch configuration for an ACP-compliant local agent binary.
#[derive(Debug, Clone)]
pub struct AcpConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Serialize)]
struct JsonRpcRequest<'a> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct JsonRpcIncoming {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: serde_json::Value,
    #[serde(default)]
    result: Option<serde_json::Value>,
}

/// JSON-RPC `stdin`/`stdout` transport for ACP-compliant agents (e.g., `agy-acp`).
pub struct AcpTransport {
    config: AcpConfig,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    events_rx: Option<mpsc::UnboundedReceiver<AgentEvent>>,
    next_id: AtomicU64,
}

impl AcpTransport {
    pub fn new(config: AcpConfig) -> Self {
        Self {
            config,
            child: None,
            stdin: None,
            events_rx: None,
            next_id: AtomicU64::new(1),
        }
    }

    async fn send_rpc(&mut self, method: &str, params: serde_json::Value) -> Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .context("ACP transport is not started")?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest {
            jsonrpc: "2.0",
            id,
            method,
            params,
        };
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }
}

#[async_trait]
impl AgentTransport for AcpTransport {
    async fn start(&mut self, workspace_root: &Path) -> Result<()> {
        let mut child = Command::new(&self.config.program)
            .args(&self.config.args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| {
                format!(
                    "failed to spawn ACP agent binary `{}`",
                    self.config.program.display()
                )
            })?;

        let stdin = child.stdin.take().context("missing child stdin")?;
        let stdout = child.stdout.take().context("missing child stdout")?;

        let (tx, rx) = mpsc::unbounded_channel();

        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(event) = parse_acp_line(&line) {
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            }
            let _ = tx.send(AgentEvent::Exited { code: None });
        });

        self.stdin = Some(stdin);
        self.events_rx = Some(rx);
        self.child = Some(child);

        // Send initial ACP handshake notification/request.
        self.send_rpc(
            "initialize",
            serde_json::json!({
                "client": "cobalt-desktop",
                "workspaceRoot": workspace_root,
            }),
        )
        .await?;

        Ok(())
    }

    async fn send_input(&mut self, input: AgentInput) -> Result<()> {
        match input {
            AgentInput::Prompt { turn_id, text } => {
                self.send_rpc(
                    "session/prompt",
                    serde_json::json!({
                        "turnId": turn_id,
                        "text": text,
                    }),
                )
                .await
            }
            AgentInput::Cancel { turn_id } => {
                self.send_rpc("session/cancel", serde_json::json!({ "turnId": turn_id }))
                    .await
            }
            AgentInput::RawTerminalBytes { .. } => {
                bail!("ACP transport does not accept raw terminal bytes; use PTY transport")
            }
        }
    }

    async fn next_event(&mut self) -> Option<AgentEvent> {
        self.events_rx.as_mut()?.recv().await
    }

    async fn stop(&mut self) -> Result<()> {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        Ok(())
    }
}

fn parse_acp_line(line: &str) -> Option<AgentEvent> {
    let msg: JsonRpcIncoming = serde_json::from_str(line).ok()?;
    let method = msg.method.as_deref()?;
    let p = &msg.params;

    match method {
        "session/chatDelta" => Some(AgentEvent::ChatDelta {
            turn_id: p.get("turnId")?.as_str()?.to_string(),
            text: p.get("text")?.as_str()?.to_string(),
        }),
        "session/toolCallStarted" => Some(AgentEvent::ToolCallStarted {
            id: p.get("id")?.as_str()?.to_string(),
            name: p.get("name")?.as_str()?.to_string(),
            input: p.get("input").cloned().unwrap_or(serde_json::Value::Null),
        }),
        "session/toolCallFinished" => Some(AgentEvent::ToolCallFinished {
            id: p.get("id")?.as_str()?.to_string(),
            output: p.get("output").cloned().unwrap_or(serde_json::Value::Null),
        }),
        "session/fileRead" => Some(AgentEvent::FileRead {
            path: PathBuf::from(p.get("path")?.as_str()?),
        }),
        "session/diffProposal" => Some(AgentEvent::DiffProposal {
            path: PathBuf::from(p.get("path")?.as_str()?),
            unified_diff: p.get("unifiedDiff")?.as_str()?.to_string(),
        }),
        "session/turnCompleted" => Some(AgentEvent::TurnCompleted {
            turn_id: p.get("turnId")?.as_str()?.to_string(),
        }),
        _ => {
            let _ = msg.result;
            None
        }
    }
}

