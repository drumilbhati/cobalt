# Contributing to Cobalt

Thank you for contributing to **Cobalt**. This guide covers repository conventions, cross-OS expectations, and documentation practices.

## Prerequisites

- **Rust Toolchain (`rustup`):** Cobalt pins its toolchain in [`rust-toolchain.toml`](rust-toolchain.toml) (`stable`). Always use a `rustup`-managed toolchain rather than a system package-manager Rust install.
  - On macOS, if Homebrew's `rust` formula is installed, `/opt/homebrew/bin` may appear before `$HOME/.cargo/bin` in `PATH`, causing Cargo to invoke Homebrew's `rustc` instead of `rustup`'s. Either run `brew uninstall rust` or prepend `export PATH="$HOME/.cargo/bin:$PATH"` in your shell profile.
  - Verify your setup with `rustc --version` and confirm it matches `rustup show active-toolchain`.

## Guiding Principles

1. **Zero Credential Interception:** Never write code that reads, proxies, logs, or transmits third-party LLM provider OAuth tokens or API keys (`claude-code`, `codex`, `agy-acp`, etc.). See [Security & Compliance](docs/security/security-and-compliance.md).
2. **Isolate Unstable Dependencies:** `gpui` and `gpui-kit` are pre-1.0. Never import them directly into domain logic or feature views—route UI primitives through internal wrapper modules and keep versions pinned in `Cargo.lock`.
3. **ACP-First, PTY-Compatible:** New agent-facing features should target the structured `AgentTransport` ACP path first, with graceful degradation for PTY/ConPTY TUI agents.
4. **Never Trust Client-Side Grading:** Local test execution is strictly a developer UX convenience. Scoring logic and hidden tests must live exclusively in the remote air-gapped grading plane.
5. **Opt-In Proctoring Only:** All proctoring hooks must remain behind the `ProctorProvider` trait and disabled by default in B2C practice mode.

## Workflow

1. Create a feature branch from `main` using a descriptive prefix (`feat/`, `fix/`, `docs/`, `chore/`).
2. Keep pull requests focused on a single deliverable or bug fix.
3. Update relevant documentation in `docs/` alongside code changes.
4. For significant architectural choices, add an Architecture Decision Record in `docs/adr/` (see [ADR Index](docs/adr/README.md)).

## Cross-OS Expectations

Primary development happens on macOS (Apple Silicon), but Cobalt targets **macOS, Windows (native + WSL 2), and Linux**.

Before merging any PR that touches the desktop client:
- Ensure GitHub Actions CI passes on `macos-latest`, `windows-latest`, and `ubuntu-latest`.
- Ensure headless integration tests pass against mock ACP and mock PTY agent processes.
- Avoid OS-specific path assumptions (use `std::path::PathBuf` and route Windows/WSL path conversions through the WSL bridge module).
- Gate OS-specific code (`ProctorProvider`, ConPTY vs. Unix PTY) cleanly behind `#[cfg(target_os = "...")]`.

## Documentation Style

- Use clear headings, concise tables, and ASCII/Mermaid diagrams.
- Avoid duplicating normative specifications across files; link to the canonical doc instead.
