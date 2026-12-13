//! Embedded GPU-rendered PTY Terminal view for running local AI coding CLIs
//! (`claude`, `codex`, `gemini`, `aider`, `agy`, or the user's shell) directly
//! inside the active problem workspace directory.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    ActiveTheme as _, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{colors, layout, radius, space, type_scale};
use crate::{
    TerminalCliOption, TerminalColorDto, TerminalSnapshotDto, TerminalSpanDto, WorkspaceHandler,
};

const CELL_WIDTH_PX: f32 = 7.4;
const CELL_HEIGHT_PX: f32 = 16.0;

pub struct TerminalView {
    workspace_id: String,
    handler: Arc<dyn WorkspaceHandler>,
    focus_handle: FocusHandle,
    available_clis: Vec<TerminalCliOption>,
    active_cli_id: String,
    snapshot: Option<TerminalSnapshotDto>,
    last_generation: u64,
    scroll_offset: usize,
    rows: u16,
    cols: u16,
    error_message: Option<String>,
    _poll_task: Option<Task<()>>,
    _auto_prompt_task: Option<Task<()>>,
}

impl TerminalView {
    pub fn new(handler: Arc<dyn WorkspaceHandler>, cx: &mut Context<Self>) -> Self {
        let available_clis = handler.list_available_clis();
        let active_cli_id = available_clis
            .iter()
            .find(|c| c.id != "shell")
            .or_else(|| available_clis.first())
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "shell".to_string());
        let focus_handle = cx.focus_handle();

        Self {
            workspace_id: String::new(),
            handler,
            focus_handle,
            available_clis,
            active_cli_id,
            snapshot: None,
            last_generation: 0,
            scroll_offset: 0,
            rows: 28,
            cols: 72,
            error_message: None,
            _poll_task: None,
            _auto_prompt_task: None,
        }
    }

    /// Returns `(label, is_running, has_error)` for the status bar indicator.
    pub fn status_summary(&self) -> (String, bool, bool) {
        let label = self
            .snapshot
            .as_ref()
            .map(|s| s.cli_label.clone())
            .or_else(|| {
                self.available_clis
                    .iter()
                    .find(|c| c.id == self.active_cli_id)
                    .map(|c| c.label.clone())
            })
            .unwrap_or_else(|| self.active_cli_id.clone());
        match &self.snapshot {
            Some(s) if s.exited => (label, false, true),
            Some(_) => (label, true, false),
            None => (label, false, self.error_message.is_some()),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn set_workspace_with_cli(
        &mut self,
        workspace_id: String,
        preferred_cli_id: Option<&str>,
        auto_send_line: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.available_clis = self.handler.list_available_clis();
        if let Some(pref) = preferred_cli_id.filter(|s| !s.is_empty()) {
            if self.available_clis.iter().any(|c| c.id == pref) {
                self.active_cli_id = pref.to_string();
            }
        }
        let same_ws = self.workspace_id == workspace_id && !workspace_id.is_empty();
        if !same_ws && !self.workspace_id.is_empty() {
            self.handler.terminal_close(&self.workspace_id);
        }
        self.workspace_id = workspace_id;
        self._auto_prompt_task = None;

        if !same_ws {
            self.snapshot = None;
            self.last_generation = 0;
            self.scroll_offset = 0;
            self.error_message = None;
            self._poll_task = None;

            if !self.workspace_id.is_empty() {
                let cli_id = self.active_cli_id.clone();
                self.launch_cli(&cli_id, cx);
            }
        }

        if let Some(prompt_line) = auto_send_line {
            let handler = self.handler.clone();
            let ws_id = self.workspace_id.clone();
            self._auto_prompt_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1300))
                    .await;
                let still_same = this
                    .read_with(cx, |view, _| view.workspace_id == ws_id)
                    .unwrap_or(false);
                if still_same {
                    let payload = format!("{prompt_line}\r");
                    let _ = handler.terminal_write(&ws_id, payload.as_bytes());
                }
            }));
        }
    }

    pub fn send_line(&self, line: &str) {
        if self.workspace_id.is_empty() {
            return;
        }
        let payload = format!("{line}\r");
        let _ = self
            .handler
            .terminal_write(&self.workspace_id, payload.as_bytes());
    }

    pub fn launch_cli(&mut self, cli_id: &str, cx: &mut Context<Self>) {
        if self.workspace_id.is_empty() {
            return;
        }
        self.active_cli_id = cli_id.to_string();
        self.scroll_offset = 0;
        self.last_generation = 0;
        match self
            .handler
            .terminal_start(&self.workspace_id, cli_id, self.rows, self.cols)
        {
            Ok(()) => {
                self.error_message = None;
                self.snapshot = self
                    .handler
                    .terminal_snapshot(&self.workspace_id, self.scroll_offset);
                self.start_poll_loop(cx);
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        let handler = self.handler.clone();
        let ws_id = self.workspace_id.clone();
        let task = cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            let scroll = match view.read_with(cx, |this, _| this.scroll_offset) {
                Ok(s) => s,
                Err(_) => break,
            };
            let snap = handler.terminal_snapshot(&ws_id, scroll);
            let should_continue = view.update(cx, |this, cx| {
                if this.workspace_id != ws_id {
                    return false;
                }
                if let Some(new_snap) = snap {
                    if new_snap.generation != this.last_generation || this.snapshot.is_none() {
                        this.last_generation = new_snap.generation;
                        this.snapshot = Some(new_snap);
                        cx.notify();
                    }
                }
                true
            });
            match should_continue {
                Ok(true) => {}
                _ => break,
            }
        });
        self._poll_task = Some(task);
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace_id.is_empty() {
            return;
        }
        let ks = &event.keystroke;
        let is_paste = (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"));
        let clipboard_text = if is_paste {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else {
            None
        };

        if let Some(bytes) = keystroke_to_pty_bytes(ks, clipboard_text) {
            if self.scroll_offset != 0 {
                self.scroll_offset = 0;
            }
            let _ = self.handler.terminal_write(&self.workspace_id, &bytes);
            cx.stop_propagation();
        }
    }

    fn handle_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta_y: f32 = match event.delta {
            ScrollDelta::Lines(pt) => pt.y,
            ScrollDelta::Pixels(pt) => f32::from(pt.y) / CELL_HEIGHT_PX,
        };
        if delta_y.abs() < 0.01 {
            return;
        }
        let step = (delta_y.abs().ceil() as usize).clamp(1, 8);
        let next = if delta_y > 0.0 {
            self.scroll_offset.saturating_add(step).min(2000)
        } else {
            self.scroll_offset.saturating_sub(step)
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            if !self.workspace_id.is_empty() {
                self.snapshot = self
                    .handler
                    .terminal_snapshot(&self.workspace_id, self.scroll_offset);
            }
            cx.notify();
        }
    }

    fn sync_size_from_bounds(&mut self, width_px: f32, height_px: f32) {
        let usable_w = (width_px - 16.0).max(160.0);
        let usable_h = (height_px - 16.0).max(96.0);
        let new_cols = (usable_w / CELL_WIDTH_PX).floor().clamp(24.0, 240.0) as u16;
        let new_rows = (usable_h / CELL_HEIGHT_PX).floor().clamp(8.0, 120.0) as u16;
        if (new_rows != self.rows || new_cols != self.cols) && !self.workspace_id.is_empty() {
            self.rows = new_rows;
            self.cols = new_cols;
            let _ = self
                .handler
                .terminal_resize(&self.workspace_id, new_rows, new_cols);
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let snap = self.snapshot.clone();
        let active_cli = self.active_cli_id.clone();
        let clis = self.available_clis.clone();
        let scroll_offset = self.scroll_offset;
        let view_weak = cx.entity().downgrade();

        let (status_label, status_color) = match &snap {
            Some(s) if s.exited => (
                s.exit_status
                    .clone()
                    .unwrap_or_else(|| "exited".to_string()),
                colors::error(),
            ),
            Some(_) => ("running".to_string(), colors::pass()),
            None => ("idle".to_string(), colors::text_muted()),
        };

        let active_chip_style = ButtonCustomVariant::new(cx)
            .color(colors::accent_tint())
            .foreground(colors::text_primary())
            .hover(colors::accent_tint())
            .active(colors::accent_tint());

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(colors::bg_workspace())
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .min_h(layout::PANEL_HEADER_H)
                    .px(space::S2)
                    .py(space::S1)
                    .gap(space::S1)
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .bg(colors::bg_chrome())
                    .border_b_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S1)
                            .flex_wrap()
                            .items_center()
                            .children(clis.into_iter().map(|cli| {
                                let is_active = cli.id == active_cli;
                                let cli_id = cli.id.clone();
                                let btn =
                                    Button::new(SharedString::from(format!("term-cli-{}", cli.id)))
                                        .xsmall()
                                        .rounded(radius::SM)
                                        .label(cli.label);
                                let btn = if is_active {
                                    btn.custom(active_chip_style)
                                } else {
                                    btn.ghost()
                                };
                                btn.on_click(cx.listener(move |this, _, window, cx| {
                                    this.launch_cli(&cli_id, cx);
                                    window.focus(&this.focus_handle, cx);
                                }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_center()
                            .child(
                                div()
                                    .h_flex()
                                    .gap(space::S1)
                                    .items_center()
                                    .child(div().size(px(6.)).rounded_full().bg(status_color))
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(type_scale::META)
                                            .text_color(colors::text_secondary())
                                            .child(status_label),
                                    ),
                            )
                            .when(scroll_offset > 0, |bar| {
                                bar.child(
                                    Button::new("term-scroll-bottom")
                                        .xsmall()
                                        .ghost()
                                        .rounded(radius::SM)
                                        .label(format!("↑{scroll_offset}"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.scroll_offset = 0;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("term-restart")
                                    .xsmall()
                                    .ghost()
                                    .rounded(radius::SM)
                                    .icon(IconName::RefreshCw)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let id = this.active_cli_id.clone();
                                        this.launch_cli(&id, cx);
                                        window.focus(&this.focus_handle, cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.error_message.clone(), |col, err| {
                col.child(
                    div()
                        .px(space::S3)
                        .py(space::S2)
                        .bg(colors::error_tint())
                        .border_b_1()
                        .border_color(colors::error())
                        .text_size(type_scale::CONTROL)
                        .text_color(colors::error())
                        .child(format!("Terminal error: {err}")),
                )
            })
            .child(
                div()
                    .id("cobalt-pty-surface")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .p(space::S2)
                    .bg(colors::bg_workspace())
                    .border_1()
                    .border_color(if is_focused {
                        colors::border_focus()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .track_focus(&self.focus_handle)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(Self::handle_key_down))
                    .on_scroll(cx.listener(Self::handle_scroll_wheel))
                    .child(
                        canvas(
                            move |bounds, _window, cx| {
                                let w = f32::from(bounds.size.width);
                                let h = f32::from(bounds.size.height);
                                let _ = view_weak.update(cx, |this, _| {
                                    this.sync_size_from_bounds(w, h);
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(render_terminal_screen(
                        snap.as_ref(),
                        is_focused,
                        cx.theme().mono_font_family.clone(),
                    )),
            )
    }
}

fn render_terminal_screen(
    snapshot: Option<&TerminalSnapshotDto>,
    is_focused: bool,
    mono_font: SharedString,
) -> impl IntoElement {
    let Some(snap) = snapshot else {
        return div()
            .v_flex()
            .size_full()
            .font_family(mono_font)
            .text_size(type_scale::CONTROL)
            .text_color(colors::text_muted())
            .child("Starting workspace terminal...")
            .into_any_element();
    };

    let show_cursor = snap.show_cursor;
    let cursor_row = snap.cursor_row as usize;
    let cursor_col = snap.cursor_col as usize;

    div()
        .v_flex()
        .size_full()
        .font_family(mono_font)
        .text_size(type_scale::CONTROL)
        .line_height(px(CELL_HEIGHT_PX))
        .children(snap.rows.iter().enumerate().map(|(row_idx, row)| {
            let row_has_cursor = show_cursor && row_idx == cursor_row;
            render_terminal_row(&row.spans, row_has_cursor, cursor_col, is_focused)
        }))
        .into_any_element()
}

fn render_terminal_row(
    spans: &[TerminalSpanDto],
    row_has_cursor: bool,
    cursor_col: usize,
    is_focused: bool,
) -> impl IntoElement {
    let mut flat_text = String::new();
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    let mut col_cursor = 0usize;

    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let span_chars = span.text.chars().count();
        let cursor_inside =
            row_has_cursor && cursor_col >= col_cursor && cursor_col < col_cursor + span_chars;

        if !cursor_inside {
            let start = flat_text.len();
            flat_text.push_str(&span.text);
            let end = flat_text.len();
            if let Some(style) = span_to_highlight_style(span) {
                highlights.push((start..end, style));
            }
        } else {
            let local_idx = cursor_col - col_cursor;
            let mut char_iter = span.text.char_indices();
            let split_start = char_iter
                .nth(local_idx)
                .map(|(i, _)| i)
                .unwrap_or(span.text.len());
            let split_end = span.text[split_start..]
                .chars()
                .next()
                .map(|c| split_start + c.len_utf8())
                .unwrap_or(split_start);

            let prefix = &span.text[..split_start];
            let cursor_ch = &span.text[split_start..split_end];
            let suffix = &span.text[split_end..];

            if !prefix.is_empty() {
                let s = flat_text.len();
                flat_text.push_str(prefix);
                let e = flat_text.len();
                if let Some(style) = span_to_highlight_style(span) {
                    highlights.push((s..e, style));
                }
            }
            if !cursor_ch.is_empty() {
                let s = flat_text.len();
                flat_text.push_str(cursor_ch);
                let e = flat_text.len();
                let cursor_style = if is_focused {
                    HighlightStyle {
                        color: Some(colors::bg_workspace()),
                        background_color: Some(colors::accent()),
                        ..Default::default()
                    }
                } else {
                    HighlightStyle {
                        background_color: Some(colors::accent_tint()),
                        ..Default::default()
                    }
                };
                highlights.push((s..e, cursor_style));
            }
            if !suffix.is_empty() {
                let s = flat_text.len();
                flat_text.push_str(suffix);
                let e = flat_text.len();
                if let Some(style) = span_to_highlight_style(span) {
                    highlights.push((s..e, style));
                }
            }
        }
        col_cursor += span_chars;
    }

    if flat_text.is_empty() {
        flat_text.push(' ');
    }

    div()
        .w_full()
        .h(px(CELL_HEIGHT_PX))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_color(colors::text_primary())
        .child(StyledText::new(flat_text).with_highlights(highlights))
}

fn span_to_highlight_style(span: &TerminalSpanDto) -> Option<HighlightStyle> {
    let mut fg = resolve_color(span.fg);
    let mut bg = resolve_color(span.bg);
    if span.inverse {
        let orig_fg = fg.unwrap_or_else(colors::text_primary);
        let orig_bg = bg.unwrap_or_else(colors::bg_workspace);
        fg = Some(orig_bg);
        bg = Some(orig_fg);
    }
    if fg.is_none() && bg.is_none() && !span.bold && !span.italic && !span.underline {
        return None;
    }
    Some(HighlightStyle {
        color: fg,
        background_color: bg,
        font_weight: span.bold.then_some(FontWeight::BOLD),
        font_style: span.italic.then_some(FontStyle::Italic),
        underline: span.underline.then(|| UnderlineStyle {
            thickness: px(1.),
            color: fg,
            wavy: false,
        }),
        ..Default::default()
    })
}

fn resolve_color(color: TerminalColorDto) -> Option<Hsla> {
    match color {
        TerminalColorDto::Default => None,
        TerminalColorDto::Rgb(r, g, b) => {
            let packed = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            Some(rgb(packed).into())
        }
        TerminalColorDto::Indexed(idx) => Some(ansi_256_color(idx).into()),
    }
}

fn ansi_256_color(idx: u8) -> Rgba {
    const ANSI16: [u32; 16] = [
        0x32384A, 0xEF4444, 0x22C55E, 0xEAB308, 0x3B82F6, 0x949BA8, 0x60A5FA, 0xCBD5E1, 0x5E6573,
        0xF87171, 0x4ADE80, 0xFACC15, 0x60A5FA, 0xE2E8F0, 0x93C5FD, 0xECEFF4,
    ];
    if idx < 16 {
        return rgb(ANSI16[idx as usize]);
    }
    if idx < 232 {
        let n = idx - 16;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        let to_byte = |v: u8| if v == 0 { 0u32 } else { 55 + v as u32 * 40 };
        let packed = (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b);
        return rgb(packed);
    }
    let gray = 8 + (idx - 232) as u32 * 10;
    rgb((gray << 16) | (gray << 8) | gray)
}

fn keystroke_to_pty_bytes(ks: &Keystroke, clipboard_text: Option<String>) -> Option<Vec<u8>> {
    if let Some(pasted) = clipboard_text {
        return Some(
            pasted
                .replace("\r\n", "\r")
                .replace('\n', "\r")
                .into_bytes(),
        );
    }

    if ks.modifiers.platform {
        return None;
    }

    if ks.modifiers.control {
        let key_lower = ks.key.to_ascii_lowercase();
        if key_lower.len() == 1 {
            let b = key_lower.as_bytes()[0];
            if b.is_ascii_lowercase() {
                return Some(vec![b - b'a' + 1]);
            }
            match b {
                b'[' => return Some(vec![0x1b]),
                b'\\' => return Some(vec![0x1c]),
                b']' => return Some(vec![0x1d]),
                b' ' => return Some(vec![0x00]),
                _ => {}
            }
        }
    }

    match ks.key.as_str() {
        "enter" => return Some(vec![b'\r']),
        "backspace" => return Some(vec![0x7f]),
        "tab" => {
            if ks.modifiers.shift {
                return Some(b"\x1b[Z".to_vec());
            }
            return Some(vec![b'\t']);
        }
        "escape" => return Some(vec![0x1b]),
        "up" => return Some(b"\x1b[A".to_vec()),
        "down" => return Some(b"\x1b[B".to_vec()),
        "right" => return Some(b"\x1b[C".to_vec()),
        "left" => return Some(b"\x1b[D".to_vec()),
        "home" => return Some(b"\x1b[H".to_vec()),
        "end" => return Some(b"\x1b[F".to_vec()),
        "delete" => return Some(b"\x1b[3~".to_vec()),
        "pageup" => return Some(b"\x1b[5~".to_vec()),
        "pagedown" => return Some(b"\x1b[6~".to_vec()),
        "space" => return Some(vec![b' ']),
        _ => {}
    }

    if let Some(ref ch) = ks.key_char {
        if !ch.is_empty() {
            if ks.modifiers.alt {
                let mut out = vec![0x1b];
                out.extend_from_slice(ch.as_bytes());
                return Some(out);
            }
            return Some(ch.as_bytes().to_vec());
        }
    }

    if ks.key.len() == 1 {
        let ch = if ks.modifiers.shift {
            ks.key.to_ascii_uppercase()
        } else {
            ks.key.clone()
        };
        if ks.modifiers.alt {
            let mut out = vec![0x1b];
            out.extend_from_slice(ch.as_bytes());
            return Some(out);
        }
        return Some(ch.into_bytes());
    }

    None
}
