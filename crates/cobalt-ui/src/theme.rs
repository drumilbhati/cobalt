//! Centralized Cobalt design system tokens: colors, typography, spacing,
//! radii, layout dimensions, reusable hairline primitives, and `gpui-kit`
//! `Theme` synchronization.
//!
//! Aesthetic: sleek, minimal, flat technical dark-mode engineering workstation
//! inspired by Zed, Linear, and Raycast. Zero shadows, zero glassmorphism,
//! zero purple/indigo gradients.

use std::sync::Arc;

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// Core Cobalt dark-mode color palette.
pub mod colors {
    use gpui_kit::*;

    /// Deepest app chrome canvas (`#090A0D`): top bar, status bar, auth backdrop, rail chrome.
    #[inline]
    pub fn bg_chrome() -> Hsla {
        rgb(0x090A0D).into()
    }

    /// Primary workspace canvas (`#0E1015`): editor, split diff, problem spec, auth frame.
    #[inline]
    pub fn bg_workspace() -> Hsla {
        rgb(0x0E1015).into()
    }

    /// Elevated panels, secondary controls, dropdowns, modals, active line tint (`#14171F`).
    #[inline]
    pub fn bg_elevated() -> Hsla {
        rgb(0x14171F).into()
    }

    /// Subtle hover / active row background (`#1B1F2A`).
    #[inline]
    pub fn bg_hover() -> Hsla {
        rgb(0x1B1F2A).into()
    }

    /// Structural `1px` hairline dividers (`#222633`).
    #[inline]
    pub fn border_subtle() -> Hsla {
        rgb(0x222633).into()
    }

    /// Focused pane or interactive hover border (`#32384A`).
    #[inline]
    pub fn border_focus() -> Hsla {
        rgb(0x32384A).into()
    }

    /// Primary text (`#ECEFF4`).
    #[inline]
    pub fn text_primary() -> Hsla {
        rgb(0xECEFF4).into()
    }

    /// Secondary text / inactive tabs (`#949BA8`).
    #[inline]
    pub fn text_secondary() -> Hsla {
        rgb(0x949BA8).into()
    }

    /// Muted metadata / line numbers / placeholders (`#5E6573`).
    #[inline]
    pub fn text_muted() -> Hsla {
        rgb(0x5E6573).into()
    }

    /// Cobalt Blue primary action fill & active focus ring (`#3B82F6`).
    #[inline]
    pub fn accent() -> Hsla {
        rgb(0x3B82F6).into()
    }

    /// Cobalt Blue hover fill (`#2563EB`).
    #[inline]
    pub fn accent_hover() -> Hsla {
        rgb(0x2563EB).into()
    }

    /// Cobalt Blue pressed fill (`#1D4ED8`).
    #[inline]
    pub fn accent_active() -> Hsla {
        rgb(0x1D4ED8).into()
    }

    /// Selected item tint (`rgba(59, 130, 246, 0.14)`).
    #[inline]
    pub fn accent_tint() -> Hsla {
        rgba(0x3B82F624).into()
    }

    /// Text on Cobalt Blue primary fills (`#ECEFF4`).
    #[inline]
    pub fn accent_foreground() -> Hsla {
        rgb(0xECEFF4).into()
    }

    /// Semantic pass indicator (`#22C55E`).
    #[inline]
    pub fn pass() -> Hsla {
        rgb(0x22C55E).into()
    }

    /// Semantic warning indicator (`#EAB308`).
    #[inline]
    pub fn warning() -> Hsla {
        rgb(0xEAB308).into()
    }

    /// Semantic error / failure indicator (`#EF4444`).
    #[inline]
    pub fn error() -> Hsla {
        rgb(0xEF4444).into()
    }

    /// Subtle pass tint for inline diff additions / badges (`rgba(34, 197, 94, 0.14)`).
    #[inline]
    pub fn pass_tint() -> Hsla {
        rgba(0x22C55E24).into()
    }

    /// Subtle error tint for inline diff deletions / error banners (`rgba(239, 68, 68, 0.14)`).
    #[inline]
    pub fn error_tint() -> Hsla {
        rgba(0xEF444424).into()
    }
}

/// Strict `4px` spacing grid (`4, 8, 12, 16, 20, 24px`).
pub mod space {
    use gpui_kit::{px, Pixels};

    pub const S1: Pixels = px(4.);
    pub const S2: Pixels = px(8.);
    pub const S3: Pixels = px(12.);
    pub const S4: Pixels = px(16.);
    pub const S5: Pixels = px(20.);
    pub const S6: Pixels = px(24.);
}

/// Corner radii tokens: `0px` for docked panes, `4px`–`6px` for controls & inputs.
pub mod radius {
    use gpui_kit::{px, Pixels};

    pub const NONE: Pixels = px(0.);
    pub const SM: Pixels = px(4.);
    pub const MD: Pixels = px(6.);
}

/// Disciplined typography sizes & OpenType tabular numeral support.
pub mod type_scale {
    use super::*;

    pub const BODY: Pixels = px(13.);
    pub const CONTROL: Pixels = px(12.);
    pub const SECTION_HEADER: Pixels = px(14.);
    pub const CODE: Pixels = px(13.);
    pub const META: Pixels = px(11.);

    /// Enables OpenType `tnum` (tabular figures) for timers, counts, and diff stats.
    pub fn tabular_nums() -> FontFeatures {
        FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
    }
}

/// Structural workstation layout proportions (`4px` grid aligned).
pub mod layout {
    use gpui_kit::{px, Pixels};

    pub const TOP_BAR_H: Pixels = px(36.);
    pub const PANEL_HEADER_H: Pixels = px(32.);
    pub const BREADCRUMB_H: Pixels = px(24.);
    pub const STATUS_BAR_H: Pixels = px(24.);

    /// ~20% of 1440px default window width, clamped `min 220px`.
    pub const LEFT_RAIL_WIDTH: Pixels = px(288.);
    pub const LEFT_RAIL_MIN: Pixels = px(220.);
    pub const LEFT_RAIL_MAX: Pixels = px(420.);

    /// ~28% of 1440px default window width, clamped `min 320px`.
    pub const RIGHT_PANE_WIDTH: Pixels = px(404.);
    pub const RIGHT_PANE_MIN: Pixels = px(320.);
    pub const RIGHT_PANE_MAX: Pixels = px(640.);

    pub const CONSOLE_HEIGHT: Pixels = px(180.);
    pub const CONSOLE_MIN: Pixels = px(108.);
    pub const CONSOLE_MAX: Pixels = px(380.);
}

/// Renders the minimal periodic-tile brand mark (`Co` with subtle atomic number `27`).
pub fn periodic_tile_mark() -> impl IntoElement {
    div()
        .w(px(24.))
        .h(px(24.))
        .flex_shrink_0()
        .relative()
        .rounded(radius::SM)
        .bg(colors::bg_elevated())
        .border_1()
        .border_color(colors::border_focus())
        .child(
            div()
                .absolute()
                .top(px(1.))
                .right(px(2.))
                .text_size(px(7.))
                .line_height(px(8.))
                .font_features(type_scale::tabular_nums())
                .text_color(colors::text_muted())
                .child("27"),
        )
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .pt(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors::accent())
                .child("Co"),
        )
}

/// Compact vertical `1px` hairline divider for toolbars and status bars.
pub fn vertical_divider(height_px: f32) -> impl IntoElement {
    div()
        .w(px(1.))
        .h(px(height_px))
        .flex_shrink_0()
        .bg(colors::border_subtle())
}

/// Applies Cobalt's centralized dark-mode tokens onto `gpui-kit`'s global `Theme`.
///
/// Must be called after `gpui_kit::init(cx)` on application startup so all
/// built-in widgets (`Editor`, `Diff`, `TabBar`, `Tree`, `Input`, `Button`,
/// `Scrollbar`, and `Resizable` dividers) share the exact same luminance
/// hierarchy, `1px` borders, `0px` window/dock radius, and flat zero-shadow style.
pub fn apply_cobalt_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);

    let preferred_mono = resolve_preferred_mono_font(cx);

    Theme::update(cx, |theme| {
        theme.mode = ThemeMode::Dark;
        theme.shadow = false;
        theme.focus_ring = false;
        theme.radius = radius::SM;
        theme.radius_lg = radius::MD;
        theme.window_radius = radius::NONE;
        theme.font_size = type_scale::BODY;
        theme.mono_font_size = type_scale::CODE;
        if let Some(mono) = preferred_mono {
            theme.mono_font_family = mono;
        }

        let c = &mut theme.colors;
        c.background = colors::bg_workspace();
        c.foreground = colors::text_primary();

        c.secondary = colors::bg_chrome();
        c.secondary_hover = colors::bg_hover();
        c.secondary_active = colors::border_subtle();
        c.secondary_foreground = colors::text_primary();

        c.muted = colors::bg_elevated();
        c.muted_foreground = colors::text_secondary();

        c.accent = colors::bg_hover();
        c.accent_foreground = colors::text_primary();

        c.primary = colors::accent();
        c.primary_hover = colors::accent_hover();
        c.primary_active = colors::accent_active();
        c.primary_foreground = colors::accent_foreground();

        c.button = colors::bg_elevated();
        c.button_hover = colors::bg_hover();
        c.button_active = colors::border_subtle();
        c.button_foreground = colors::text_primary();

        c.button_primary = colors::accent();
        c.button_primary_hover = colors::accent_hover();
        c.button_primary_active = colors::accent_active();
        c.button_primary_foreground = colors::accent_foreground();

        c.button_secondary = colors::bg_elevated();
        c.button_secondary_hover = colors::bg_hover();
        c.button_secondary_active = colors::border_subtle();
        c.button_secondary_foreground = colors::text_primary();

        c.border = colors::border_subtle();
        c.input = colors::border_subtle();
        c.ring = colors::accent();
        c.caret = colors::accent();
        c.drag_border = colors::accent();
        c.drop_target = colors::accent_tint();
        c.selection = colors::accent_tint();

        c.popover = colors::bg_elevated();
        c.popover_foreground = colors::text_primary();

        c.sidebar = colors::bg_chrome();
        c.sidebar_foreground = colors::text_secondary();
        c.sidebar_border = colors::border_subtle();
        c.sidebar_accent = colors::bg_hover();
        c.sidebar_accent_foreground = colors::text_primary();
        c.sidebar_primary = colors::accent();
        c.sidebar_primary_foreground = colors::accent_foreground();

        c.tab_bar = colors::bg_chrome();
        c.tab_bar_segmented = colors::bg_elevated();
        c.tab = rgba(0x00000000).into();
        c.tab_foreground = colors::text_secondary();
        c.tab_active = colors::bg_workspace();
        c.tab_active_foreground = colors::text_primary();

        c.list = colors::bg_chrome();
        c.list_head = colors::bg_chrome();
        c.list_even = colors::bg_chrome();
        c.list_hover = colors::bg_hover();
        c.list_active = colors::accent_tint();
        c.list_active_border = colors::accent();
        c.list_highlight_foreground = colors::accent();

        c.table = colors::bg_workspace();
        c.table_head = colors::bg_chrome();
        c.table_head_foreground = colors::text_secondary();
        c.table_even = colors::bg_workspace();
        c.table_hover = colors::bg_hover();
        c.table_active = colors::accent_tint();
        c.table_active_border = colors::accent();
        c.table_row_border = colors::border_subtle();

        c.title_bar = colors::bg_chrome();
        c.title_bar_border = colors::border_subtle();
        c.status_bar = colors::bg_chrome();
        c.status_bar_border = colors::border_subtle();

        c.scrollbar = rgba(0x00000000).into();
        c.scrollbar_thumb = colors::border_focus();
        c.scrollbar_thumb_hover = colors::text_muted();

        c.link = colors::accent();
        c.link_hover = colors::accent_hover();
        c.link_active = colors::accent_active();

        c.success = colors::pass();
        c.success_foreground = colors::accent_foreground();
        c.warning = colors::warning();
        c.warning_foreground = colors::bg_chrome();
        c.danger = colors::error();
        c.danger_foreground = colors::accent_foreground();
        c.info = colors::accent();
        c.info_foreground = colors::accent_foreground();

        c.group_box = colors::bg_elevated();
        c.group_box_foreground = colors::text_primary();
        c.description_list_label = colors::bg_elevated();
        c.description_list_label_foreground = colors::text_secondary();
        c.skeleton = colors::bg_elevated();
        c.switch = colors::border_focus();
        c.switch_thumb = colors::text_primary();
        c.progress_bar = colors::accent();
        c.slider_bar = colors::accent();
        c.slider_thumb = colors::text_primary();
        c.window_border = colors::border_subtle();

        let highlight = Arc::make_mut(&mut theme.highlight_theme);
        highlight.style.editor_background = Some(colors::bg_workspace());
        highlight.style.editor_gutter_background = Some(colors::bg_workspace());
        highlight.style.editor_foreground = Some(colors::text_primary());
        highlight.style.editor_active_line = Some(colors::bg_elevated());
        highlight.style.editor_line_number = Some(colors::text_muted());
        highlight.style.editor_active_line_number = Some(colors::text_secondary());
        highlight.style.editor_invisible = Some(colors::border_focus());
    });
}

fn resolve_preferred_mono_font(cx: &App) -> Option<SharedString> {
    let text_system = cx.text_system();
    let missing = text_system.resolve_font(&font("cobalt-nonexistent-font-probe"));
    let candidates = if cfg!(target_os = "macos") {
        ["JetBrains Mono", "SF Mono", "Menlo"]
    } else if cfg!(target_os = "windows") {
        ["JetBrains Mono", "Cascadia Mono", "Consolas"]
    } else {
        ["JetBrains Mono", "DejaVu Sans Mono", "Noto Sans Mono"]
    };
    for name in candidates {
        if text_system.resolve_font(&font(name)) != missing {
            return Some(SharedString::from(name));
        }
    }
    None
}

/// Applies flat secondary control styling when explicit hairline buttons are needed.
#[inline]
pub fn muted_text_color(cx: &App) -> Hsla {
    let _ = cx.theme();
    colors::text_muted()
}
