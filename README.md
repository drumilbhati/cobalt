# Cobalt

**Cobalt** is an interactive assessment and practice platform where software engineers prepare for—and complete—modern **AI-assisted coding rounds** using their own local coding agent subscriptions (`claude-code`, `codex`, `agy-acp`, and other ACP-compatible agents).

Instead of proxying LLM API keys or hosting expensive multi-file agent loops in the cloud, Cobalt pairs a **cross-platform native desktop client (Rust + GPUI)** with **remote, air-gapped grading sandboxes**. Candidates run their preferred local agents natively on their machines while Cobalt manages problem workspaces, records session provenance, grades submissions securely in the cloud, and evaluates code comprehension.

---

## Core Value Proposition

- **Zero LLM COGS:** Candidates bring their own local agent subscriptions, eliminating variable token costs while letting them train with their real daily workflows.
- **Provider ToS Compliant:** Credentials and OAuth sessions never leave the candidate's machine; unmodified official agent binaries run locally.
- **Realistic Evaluation:** Moves beyond single-file DSA puzzles to multi-file, stateful repository tasks graded on correctness, engineering process, and post-submission code defense.
- **Cross-Platform Native Performance:** Built with Rust and GPUI for consistent GPU-accelerated rendering across macOS, Windows, and Linux without WebView divergence.

---

## High-Level Architecture

```text
+-----------------------------------------------------------------------+
|                   CANDIDATE MACHINE (Desktop App)                     |
|                        Rust + GPUI + gpui-kit                         |
|                                                                       |
|  +-----------------------+    +------------------------------------+  |
|  |   IDE & Problem UI    |    |     Local Agent Runtime Layer      |  |
|  | - Problem Brief       |    | - ACP Adapter (JSON-RPC / stdio)   |  |
|  | - Rope Code Editor    |<-->| - PTY/ConPTY Adapter (TUI agents)  |  |
|  | - Split Diff Viewer   |    | - WSL 2 Bridge (Windows)           |  |
|  +-----------+-----------+    +------------------+-----------------+  |
|              |                                   |                    |
|              v                                   v                    |
|  +-----------------------+    +------------------------------------+  |
|  |  Provenance Engine    |    |  Optional Proctor Module (B2B)     |  |
|  | - File Watcher        |    | - OS-specific Process/Window hooks |  |
|  | - Diff-Lineage Tracker|    | - Disabled by default in B2C mode  |  |
|  +-----------+-----------+    +------------------------------------+  |
+--------------|--------------------------------------------------------+
               | HTTPS / WebSocket (Git Diff + Signed Telemetry)
               v
+-----------------------------------------------------------------------+
|                      REMOTE CLOUD INFRASTRUCTURE                      |
|                                                                       |
|  +-----------------------------------------------------------------+  |
|  |                      Control Plane API                          |  |
|  | - Auth & Sessions  - Problem Catalog  - Defense Question Engine |  |
|  +-------------------------------+---------------------------------+  |
|                                  | Internal Job Queue                 |
|                                  v                                    |
|  +-----------------------------------------------------------------+  |
|  |               Air-Gapped Grading Sandboxes                      |  |
|  | - Firecracker / Kata MicroVMs    - Egress: [] (Zero Internet)   |  |
|  | - Hidden Test Suites & Benchmarks - Ephemeral / Strict Quotas   |  |
|  +-----------------------------------------------------------------+  |
+-----------------------------------------------------------------------+
```

---

## Documentation

Start with the [Documentation Index](docs/README.md), or jump directly to a topic:

- **Architecture**
  - [System Architecture Overview](docs/architecture/overview.md)
  - [Desktop Client Specification (Rust + GPUI)](docs/architecture/desktop-client.md)
  - [Backend & Air-Gapped Grading Infrastructure](docs/architecture/backend-and-grading.md)
- **Product & Evaluation**
  - [Problem Design & Evaluation Rubric](docs/design/problem-design-and-rubric.md)
  - [Phased MVP Roadmap (8 Weeks + Post-MVP)](docs/roadmap.md)
- **Security & Operations**
  - [Security, Compliance & Privacy](docs/security/security-and-compliance.md)
  - [Cross-OS Development, CI/CD & Packaging](docs/development/ci-cd-and-testing.md)
- **Architecture Decision Records**
  - [ADR Index](docs/adr/README.md)
- **Contributing**
  - [Contributing Guide](CONTRIBUTING.md)

---

## Roadmap Snapshot

| Phase | Timeline | Focus |
| :--- | :--- | :--- |
| **Phase 1: Core Desktop Shell** | Weeks 1–3 | GPUI + `gpui-kit` workspace UI, ACP JSON-RPC adapter, local git snapshot & diff-lineage watcher |
| **Phase 2: Remote Grading & Content** | Weeks 4–5 | Control Plane API, Firecracker/Kata air-gapped runner, 5 curated repo-scale problems |
| **Phase 3: TUI Agents & Defense** | Weeks 6–7 | `alacritty_terminal` + `portable-pty` pane (macOS/Linux/Windows + WSL 2), code defense flow, session replay |
| **Phase 4: Packaging & Beta Launch** | Week 8 | Cross-OS build/sign/notarize CI, signed auto-updater, closed beta (20–50 engineers) |
| **Post-MVP (B2B Expansion)** | Weeks 9+ | Opt-in `ProctorProvider` OS plugins, hiring-team review dashboard, custom problem authoring SDK |

See [docs/roadmap.md](docs/roadmap.md) for detailed milestones and risk mitigations.
