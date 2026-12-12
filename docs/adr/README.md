# Architecture Decision Records (ADRs)

This directory records key architectural decisions made for **Cobalt**, including context, trade-offs, and consequences.

## Index

| ID | Title | Status |
| :--- | :--- | :--- |
| [0001](0001-rust-gpui-desktop-client.md) | Rust + GPUI + `gpui-kit` for Cross-Platform Desktop Client | Accepted |
| [0002](0002-byo-local-agents-acp-and-pty.md) | BYO Local Agent Execution via Unified `AgentTransport` (ACP + PTY/ConPTY + WSL 2) | Accepted |
| [0003](0003-air-gapped-microvm-grading.md) | Air-Gapped Firecracker / Kata MicroVM Grading Sandboxes | Accepted |
| [0004](0004-platform-authentication.md) | Cobalt Platform Authentication (Self-Hosted Axum + OAuth PKCE + B2B Invites) | Accepted |

## Creating a New ADR

1. Copy the structure of an existing ADR and increment the 4-digit sequence number (`NNNN-short-title.md`).
2. Keep sections concise: **Status**, **Context**, **Decision**, **Consequences**, and **Mitigations** (if applicable).
3. Add the new entry to the table above in the same PR.
