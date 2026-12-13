//! Unified Local Agent Runtime Layer (`AgentTransport`).
//!
//! Phase 1 implements the primary **ACP Transport** (JSON-RPC over `stdin`/`stdout`).
//! Phase 3 adds the secondary PTY/ConPTY + Windows WSL 2 transport behind the
//! same `AgentTransport` trait.

pub mod acp;
pub mod pty;

use std::path::{Path, PathBuf};

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Input sent from the desktop UI to the active local coding agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentInput {
    Prompt { turn_id: String, text: String },
    Cancel { turn_id: String },
    RawTerminalBytes { bytes: Vec<u8> },
}

/// Structured events emitted by an `AgentTransport` back to the UI and
/// Provenance Engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentEvent {
    ChatDelta {
        turn_id: String,
        text: String,
    },
    ToolCallStarted {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolCallFinished {
        id: String,
        output: serde_json::Value,
    },
    FileRead {
        path: PathBuf,
    },
    DiffProposal {
        path: PathBuf,
        unified_diff: String,
    },
    TerminalOutput {
        bytes: Vec<u8>,
    },
    TurnCompleted {
        turn_id: String,
    },
    Exited {
        code: Option<i32>,
    },
}

/// Unified abstraction over local coding agents (ACP JSON-RPC or PTY/ConPTY).
///
/// Cobalt never intercepts or stores provider credentials; official agent
/// binaries run unmodified as local child processes.
#[async_trait]
pub trait AgentTransport: Send + Sync {
    async fn start(&mut self, workspace_root: &Path) -> Result<()>;
    async fn send_input(&mut self, input: AgentInput) -> Result<()>;
    async fn next_event(&mut self) -> Option<AgentEvent>;
    async fn stop(&mut self) -> Result<()>;
}
