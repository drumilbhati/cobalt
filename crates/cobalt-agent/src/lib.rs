//! Local AI CLI terminal runtime (`portable-pty` + `vt100`).
//!
//! Spawns unmodified local coding CLIs (`claude`, `codex`, `gemini`, `aider`,
//! `opencode`, `agy`, `agent`, or the user's shell) inside an isolated problem
//! workspace directory so provider credentials never leave the user's machine.

pub mod pty;
