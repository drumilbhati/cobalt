# Desktop Client Specification (Rust + GPUI)

The Cobalt desktop client is a cross-platform native application written in **Rust** using **GPUI** and **`gpui-kit`**. It provides the candidate's IDE workspace, orchestrates local coding agents, and records non-invasive session provenance.

---

## 1. Core Tech Stack

| Layer | Technology | Purpose |
| :--- | :--- | :--- |
| **UI Framework** | `zed-industries/gpui` | GPU-accelerated native rendering (Metal on macOS, DirectX 11 on Windows, `wgpu` on Linux) |
| **Component Library** | `gpui-kit` | Dockable split panes, virtualized tables, Markdown renderer, split diff view, rope-backed editor with Tree-sitter |
| **Async Runtime** | `tokio` | Concurrent agent I/O streaming, filesystem watching, and Control Plane API sync |
| **Workspace & Git** | `notify`, `git2` | Real-time filesystem events, ephemeral local commits, tree snapshots, and `.patch` generation |
| **Terminal Emulation** | `alacritty_terminal`, `portable-pty` | Embedded terminal pane for interactive TUI agents (Unix PTY on macOS/Linux, ConPTY on Windows) |
| **Packaging** | `cargo-packager` | Native bundles: `.dmg` (macOS), `.msi`/`.exe` (Windows), `.AppImage`/`.deb` (Linux) |

> **Pre-1.0 Churn Mitigation:** Pin exact `gpui` and `gpui-kit` versions in `Cargo.lock`. All feature panes must consume UI primitives through an internal `cobalt-ui` wrapper crate so upstream breaking API changes stay isolated to a thin adapter layer.

---

## 2. Monorepo & Cargo Workspace Layout

```text
cobalt/
├── crates/
│   ├── cobalt-protocol/     # Shared DTOs (sessions, problems, provenance, submissions, defense)
│   ├── cobalt-app/          # Binary entry point, window lifecycle, app state wiring
│   ├── cobalt-ui/           # Thin wrapper over gpui-kit (theme, panes, editor, diff, markdown)
│   ├── cobalt-workspace/    # Problem repo hydration, git snapshots, patch generation, local test runner
│   ├── cobalt-agent/        # AgentTransport trait, ACP JSON-RPC adapter, PTY/ConPTY adapter, WSL 2 bridge
│   ├── cobalt-provenance/   # File watcher, diff-lineage classifier, signed telemetry log
│   ├── cobalt-proctor/      # Opt-in ProctorProvider trait + OS-specific modules (B2B only, Post-MVP)
│   └── cobalt-updater/      # Signed update checker and cryptographic verification (Phase 4)
├── services/                # Phase 2: Rust (Axum + Postgres) Control Plane & microVM grading worker
└── problems/                # Curated repo-scale problem bundles
```

---

## 3. Workspace & IDE Interface

- **Problem Brief Pane:** Renders the problem statement, architecture diagrams, constraints, and public test instructions in native Markdown.
- **Code Editor & File Explorer:** Multi-file workspace tree, rope-backed editor with Tree-sitter syntax highlighting.
- **Split Diff Viewer:** Side-by-side diff comparing current workspace state against the base repository commit.
- **Session Controls:**
  - Countdown timer synced with server-side session expiration.
  - Local public-test runner trigger (for candidate iteration only; never trusted for grading).
  - **Submit for Grading** flow that freezes the workspace, generates the `.patch`, and transitions to the post-submission Code Defense view.
- **Agent Panel:** Renders either the structured ACP UI (chat turns, tool-call cards, file-read events, inline diff proposals) or the embedded `alacritty_terminal` PTY pane.

---

## 4. Unified Local Agent Runtime Layer

All local coding agents are abstracted behind a unified `AgentTransport` trait in `cobalt-agent`:

```rust
pub enum AgentEvent {
    ChatDelta { turn_id: String, text: String },
    ToolCallStarted { id: String, name: String, input: serde_json::Value },
    ToolCallFinished { id: String, output: serde_json::Value },
    FileRead { path: std::path::PathBuf },
    DiffProposal { path: std::path::PathBuf, unified_diff: String },
    TerminalOutput { bytes: Vec<u8> },
    Exited { code: Option<i32> },
}

#[async_trait::async_trait]
pub trait AgentTransport: Send + Sync {
    async fn start(&mut self, workspace_root: &std::path::Path) -> anyhow::Result<()>;
    async fn send_input(&mut self, input: AgentInput) -> anyhow::Result<()>;
    async fn next_event(&mut self) -> Option<AgentEvent>;
    async fn stop(&mut self) -> anyhow::Result<()>;
}
```

### 4.1 ACP Transport (Primary — Structured UI)
- Communicates with ACP-compliant agents (e.g., `agy-acp`) over **JSON-RPC via `stdin`/`stdout`**.
- Emits structured `AgentEvent` variants so GPUI can render rich chat turns, tool-call cards, file-read events, and inline diff proposals natively.
- Launches as v1's primary agent integration path.

### 4.2 PTY / ConPTY Transport (Secondary — Interactive TUI)
- Spawns unmodified interactive CLI binaries (`claude-code`, `codex`) inside an embedded `alacritty_terminal` + `portable-pty` pane.
- Scoped strictly to standard CLI agent I/O rather than full general-purpose shell emulator feature parity.
- **Windows & WSL 2 Bridge:**
  - Detects and supports native PowerShell and Git Bash.
  - Supports launching agents inside a user-selected **WSL 2** distribution via `wsl.exe`.
  - Automatically translates workspace paths between Windows (`C:\Users\...`) and WSL (`/mnt/c/Users/...` or WSL native paths) so file watchers and agent tool operations remain consistent.

---

## 5. Provenance & Diff-Lineage Engine (Default Mode)

Active in **all** sessions (both B2C and B2B) to provide behavioral feedback and detect anomalies without invasive OS surveillance:

1. **Workspace Snapshots:** Uses `notify` + `git2` to capture lightweight git tree snapshots on file save and after every agent tool invocation.
2. **Diff-Lineage Attribution:** Correlates filesystem deltas against timestamps and payloads from the active `AgentTransport` stream, classifying edits into:
   - **Agent-generated edits:** Matched to ACP tool calls/diff proposals or correlated PTY output bursts.
   - **Manual candidate edits:** Incremental typing and refactoring edits inside the editor.
   - **Unattributed bulk inserts:** Large code blocks appearing outside the agent stream—flagged as potential external copy-paste anomalies.
3. **Session Timeline:** Records structured events with monotonic timestamps for prompts, tool invocations, local test runs, error-recovery loops, and final submission.
4. **Integrity:** The telemetry log is cryptographically signed with the session key before upload to detect tampering.

---

## 6. Optional Proctoring Module (B2B Mode Only)

Isolated behind a `ProctorProvider` trait in `cobalt-proctor` with thin OS-specific implementations:

- `#[cfg(target_os = "macos")]` — macOS (`darwin`) implementation
- `#[cfg(target_os = "windows")]` — Windows implementation
- `#[cfg(target_os = "linux")]` — Linux implementation

**Capabilities (when explicitly enabled):**
- Active window title metadata
- Connected display count
- Snapshot of running processes at configurable intervals

**Hard Constraints:**
- **Disabled by default** and never activated in B2C practice mode.
- Requires explicit candidate consent before starting an employer-sponsored proctored exam.
- Deferred to Post-MVP (Weeks 9+).

---

## 7. Packaging, Signing & Auto-Updater

- **Bundling:** `cargo-packager` generates `.dmg` (macOS), `.msi`/`.exe` (Windows), and `.AppImage`/`.deb` (Linux).
- **Code Signing:**
  - **macOS:** Apple Developer ID signing + Apple notarization.
  - **Windows:** Microsoft Azure Artifact Signing (prevents SmartScreen warnings).
- **Auto-Updater:** Checks signed release manifests and verifies cryptographic signatures before downloading or applying any binary update.
