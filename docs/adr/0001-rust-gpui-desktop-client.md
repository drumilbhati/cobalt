# ADR 0001: Rust + GPUI + `gpui-kit` for Cross-Platform Desktop Client

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Cobalt requires a cross-platform desktop IDE experience (macOS, Windows, Linux) capable of rendering a multi-file rope-backed code editor, split diff views, Markdown problem briefs, structured agent panels, and an embedded terminal (`alacritty_terminal`) while coordinating low-latency filesystem watching (`notify`), git snapshots (`git2`), and async child-process I/O (`tokio`).

WebView-based frameworks (Electron, Tauri) introduce platform-specific WebView divergence, higher memory overhead, and awkward IPC boundaries when streaming high-frequency terminal output, rope editor state, and filesystem events.

## Decision

Build the Cobalt desktop client natively in **Rust** using **`zed-industries/gpui`** and **`gpui-kit`**, targeting:
- **Metal** on macOS
- **DirectX 11** on Windows
- **`wgpu`** on Linux

## Consequences

### Positive
- Consistent GPU-accelerated rendering across macOS, Windows, and Linux with zero WebView divergence.
- Single-language stack (Rust) sharing data types directly between UI, `tokio` async I/O, `git2`, `notify`, and `alacritty_terminal`.
- Low memory footprint and native startup latency.

### Negative / Risks
- `gpui` and `gpui-kit` are **pre-1.0** and subject to upstream breaking API changes.
- Smaller third-party UI ecosystem compared to web-based frameworks.

## Mitigations

- Pin exact `gpui` and `gpui-kit` revisions in `Cargo.lock`.
- Isolate all direct `gpui` / `gpui-kit` usage behind an internal `cobalt-ui` wrapper crate so upstream API churn only affects a thin adapter layer rather than feature code.
