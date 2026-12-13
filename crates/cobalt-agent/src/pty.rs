//! Cross-platform embedded PTY terminal engine (`portable-pty` + `vt100`).
//!
//! Spawns unmodified local shells or AI coding agent CLIs (`claude`, `codex`,
//! `gemini`, `aider`, `opencode`, `agy`, etc.) directly inside the active
//! problem workspace directory (`~/.cobalt/workspaces/<session-uuid>/`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tracing::debug;

const DEFAULT_SCROLLBACK_LEN: usize = 2000;

pub const SCAFFOLD_TRIGGER_LINE: &str = "Read .cobalt-scaffold.md in this directory and scaffold the starter repository now. Create PROBLEM.md, cobalt.problem.toml, starter source files, and failing public tests without implementing the solution.";

pub struct CustomPromptDetails<'a> {
    pub domain: &'a str,
    pub repo_shape: &'a str,
    pub failure_mode: &'a str,
    pub focus_areas: &'a [String],
    pub scenario_details: &'a str,
}

pub struct ScaffoldPromptSpec<'a> {
    pub topic_slug: &'a str,
    pub topic_title: &'a str,
    pub topic_category: &'a str,
    pub topic_summary: &'a str,
    pub archetype: &'a str,
    pub language: &'a str,
    pub difficulty: &'a str,
    pub time_limit_minutes: u32,
    pub custom: Option<CustomPromptDetails<'a>>,
}

/// Builds a structured `.cobalt-scaffold.md` instruction file for the candidate's
/// local AI CLI (`claude`, `codex`, `gemini`, `aider`, etc.) inside the empty workspace.
pub fn build_scaffold_prompt(spec: &ScaffoldPromptSpec<'_>) -> String {
    let ScaffoldPromptSpec {
        topic_slug,
        topic_title,
        topic_category,
        topic_summary,
        archetype,
        language,
        difficulty,
        time_limit_minutes,
        custom,
    } = spec;

    let custom_section = if let Some(details) = custom {
        let focus_bullets = if details.focus_areas.is_empty() {
            "- Follow idiomatic engineering standards and test key boundary cases.".to_string()
        } else {
            details
                .focus_areas
                .iter()
                .map(|area| format!("- {area}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let extra_req = if details.scenario_details.trim().is_empty() {
            "Infer concrete domain entities, realistic public API signatures, and subtle failure conditions matching the target domain and failure mode.".to_string()
        } else {
            details.scenario_details.trim().to_string()
        };
        format!(
            "\n## Concrete Custom Problem Specification\n\
             - **Target Domain / Subsystem:** {}\n\
             - **Repository Structure & Scale:** {}\n\
             - **Primary Bug / Gap to Embed in Starter:** {}\n\n\
             ### Required Invariants & Test Focus\n\
             {focus_bullets}\n\n\
             ### Scenario, Entities & Explicit Constraints\n\
             {extra_req}\n",
            details.domain, details.repo_shape, details.failure_mode,
        )
    } else {
        String::new()
    };

    format!(
        r#"# Cobalt Problem Scaffolding Instructions

You are scaffolding a realistic, repo-scale engineering assessment inside the current working directory.

## Target Topic
- **Topic Slug:** `{topic_slug}`
- **Title:** {topic_title}
- **Category:** {topic_category}
- **Archetype:** `{archetype}`
- **Language:** `{language}`
- **Difficulty:** `{difficulty}`
- **Suggested Time Limit:** {time_limit_minutes} minutes
- **Scope:** {topic_summary}
{custom_section}
## Strict Rules (DO NOT SPOIL)
1. Generate **ONLY the starter repository and public tests**.
2. **Do NOT implement the solution or fix the bug yourself.**
3. **Do NOT include solution code, spoilers, or step-by-step fix instructions inside `PROBLEM.md`.**
4. Leave the working directory cleanly buildable, with the public test suite compiling cleanly and **failing on at least one requirement** that the engineer must solve.

## Required Files
1. `PROBLEM.md`:
   - `# {topic_title}`
   - `## Context`: Realistic production system background matching the topic and target domain.
   - `## Task`: Concrete numbered engineering requirements, preserved public API contracts, and edge cases.
   - `## Constraints`: Performance, concurrency, API backward-compatibility, and exact command to run public tests.
2. `cobalt.problem.toml` (TOML manifest):
   ```toml
   id = "{topic_slug}"
   version = "0.1.0"
   title = "{topic_title}"
   archetype = "{archetype}"
   language = "{language}"
   time_limit_minutes = {time_limit_minutes}
   public_test_command = [...] # e.g. ["cargo", "test"] or ["pytest", "-q"] or ["go", "test", "./..."] or ["npm", "test"]
   ```
3. Language project manifest & starter code (`src/...`) matching the repository structure above, with realistic multi-module separation and an intentional bug/gap aligned with `{topic_title}` and `{difficulty}` difficulty.
4. Public tests (`tests/...` or idiomatic language test files) verifying correctness, invariants, and key edge cases, runnable via `public_test_command`.

After creating all files, run the public test command once to confirm the project compiles and the starter tests fail as intended, then stop immediately.
"#
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCli {
    pub id: String,
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
    pub available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalColor {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl From<vt100::Color> for TerminalColor {
    fn from(value: vt100::Color) -> Self {
        match value {
            vt100::Color::Default => Self::Default,
            vt100::Color::Idx(idx) => Self::Indexed(idx),
            vt100::Color::Rgb(r, g, b) => Self::Rgb(r, g, b),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    pub text: String,
    pub fg: TerminalColor,
    pub bg: TerminalColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRow {
    pub spans: Vec<TerminalSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub generation: u64,
    pub cli_id: String,
    pub cli_label: String,
    pub rows: Vec<TerminalRow>,
    pub rows_count: u16,
    pub cols_count: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub show_cursor: bool,
    pub exited: bool,
    pub exit_status: Option<String>,
}

/// Detects the user's default interactive shell plus popular local AI CLIs.
pub fn detect_local_clis() -> Vec<DetectedCli> {
    let mut clis = Vec::new();

    let (shell_prog, shell_label, shell_args) = default_shell_spec();
    clis.push(DetectedCli {
        id: "shell".to_string(),
        label: shell_label,
        program: shell_prog,
        args: shell_args,
        available: true,
    });

    let known_agents: &[(&str, &str, &str, &[&str])] = &[
        ("claude", "Claude Code", "claude", &[]),
        ("codex", "Codex", "codex", &[]),
        ("gemini", "Gemini CLI", "gemini", &[]),
        ("aider", "Aider", "aider", &[]),
        ("opencode", "OpenCode", "opencode", &[]),
        ("agy", "Antigravity", "agy", &[]),
        ("agent", "Cursor Agent", "agent", &[]),
    ];

    for (id, label, bin, args) in known_agents {
        if let Some(resolved) = find_executable(bin) {
            clis.push(DetectedCli {
                id: (*id).to_string(),
                label: (*label).to_string(),
                program: resolved.to_string_lossy().into_owned(),
                args: args.iter().map(|s| (*s).to_string()).collect(),
                available: true,
            });
        }
    }

    clis
}

fn default_shell_spec() -> (String, String, Vec<String>) {
    #[cfg(windows)]
    {
        if let Some(pwsh) = find_executable("pwsh") {
            return (
                pwsh.to_string_lossy().into_owned(),
                "PowerShell".to_string(),
                Vec::new(),
            );
        }
        ("cmd.exe".to_string(), "Shell".to_string(), Vec::new())
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/zsh".to_string());
        let label = format!(
            "Shell ({})",
            Path::new(&shell)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("shell")
        );
        (shell, label, vec!["-l".to_string()])
    }
}

/// Live PTY session backed by a `vt100::Parser` terminal screen.
pub struct PtySession {
    cli_id: String,
    cli_label: String,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    parser: Arc<Mutex<vt100::Parser>>,
    generation: Arc<AtomicU64>,
    last_output_ms: Arc<AtomicU64>,
    exited: Arc<AtomicBool>,
    exit_status: Arc<Mutex<Option<String>>>,
}

impl PtySession {
    pub fn spawn(workspace_root: &Path, cli: &DetectedCli, rows: u16, cols: u16) -> Result<Self> {
        let rows = rows.max(6);
        let cols = cols.max(20);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed opening PTY pair")?;

        let mut cmd = CommandBuilder::new(&cli.program);
        for arg in &cli.args {
            cmd.arg(arg);
        }
        cmd.cwd(workspace_root);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(path_val) = augmented_pty_path() {
            cmd.env("PATH", path_val);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed spawning `{}` in PTY", cli.program))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed cloning PTY master reader")?;
        let writer = Arc::new(Mutex::new(
            pair.master
                .take_writer()
                .context("failed acquiring PTY master writer")?,
        ));

        let nz_rows = NonZeroU16::new(rows).expect("rows clamped >= 6");
        let nz_cols = NonZeroU16::new(cols).expect("cols clamped >= 20");
        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            nz_rows,
            nz_cols,
            DEFAULT_SCROLLBACK_LEN,
        )));
        let generation = Arc::new(AtomicU64::new(1));
        let last_output_ms = Arc::new(AtomicU64::new(0));
        let exited = Arc::new(AtomicBool::new(false));
        let exit_status = Arc::new(Mutex::new(None));

        let child_arc: Arc<Mutex<Box<dyn Child + Send + Sync>>> = Arc::new(Mutex::new(child));

        let parser_bg = parser.clone();
        let writer_bg = writer.clone();
        let gen_bg = generation.clone();
        let out_ms_bg = last_output_ms.clone();
        let exited_bg = exited.clone();
        let exit_status_bg = exit_status.clone();
        let child_bg = child_arc.clone();
        let cli_label_bg = cli.label.clone();

        std::thread::Builder::new()
            .name(format!("cobalt-pty-{}", cli.id))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let dsr_pos = if let Ok(mut p) = parser_bg.lock() {
                                p.process(&buf[..n]);
                                buf[..n]
                                    .windows(4)
                                    .any(|w| w == b"\x1b[6n")
                                    .then(|| p.screen().cursor_position())
                            } else {
                                None
                            };
                            if let Some((row, col)) = dsr_pos {
                                if let Ok(mut w) = writer_bg.lock() {
                                    let reply = format!("\x1b[{};{}R", row + 1, col + 1);
                                    let _ = w.write_all(reply.as_bytes());
                                    let _ = w.flush();
                                }
                            }
                            out_ms_bg.store(now_epoch_ms(), Ordering::Relaxed);
                            gen_bg.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(_) => break,
                    }
                }
                let status_label = child_bg
                    .lock()
                    .ok()
                    .and_then(|mut c| c.try_wait().ok().flatten())
                    .map(|s| format!("exited ({s})"))
                    .unwrap_or_else(|| "exited".to_string());
                if let Ok(mut slot) = exit_status_bg.lock() {
                    *slot = Some(status_label);
                }
                exited_bg.store(true, Ordering::Relaxed);
                gen_bg.fetch_add(1, Ordering::Relaxed);
                debug!(cli = %cli_label_bg, "PTY reader exited");
            })
            .context("failed spawning PTY reader thread")?;

        Ok(Self {
            cli_id: cli.id.clone(),
            cli_label: cli.label.clone(),
            master: Arc::new(Mutex::new(pair.master)),
            writer,
            child: child_arc,
            parser,
            generation,
            last_output_ms,
            exited,
            exit_status,
        })
    }

    pub fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| anyhow!("PTY writer lock poisoned"))?;
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let rows = rows.max(6);
        let cols = cols.max(20);
        if let Ok(master) = self.master.lock() {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
        if let Ok(mut parser) = self.parser.lock() {
            let (cur_rows, cur_cols) = parser.screen().size();
            let nz_rows = NonZeroU16::new(rows).expect("rows clamped >= 6");
            let nz_cols = NonZeroU16::new(cols).expect("cols clamped >= 20");
            if cur_rows != nz_rows || cur_cols != nz_cols {
                parser.set_size(nz_rows, nz_cols);
                self.generation.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    pub fn snapshot(&self, scroll_offset: usize) -> TerminalSnapshot {
        let generation = self.generation.load(Ordering::Relaxed);
        let exited = self.exited.load(Ordering::Relaxed);
        let exit_status = self.exit_status.lock().ok().and_then(|g| g.clone());

        let Ok(mut parser) = self.parser.lock() else {
            return TerminalSnapshot {
                generation,
                cli_id: self.cli_id.clone(),
                cli_label: self.cli_label.clone(),
                rows: Vec::new(),
                rows_count: 0,
                cols_count: 0,
                cursor_row: 0,
                cursor_col: 0,
                show_cursor: false,
                exited,
                exit_status,
            };
        };

        parser.screen_mut().set_scrollback(scroll_offset);
        let screen = parser.screen();
        let (nz_rows, nz_cols) = screen.size();
        let rows_count = nz_rows.get();
        let cols_count = nz_cols.get();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let show_cursor = !screen.hide_cursor() && screen.scrollback() == 0 && !exited;

        let mut rows = Vec::with_capacity(rows_count as usize);
        for row_idx in 0..rows_count {
            let mut spans: Vec<TerminalSpan> = Vec::new();
            for col_idx in 0..cols_count {
                let Some(cell) = screen.cell(row_idx, col_idx) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let ch = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };
                let fg = TerminalColor::from(cell.fgcolor());
                let bg = TerminalColor::from(cell.bgcolor());
                let bold = cell.bold();
                let italic = cell.italic();
                let underline = cell.underline();
                let inverse = cell.inverse();

                if let Some(last) = spans.last_mut() {
                    if last.fg == fg
                        && last.bg == bg
                        && last.bold == bold
                        && last.italic == italic
                        && last.underline == underline
                        && last.inverse == inverse
                    {
                        last.text.push_str(ch);
                        continue;
                    }
                }
                spans.push(TerminalSpan {
                    text: ch.to_string(),
                    fg,
                    bg,
                    bold,
                    italic,
                    underline,
                    inverse,
                });
            }
            rows.push(TerminalRow { spans });
        }

        // Restore live viewport after reading scrollback snapshot.
        if scroll_offset != 0 {
            parser.screen_mut().set_scrollback(0);
        }

        TerminalSnapshot {
            generation,
            cli_id: self.cli_id.clone(),
            cli_label: self.cli_label.clone(),
            rows,
            rows_count,
            cols_count,
            cursor_row,
            cursor_col,
            show_cursor,
            exited,
            exit_status,
        }
    }

    pub fn had_recent_output(&self, within: Duration) -> bool {
        let last = self.last_output_ms.load(Ordering::Relaxed);
        if last == 0 {
            return false;
        }
        let now = now_epoch_ms();
        now.saturating_sub(last) <= within.as_millis() as u64
    }

    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Manages one embedded PTY terminal session per open problem workspace.
#[derive(Clone, Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, Arc<PtySession>>>>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list_clis(&self) -> Vec<DetectedCli> {
        detect_local_clis()
    }

    pub fn start_session(
        &self,
        workspace_id: &str,
        workspace_root: &Path,
        cli_id: &str,
        rows: u16,
        cols: u16,
    ) -> Result<()> {
        let clis = detect_local_clis();
        let cli = clis
            .iter()
            .find(|c| c.id == cli_id)
            .or_else(|| clis.first())
            .ok_or_else(|| anyhow!("no shell or CLI available to launch"))?;

        let session = Arc::new(PtySession::spawn(workspace_root, cli, rows, cols)?);
        let prev = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("PTY manager lock poisoned"))?
            .insert(workspace_id.to_string(), session);
        if let Some(old) = prev {
            old.kill();
        }
        Ok(())
    }

    pub fn write_bytes(&self, workspace_id: &str, bytes: &[u8]) -> Result<()> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("PTY manager lock poisoned"))?
            .get(workspace_id)
            .cloned()
            .ok_or_else(|| anyhow!("no active terminal for workspace `{workspace_id}`"))?;
        session.write_bytes(bytes)
    }

    pub fn resize(&self, workspace_id: &str, rows: u16, cols: u16) -> Result<()> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("PTY manager lock poisoned"))?
            .get(workspace_id)
            .cloned();
        if let Some(s) = session {
            s.resize(rows, cols)?;
        }
        Ok(())
    }

    pub fn snapshot(&self, workspace_id: &str, scroll_offset: usize) -> Option<TerminalSnapshot> {
        let session = self.sessions.lock().ok()?.get(workspace_id).cloned()?;
        Some(session.snapshot(scroll_offset))
    }

    pub fn had_recent_output(&self, workspace_id: &str, within: Duration) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|map| map.get(workspace_id).cloned())
            .is_some_and(|s| s.had_recent_output(within))
    }

    pub fn close_session(&self, workspace_id: &str) {
        if let Ok(mut map) = self.sessions.lock() {
            if let Some(old) = map.remove(workspace_id) {
                old.kill();
            }
        }
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn augmented_pty_path() -> Option<std::ffi::OsString> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
        dirs.push(home.join("go").join("bin"));
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&existing) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    std::env::join_paths(dirs).ok()
}

fn find_executable(program: &str) -> Option<PathBuf> {
    let direct = Path::new(program);
    if direct.components().count() > 1 && is_executable_file(direct) {
        return Some(direct.to_path_buf());
    }
    let mut search_dirs = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        search_dirs.extend(std::env::split_paths(&path_var));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        search_dirs.push(home.join(".local").join("bin"));
        search_dirs.push(home.join(".cargo").join("bin"));
        search_dirs.push(home.join("go").join("bin"));
    }
    #[cfg(target_os = "macos")]
    {
        search_dirs.push(PathBuf::from("/opt/homebrew/bin"));
        search_dirs.push(PathBuf::from("/usr/local/bin"));
    }
    for dir in search_dirs {
        let candidate = dir.join(program);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{program}.exe"));
            if is_executable_file(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawns_shell_in_workspace_dir_and_executes_command() {
        let dir = tempfile::tempdir().unwrap();
        let manager = PtyManager::new();
        manager
            .start_session("ws-pty-test", dir.path(), "shell", 24, 80)
            .unwrap();

        std::thread::sleep(Duration::from_millis(150));
        manager
            .write_bytes("ws-pty-test", b"echo COBALT_PTY_OK\r\n")
            .unwrap();

        let mut saw_marker = false;
        let mut cli_label = String::new();
        let mut last_text = String::new();
        let mut last_exited = false;
        for attempt in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if attempt == 30 && !saw_marker {
                let _ = manager.write_bytes("ws-pty-test", b"echo COBALT_PTY_OK\r\n");
            }
            if let Some(snap) = manager.snapshot("ws-pty-test", 0) {
                cli_label = snap.cli_label.clone();
                last_exited = snap.exited;
                last_text = snap
                    .rows
                    .iter()
                    .map(|r| r.spans.iter().map(|s| s.text.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n");
                if last_text.contains("COBALT_PTY_OK") {
                    saw_marker = true;
                    break;
                }
            }
        }

        assert!(
            saw_marker,
            "expected PTY output to contain COBALT_PTY_OK (exited={last_exited}):\n{last_text}"
        );
        assert!(manager.had_recent_output("ws-pty-test", Duration::from_secs(5)));

        // Regression test: scrolling back past screen height must never panic on underflow.
        let flood_cmd: &[u8] = if cfg!(windows) && cli_label == "PowerShell" {
            b"1..90 | ForEach-Object { \"LINE_$_\" }\r\n"
        } else if cfg!(windows) {
            b"for /L %i in (1,1,90) do @echo LINE_%i\r\n"
        } else {
            b"for i in $(seq 1 90); do echo LINE_$i; done\r"
        };
        manager.write_bytes("ws-pty-test", flood_cmd).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        let scrolled_mid = manager.snapshot("ws-pty-test", 50).unwrap();
        assert_eq!(scrolled_mid.rows.len(), 24);
        let scrolled_max = manager.snapshot("ws-pty-test", 2000).unwrap();
        assert_eq!(scrolled_max.rows.len(), 24);

        manager.close_session("ws-pty-test");
    }
}
