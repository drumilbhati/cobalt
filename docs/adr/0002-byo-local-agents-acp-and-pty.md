# ADR 0002: BYO Local Agent Execution via Unified `AgentTransport` (ACP + PTY/ConPTY + WSL 2)

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Hosting multi-file coding agent loops in the cloud incurs high, unpredictable LLM token COGS, forces candidates onto unfamiliar web-based chat UIs, and creates Terms of Service risk if third-party consumer/pro subscriptions are proxied or credential-shared.

Meanwhile, real-world engineering teams use a mix of structured ACP-compatible agents (e.g., `agy-acp`) and interactive TUI CLI agents (e.g., `claude-code`, `codex`), including Windows engineers who run CLI agents inside WSL 2.

## Decision

1. **Bring-Your-Own Local Agents:** Run unmodified official agent binaries locally on the candidate's machine using their existing local authentication. Never intercept, store, or transmit provider OAuth tokens or API keys.
2. **Unified `AgentTransport` Trait:** Abstract all local agents behind a single async Rust trait with two implementations:
   - **ACP Transport (Primary / v1 default):** JSON-RPC over `stdin`/`stdout`, rendering structured chat turns, tool-call cards, file-read events, and inline diff proposals natively in GPUI.
   - **PTY / ConPTY Transport (Secondary):** `alacritty_terminal` + `portable-pty` for interactive TUI agents, including a Windows **WSL 2 bridge** (`wsl.exe`) with automated Windows ↔ WSL path translation.

## Consequences

### Positive
- **Zero LLM COGS** for candidate coding sessions.
- **Provider ToS compliant** by construction—credentials never leave the candidate's machine.
- Candidates train and interview using their real daily workflows.
- Launching ACP-first avoids getting bogged down in full terminal-emulator parity during Phase 1.

### Negative / Risks
- Requires cross-OS process spawning and path translation testing (especially Windows ConPTY and WSL 2).
- PTY-based agents provide less structured telemetry than ACP agents, requiring heuristic correlation in the Provenance Engine.

## Mitigations

- Scope the `alacritty_terminal` pane strictly to standard CLI agent I/O rather than full general-purpose shell emulator features.
- Run headless CI tests on `macos-latest`, `windows-latest`, and `ubuntu-latest` against deterministic mock ACP and mock PTY agent binaries.
