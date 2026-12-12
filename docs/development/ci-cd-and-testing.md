# Cross-OS Development, CI/CD & Packaging

Cobalt targets **macOS, Windows (native + WSL 2), and Linux** from a single Rust codebase. This document defines the local development workflow, automated CI matrix, mock agent test harness, and release packaging pipeline.

---

## 1. Local Development Workflow

- **Toolchain (`rustup`):** Use a `rustup`-managed toolchain (configured via `rust-toolchain.toml`). On macOS, if Homebrew `rust` is installed, either run `brew uninstall rust` or place `$HOME/.cargo/bin` before `/opt/homebrew/bin` in `PATH` so `cargo` does not invoke Homebrew's `rustc`. Verify with `rustc --version` and ensure it matches `rustup show active-toolchain`.
- **Primary Development Machine:** macOS (Apple Silicon) for rapid iteration on GPUI, `gpui-kit`, ACP/PTY adapters, and Control Plane API integration.
- **Pre-Release Manual QA:** Local ARM64 Linux and Windows 11 ARM64 VMs are used prior to releases to verify:
  - Native GPU rendering backends (Metal on macOS, DirectX 11 on Windows, `wgpu` on Linux).
  - Native installers (`.dmg`, `.msi`/`.exe`, `.AppImage`/`.deb`).
  - Windows **WSL 2** bridge (`wsl.exe` spawning + Windows ↔ WSL path translation).

---

## 2. Automated CI Matrix (GitHub Actions)

Every pull request runs on a 3-OS GitHub Actions matrix:

| Runner | Targets & Checks |
| :--- | :--- |
| `macos-latest` | `cargo check`, `cargo clippy`, `cargo test`, headless mock ACP & PTY integration tests, Metal compile check |
| `windows-latest` | `cargo check`, `cargo clippy`, `cargo test`, headless mock ACP & ConPTY integration tests, DirectX 11 compile check |
| `ubuntu-latest` | `cargo check`, `cargo clippy`, `cargo test`, headless mock ACP & Unix PTY integration tests, `wgpu` compile check |

### Required PR Gates
1. Formatting (`cargo fmt --check`) and lints (`cargo clippy --all-targets -- -D warnings`).
2. Unit tests across all workspace crates.
3. Headless integration tests against mock ACP and mock PTY agent binaries.
4. No unpinned `gpui` / `gpui-kit` drift without an explicit lockfile review.

---

## 3. Headless Integration Test Harness

To test agent workflows deterministically in CI without external LLM accounts or API keys:
- **Mock ACP Agent:** A lightweight Rust test binary speaking JSON-RPC over `stdin`/`stdout` that emits scripted chat turns, tool-call events, file reads, and diff proposals.
- **Mock PTY Agent:** A lightweight CLI binary spawned inside `portable-pty` that simulates interactive TUI output and file edits, verifying both Unix PTY and Windows ConPTY behavior.
- **Provenance Verification Tests:** Automated scenarios validating that `cobalt-provenance` accurately distinguishes agent-attributed edits, incremental manual edits, and unattributed bulk inserts.

---

## 4. Packaging, Signing & Release Pipeline

Release builds are automated via GitHub Actions using `cargo-packager`:

| Platform | Artifact Format | Signing / Trust Mechanism |
| :--- | :--- | :--- |
| **macOS** | `.dmg` | Apple Developer ID signing + Apple notarization |
| **Windows** | `.msi` / `.exe` | Microsoft Azure Artifact Signing |
| **Linux** | `.AppImage` / `.deb` | Cryptographic signature + SHA-256 checksums |

After signing, the release workflow publishes signed update manifests consumed by `cobalt-updater`.
