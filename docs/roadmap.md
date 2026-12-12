# Phased MVP Roadmap

Cobalt follows an **8-week MVP roadmap** targeting a closed B2C beta with 20–50 software engineers, followed by B2B hiring expansion in Weeks 9+.

---

## Phase 1: Core Desktop Shell (Weeks 1–3)

**Goal:** Build the foundational Rust + GPUI desktop application with ACP-first agent integration and local provenance tracking.

- [ ] Initialize Cargo workspace (`cobalt-app`, `cobalt-ui`, `cobalt-workspace`, `cobalt-agent`, `cobalt-provenance`, `cobalt-api`).
- [ ] Pin `gpui` and `gpui-kit` versions in `Cargo.lock` and build the `cobalt-ui` isolation wrapper layer.
- [ ] Implement core IDE panes:
  - Markdown Problem Brief pane
  - Multi-file explorer + rope-backed code editor with Tree-sitter highlighting
  - Side-by-side Split Diff Viewer relative to base commit
  - Session controls (countdown timer, local public-test runner trigger, submit button)
- [ ] Implement `AgentTransport` trait and **ACP JSON-RPC (`stdin`/`stdout`) adapter** with structured chat turns, tool-call cards, file-read events, and inline diff proposals.
- [ ] Implement `cobalt-provenance`: `notify` filesystem watcher, `git2` lightweight tree snapshots, and initial diff-lineage classifier.
- [ ] Set up GitHub Actions 3-OS CI (`macos-latest`, `windows-latest`, `ubuntu-latest`) with mock ACP agent integration tests.

---

## Phase 2: Remote Grading & Content (Weeks 4–5)

**Goal:** Stand up the cloud Control Plane, air-gapped Firecracker/Kata grading sandboxes, and initial curated problem catalog.

- [ ] Build Control Plane API (Auth, Session Service, Problem Catalog Service, submission ingestion).
- [ ] Deploy internal grading job queue and **Firecracker / Kata Containers** microVM runner (`egress: []`, strict cgroup quotas, ephemeral teardown).
- [ ] Implement end-to-end grading pipeline (hydrate base repo → apply `.patch` → inject hidden tests → run & collect metrics → destroy VM).
- [ ] Author and calibrate **5 curated repo-scale problems** across all four archetypes (concurrency, idempotency, performance regression, contract extension) with public + hidden suites.
- [ ] Connect desktop client submission flow to live Control Plane and display remote grading results.

---

## Phase 3: TUI Agents & Code Defense (Weeks 6–7)

**Goal:** Support popular interactive TUI agents (`claude-code`, `codex`) across all OSes including Windows WSL 2, and complete the three-layer evaluation loop.

- [ ] Implement `alacritty_terminal` + `portable-pty` adapter for `AgentTransport` (macOS, Linux, Windows native PowerShell/Git Bash).
- [ ] Implement Windows **WSL 2 bridge** (`wsl.exe` launcher + automated Windows ↔ WSL path translation).
- [ ] Add mock PTY/ConPTY agent tests to the 3-OS CI matrix.
- [ ] Build **Code Defense Engine** (diff analysis → 2–3 diff-anchored comprehension questions → scoring).
- [ ] Implement desktop post-submission Code Defense UI and **Session Replay** view.
- [ ] Compute and display the complete three-layer score (50% correctness/perf, 25% process/provenance, 25% code defense).

---

## Phase 4: Packaging & Beta Launch (Week 8)

**Goal:** Ship signed native installers across all three platforms and launch closed beta.

- [ ] Configure `cargo-packager` for `.dmg` (macOS), `.msi`/`.exe` (Windows), and `.AppImage`/`.deb` (Linux).
- [ ] Integrate Apple Developer ID signing + notarization and Microsoft Azure Artifact Signing into release CI.
- [ ] Implement `cobalt-updater` with cryptographic signature verification.
- [ ] Execute manual QA pass on local ARM64 Linux and Windows 11 ARM64 VMs (GPU rendering, installers, WSL 2 path mapping).
- [ ] Launch closed beta with **20–50 engineers** (one-time interview-prep packs / short-term passes).

---

## Post-MVP: B2B Expansion (Weeks 9+)

- [ ] Implement opt-in `ProctorProvider` OS plugins (`darwin`, `windows`, `linux`) for employer-sponsored exams.
- [ ] Build hiring-team review dashboard (candidate scorecards, diff-lineage timeline, session replay, code defense review).
- [ ] Release custom problem authoring SDK for B2B engineering teams.

---

## Key Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| **GPUI Pre-1.0 API Churn** | Pin `gpui` and `gpui-kit` in `Cargo.lock` and isolate all UI primitives behind `cobalt-ui` wrapper modules. |
| **Embedded Terminal Maintenance** | Launch v1 **ACP-first** with structured GPUI panels; scope `alacritty_terminal` PTY pane strictly to standard CLI agent I/O. |
| **B2C Seasonal Churn** | Monetize with one-time interview-prep packs (e.g., 60-day access) alongside a lightweight B2B team tier rather than relying solely on recurring monthly B2C subscriptions. |
