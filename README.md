<div align="center">
  <img src="crates/cobalt-ui/assets/cobalt-icon-512.png" alt="Cobalt Logo" width="96" height="96" />
  <h1>Cobalt</h1>
  <p><strong>AI-Assisted Coding Practice &amp; Assessment Workstation</strong></p>
  <p>
    Practice and evaluate real-world, multi-file engineering tasks using your own local coding agents
    (<code>claude</code>, <code>codex</code>, <code>gemini</code>, <code>aider</code>, and more) inside a native GPU-accelerated IDE.
  </p>
  <p>
    <a href="https://github.com/drumilbhati/cobalt/releases/latest">
      <img src="https://img.shields.io/github/v/release/drumilbhati/cobalt?label=Download&color=3B82F6&style=flat-square" alt="Latest Release" />
    </a>
    <a href="https://github.com/drumilbhati/cobalt/actions/workflows/ci.yml">
      <img src="https://img.shields.io/github/actions/workflow/status/drumilbhati/cobalt/ci.yml?label=CI&style=flat-square" alt="CI Status" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/License-Apache--2.0-5E6573?style=flat-square" alt="Apache-2.0 License" />
    </a>
  </p>
</div>

---

## Download

Prebuilt native executables are published on [**GitHub Releases**](https://github.com/drumilbhati/cobalt/releases/latest):

| Platform | Package | Install / Run |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Cobalt-macos-arm64.dmg` | Open `.dmg` and drag **Cobalt.app** to **Applications**. *(Unsigned build: run `xattr -dr com.apple.quarantine /Applications/Cobalt.app` or Right-Click → Open on first launch.)* |
| **Windows (x86_64)** | `cobalt-windows-x86_64.exe` | Run directly. *(If SmartScreen prompts, choose **More info → Run anyway**.)* |
| **Ubuntu / Debian (22.04+)** | `cobalt-linux-amd64.deb` | Install with `sudo apt install ./cobalt-linux-amd64.deb` (or extract `cobalt-linux-x86_64.tar.gz`). |

---

## Why Cobalt?

- **Bring Your Own Local AI CLI:** Run unmodified local coding agents (`Claude Code`, `Codex`, `Gemini CLI`, `Aider`, `OpenCode`, or your system shell) inside Cobalt's embedded PTY/ConPTY terminal. Credentials and OAuth sessions never leave your machine.
- **Topic-Driven Live Scaffolding:** Choose from 35 curated systems engineering topics across 8 categories—or use the **Custom Problem Builder** (archetype, domain, repo shape, failure mode, invariants, and scenario constraints)—and watch your local AI CLI scaffold a realistic starter repository, `PROBLEM.md`, and failing public tests live.
- **Native Rust + GPUI Workstation:** GPU-accelerated rendering across macOS (Metal), Windows (DirectX 11), and Linux (`wgpu`) with zero WebView overhead.
- **Full IDE Tooling:**
  - **Code Editor & Markdown Preview:** Tree-sitter highlighting across 12+ languages plus live rendered preview for `PROBLEM.md` and `README.md`.
  - **Built-In LSP Support:** Autocomplete, hover docs, go-to-definition, and inline diagnostics for Rust, Python, Go, C/C++, TypeScript/JavaScript, Java, and more.
  - **Split & Unified Diff Viewer:** Track every change relative to the locked starter commit.
- **Provenance & Starter/Solution Archiving:** Captures HMAC-signed edit provenance and archives both starter and solution `.tar.gz` bundles + unified `.patch` files to **MinIO + PostgreSQL** (with local fallback under `~/.cobalt/archive/`) so you can revisit any problem or solution anytime.

---

## Architecture

```text
+-----------------------------------------------------------------------+
|                   CANDIDATE MACHINE (Desktop App)                     |
|                        Rust + GPUI + gpui-kit                         |
|                                                                       |
|  +-----------------------+    +------------------------------------+  |
|  |   IDE & Problem UI    |    |        Local Agent Terminal        |  |
|  | - File Explorer & Spec|    | - Embedded PTY / ConPTY (vt100)    |  |
|  | - Code Editor + LSP   |<-->| - Runs claude / codex / gemini /   |  |
|  | - Markdown Preview    |    |   aider / shell in workspace dir   |  |
|  | - Split Diff Viewer   |    +------------------+-----------------+  |
|  +-----------+-----------+                       |                    |
|              |                                   v                    |
|              |                +------------------------------------+  |
|              +--------------->|         Provenance Engine          |  |
|                               | - File Watcher + Git Base Snapshot |  |
|                               | - HMAC-Signed Diff Attribution     |  |
|                               +------------------+-----------------+  |
+--------------------------------------------------|--------------------+
                                                   | HTTPS (REST + JWT)
                                                   v
+-----------------------------------------------------------------------+
|                      CONTROL PLANE & STORAGE                          |
|                Axum API + PostgreSQL + MinIO (S3)                     |
|  - GitHub / Google OAuth (PKCE) & Invite Auth                         |
|  - Starter & Solution `.tar.gz` Object Archive                        |
|  - Session & Workspace Metadata                                       |
+-----------------------------------------------------------------------+
```

---

## Local Development

### Prerequisites
- Rust toolchain (`beta` — managed automatically via [`rust-toolchain.toml`](rust-toolchain.toml))
- Docker & Docker Compose (for PostgreSQL and MinIO)
- On Linux: `libasound2-dev libfontconfig1-dev libfreetype6-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libxcb1-dev libvulkan-dev libssl-dev pkg-config`

### Run with Control Plane (PostgreSQL + MinIO)

1. **Start infrastructure:**
   ```sh
   docker compose up -d
   ```
2. **Start the Control Plane API** (applies SQLx migrations automatically):
   ```sh
   cargo run -p cobalt-control-plane
   ```
3. **Launch the Cobalt Desktop App:**
   ```sh
   cargo run -p cobalt-app
   ```

### Standalone Offline Mode (No Server Required)
To run the desktop app without PostgreSQL or MinIO (stores sessions and archives locally under `~/.cobalt/`):
```sh
COBALT_LOCAL_DEV_AUTH=1 cargo run -p cobalt-app
```

---

## Repository Structure

| Crate / Service | Responsibility |
| :--- | :--- |
| [`crates/cobalt-app`](crates/cobalt-app) | Desktop binary entry point, local archive sync, OS packaging assets |
| [`crates/cobalt-ui`](crates/cobalt-ui) | GPUI + `gpui-kit` UI views (`AuthView`, `CatalogView`, `WorkspaceView`, `TerminalView`) & theme tokens |
| [`crates/cobalt-agent`](crates/cobalt-agent) | Cross-platform PTY/ConPTY terminal manager & `.cobalt-scaffold.md` prompt builder |
| [`crates/cobalt-lsp`](crates/cobalt-lsp) | Language server lifecycle, JSON-RPC client, and workspace diagnostics/completion bridge |
| [`crates/cobalt-workspace`](crates/cobalt-workspace) | Isolated Git workspaces, `.tar.gz` bundle packing/hydration, patch generation, file watching |
| [`crates/cobalt-provenance`](crates/cobalt-provenance) | File edit attribution and HMAC-signed session provenance logs |
| [`crates/cobalt-auth`](crates/cobalt-auth) | OAuth 2.0 PKCE loopback auth, invite codes, and OS token store |
| [`crates/cobalt-api`](crates/cobalt-api) | Typed Control Plane HTTP client |
| [`crates/cobalt-protocol`](crates/cobalt-protocol) | Shared DTOs, topic taxonomy, and custom problem schema |
| [`services/cobalt-control-plane`](services/cobalt-control-plane) | Axum backend service with PostgreSQL (SQLx) and MinIO S3 storage |

---

## Documentation & Contributing

- [Documentation Index](docs/README.md)
- [Architecture Decision Records](docs/adr/README.md)
- [Contributing Guide](CONTRIBUTING.md)
