//! The colors, type scale and spacing of the window.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Pixels, Rgba, Window, WindowAppearance, px, rgb};
use serde::{Deserialize, Serialize};

/// The smallest and largest text scale, in percent.
pub const SCALE_MIN: u16 = 70;
pub const SCALE_MAX: u16 = 200;
pub const SCALE_STEP: u16 = 10;

/// The size of the root text at 100 percent. Every length is a multiple of it.
const ROOT_PX: f32 = 16.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// One neutral ramp and one accent, as 0xRRGGBB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    /// The window.
    pub background: u32,
    /// Panels, the rail and the bars.
    pub surface: u32,
    /// Popovers, dialogs and the editing cell.
    pub raised: u32,
    pub hover: u32,
    pub selection: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub accent: u32,
    pub accent_hover: u32,
    /// Text on the accent.
    pub on_accent: u32,
    pub added: u32,
    pub changed: u32,
    pub removed: u32,
    pub problem: u32,
}

impl Palette {
    #[must_use]
    pub const fn light() -> Palette {
        Palette {
            dark: false,
            background: 0xfcfcfd,
            surface: 0xf5f5f7,
            raised: 0xffffff,
            hover: 0xececf0,
            selection: 0xe6e6fa,
            border: 0xe3e3e8,
            border_strong: 0xcbcbd3,
            text: 0x1b1b1f,
            text_muted: 0x55555f,
            text_faint: 0x60606b,
            accent: 0x4f46e5,
            accent_hover: 0x4338ca,
            on_accent: 0xffffff,
            added: 0x116b34,
            changed: 0x855000,
            removed: 0xb42323,
            problem: 0xb91c1c,
        }
    }

    #[must_use]
    pub const fn dark() -> Palette {
        Palette {
            dark: true,
            background: 0x111113,
            surface: 0x18181b,
            raised: 0x202024,
            hover: 0x27272c,
            selection: 0x2c2c48,
            border: 0x2a2a30,
            border_strong: 0x3d3d46,
            text: 0xececef,
            text_muted: 0xa6a6b0,
            text_faint: 0x9b9ba6,
            accent: 0x8b8cf8,
            accent_hover: 0xa5a6fa,
            on_accent: 0x111113,
            added: 0x4ade80,
            changed: 0xfbbf24,
            removed: 0xf87171,
            problem: 0xfca5a5,
        }
    }

    /// Every pair of a text color and a background that the window draws.
    #[must_use]
    pub fn text_pairs(&self) -> Vec<(&'static str, u32, u32)> {
        let backgrounds = [
            ("background", self.background),
            ("surface", self.surface),
            ("raised", self.raised),
            ("hover", self.hover),
            ("selection", self.selection),
        ];
        let texts = [
            ("text", self.text),
            ("text_muted", self.text_muted),
            ("text_faint", self.text_faint),
            ("accent", self.accent),
            ("added", self.added),
            ("changed", self.changed),
            ("removed", self.removed),
            ("problem", self.problem),
        ];
        let mut pairs = Vec::with_capacity(backgrounds.len() * texts.len() + 2);
        for (_, back) in backgrounds {
            for (name, fore) in texts {
                pairs.push((name, fore, back));
            }
        }
        pairs.push(("on_accent", self.on_accent, self.accent));
        pairs.push(("on_accent", self.on_accent, self.accent_hover));
        pairs
    }

    #[must_use]
    pub fn color(value: u32) -> Hsla {
        rgb(value).into()
    }
}

/// The WCAG contrast ratio of two colors, from 1 to 21.
#[must_use]
pub fn contrast(a: u32, b: u32) -> f32 {
    let (light, dark) = {
        let la = luminance(a);
        let lb = luminance(b);
        if la > lb { (la, lb) } else { (lb, la) }
    };
    (light + 0.05) / (dark + 0.05)
}

fn luminance(value: u32) -> f32 {
    let color: Rgba = rgb(value);
    let channel = |c: f32| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// The look that the person chose, as a global.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub appearance: Appearance,
    pub scale: u16,
    pub palette: Palette,
}

impl Global for Look {}

impl Look {
    #[must_use]
    pub fn global(cx: &App) -> &Look {
        cx.global::<Look>()
    }

    #[must_use]
    pub fn c(&self, value: fn(&Palette) -> u32) -> Hsla {
        Palette::color(value(&self.palette))
    }

    /// `n` steps of the 4 px grid at the current scale.
    #[must_use]
    pub fn grid(&self, n: u16) -> Pixels {
        px(4.0 * f32::from(n) * f32::from(self.scale) / 100.0)
    }
}

/// Puts the look in place and keeps the components in step with it.
pub fn apply(appearance: Appearance, scale: u16, window: Option<&Window>, cx: &mut App) {
    assert!((SCALE_MIN..=SCALE_MAX).contains(&scale));
    let dark = match appearance {
        Appearance::System => {
            let system = window.map_or_else(|| cx.window_appearance(), Window::appearance);
            matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            )
        }
        Appearance::Light => false,
        Appearance::Dark => true,
    };
    let palette = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    Theme::update(cx, |theme| project(theme, &palette, scale));
    cx.set_global(Look {
        appearance,
        scale,
        palette,
    });
}

fn project(theme: &mut Theme, p: &Palette, scale: u16) {
    let c = Palette::color;
    theme.font_size = px(ROOT_PX * f32::from(scale) / 100.0);
    theme.mono_font_size = px(13.0 * f32::from(scale) / 100.0);
    theme.radius = px(6.0);
    theme.radius_lg = px(8.0);
    theme.shadow = true;
    theme.focus_ring = true;
    let t = &mut theme.colors;
    t.background = c(p.background);
    t.foreground = c(p.text);
    t.border = c(p.border);
    t.input = c(p.border_strong);
    t.ring = c(p.accent);
    t.caret = c(p.text);
    t.selection = c(p.selection);
    t.muted = c(p.surface);
    t.muted_foreground = c(p.text_muted);
    t.accent = c(p.hover);
    t.accent_foreground = c(p.text);
    t.primary = c(p.accent);
    t.primary_hover = c(p.accent_hover);
    t.primary_active = c(p.accent_hover);
    t.primary_foreground = c(p.on_accent);
    t.secondary = c(p.surface);
    t.secondary_hover = c(p.hover);
    t.secondary_active = c(p.hover);
    t.secondary_foreground = c(p.text);
    t.popover = c(p.raised);
    t.popover_foreground = c(p.text);
    t.list = c(p.background);
    t.list_hover = c(p.hover);
    t.list_active = c(p.selection);
    t.list_active_border = c(p.accent);
    t.list_even = c(p.background);
    t.list_head = c(p.surface);
    t.table = c(p.background);
    t.table_head = c(p.surface);
    t.table_head_foreground = c(p.text_muted);
    t.table_hover = c(p.hover);
    t.table_active = c(p.selection);
    t.table_active_border = c(p.accent);
    t.table_even = c(p.background);
    t.table_row_border = c(p.border);
    t.tab = c(p.surface);
    t.tab_active = c(p.background);
    t.tab_active_foreground = c(p.text);
    t.tab_bar = c(p.surface);
    t.tab_foreground = c(p.text_muted);
    t.title_bar = c(p.surface);
    t.title_bar_border = c(p.border);
    t.status_bar = c(p.surface);
    t.status_bar_border = c(p.border);
    t.sidebar = c(p.surface);
    t.sidebar_border = c(p.border);
    t.sidebar_foreground = c(p.text);
    t.sidebar_accent = c(p.hover);
    t.sidebar_accent_foreground = c(p.text);
    t.danger = c(p.removed);
    t.danger_foreground = c(p.on_accent);
    t.warning = c(p.changed);
    t.success = c(p.added);
    t.link = c(p.accent);
    t.link_hover = c(p.accent_hover);
}
