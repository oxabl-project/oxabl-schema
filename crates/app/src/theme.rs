//! The colors, type scale and spacing of the window.

use std::sync::Arc;

use gpui_kit::component::highlighter::{HighlightTheme, ThemeStyle};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Pixels, Rgba, Window, WindowAppearance, px, rgb};
use serde::{Deserialize, Serialize};

#[cfg(windows)]
use gpui_kit::AppContext as _;

/// The smallest and largest text scale, in percent.
pub const SCALE_MIN: u16 = 70;
pub const SCALE_MAX: u16 = 200;
pub const SCALE_STEP: u16 = 10;

/// The size of the root text at 100 percent. Every length is a multiple of it.
const ROOT_PX: f32 = 16.0;

/// Whether the window uses the palettes of high contrast.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contrast {
    /// As the system says.
    #[default]
    System,
    High,
    Normal,
}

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
    /// The words of code: `.df` keywords, strings, numbers, comments, data
    /// types and constants.
    pub code_keyword: u32,
    pub code_string: u32,
    pub code_number: u32,
    pub code_comment: u32,
    pub code_type: u32,
    pub code_constant: u32,
}

/// How much of the change color, in thousandths, a changed line of a diff
/// shows, and a changed word on it, as the kit's diff view draws them.
const DIFF_LINE_ALPHA: u32 = 120;
const DIFF_WORD_ALPHA: u32 = 300;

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
            code_keyword: 0x312e81,
            code_string: 0x0f4a25,
            code_number: 0x7c2d12,
            code_comment: 0x45454d,
            code_type: 0x581c87,
            code_constant: 0x701a75,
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
            code_keyword: 0xc7d2fe,
            code_string: 0xbbf7d0,
            code_number: 0xfed7aa,
            code_comment: 0xd4d4da,
            code_type: 0xe9d5ff,
            code_constant: 0xf5d0fe,
        }
    }

    /// Black and white with strong edges, for a person who needs more contrast.
    #[must_use]
    pub const fn high_light() -> Palette {
        Palette {
            dark: false,
            background: 0xffffff,
            surface: 0xffffff,
            raised: 0xffffff,
            hover: 0xe6e6e6,
            selection: 0xc8dcff,
            border: 0x4d4d4d,
            border_strong: 0x000000,
            text: 0x000000,
            text_muted: 0x1a1a1a,
            text_faint: 0x2b2b2b,
            accent: 0x0000b8,
            accent_hover: 0x00007a,
            on_accent: 0xffffff,
            added: 0x004d00,
            changed: 0x5c3400,
            removed: 0x800000,
            problem: 0x7a0000,
            code_keyword: 0x00006b,
            code_string: 0x003d00,
            code_number: 0x5c1a00,
            code_comment: 0x262626,
            code_type: 0x3d0066,
            code_constant: 0x5c005c,
        }
    }

    #[must_use]
    pub const fn high_dark() -> Palette {
        Palette {
            dark: true,
            background: 0x000000,
            surface: 0x000000,
            raised: 0x000000,
            hover: 0x262626,
            selection: 0x002452,
            border: 0xb3b3b3,
            border_strong: 0xffffff,
            text: 0xffffff,
            text_muted: 0xf0f0f0,
            text_faint: 0xe0e0e0,
            accent: 0xffd60a,
            accent_hover: 0xffe666,
            on_accent: 0x000000,
            added: 0x8cff8c,
            changed: 0xffd166,
            removed: 0xffbdbd,
            problem: 0xffcccc,
            code_keyword: 0xc4d9ff,
            code_string: 0xb3ffb3,
            code_number: 0xffdcbd,
            code_comment: 0xe6e6e6,
            code_type: 0xeed6ff,
            code_constant: 0xffd6ff,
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
        pairs.extend(self.code_pairs());
        pairs
    }

    /// Every pair of a code color and a background of an editor or a diff.
    fn code_pairs(&self) -> Vec<(&'static str, u32, u32)> {
        let line = |color| blend(color, self.background, DIFF_LINE_ALPHA);
        let word = |color| blend(color, line(color), DIFF_WORD_ALPHA);
        let backgrounds = [
            self.background,
            self.surface,
            self.raised,
            self.selection,
            line(self.added),
            line(self.removed),
            word(self.added),
            word(self.removed),
        ];
        let texts = [
            ("text", self.text),
            ("code_keyword", self.code_keyword),
            ("code_string", self.code_string),
            ("code_number", self.code_number),
            ("code_comment", self.code_comment),
            ("code_type", self.code_type),
            ("code_constant", self.code_constant),
        ];
        let mut pairs = Vec::with_capacity(backgrounds.len() * texts.len());
        for back in backgrounds {
            for (name, fore) in texts {
                pairs.push((name, fore, back));
            }
        }
        pairs
    }

    #[must_use]
    pub fn color(value: u32) -> Hsla {
        rgb(value).into()
    }
}

/// `top` drawn over `back` with `alpha` thousandths of it showing.
#[must_use]
pub fn blend(top: u32, back: u32, alpha: u32) -> u32 {
    assert!(alpha <= 1000);
    let channel = |shift: u32| {
        let t = (top >> shift) & 0xff;
        let b = (back >> shift) & 0xff;
        (t * alpha + b * (1000 - alpha) + 500) / 1000
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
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
    pub contrast: Contrast,
    /// Whether the system asks for high contrast, when it says.
    pub system_high: bool,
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
    let (contrast, system_high) = cx
        .try_global::<Look>()
        .map_or((Contrast::System, false), |look| {
            (look.contrast, look.system_high)
        });
    let high = match contrast {
        Contrast::System => system_high,
        Contrast::High => true,
        Contrast::Normal => false,
    };
    let palette = match (dark, high) {
        (true, true) => Palette::high_dark(),
        (false, true) => Palette::high_light(),
        (true, false) => Palette::dark(),
        (false, false) => Palette::light(),
    };
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    Theme::update(cx, |theme| {
        project(theme, &palette, scale);
        theme.highlight_theme = code_theme(&palette);
    });
    cx.set_global(Look {
        appearance,
        scale,
        palette,
        contrast,
        system_high,
    });
}

/// Sets the choice of contrast, or what the system asks for, and applies it.
pub fn set_contrast(contrast: Option<Contrast>, system_high: Option<bool>, cx: &mut App) {
    let Some(look) = cx.try_global::<Look>().copied() else {
        return;
    };
    cx.set_global(Look {
        contrast: contrast.unwrap_or(look.contrast),
        system_high: system_high.unwrap_or(look.system_high),
        ..look
    });
    apply(look.appearance, look.scale, None, cx);
}

/// Reads whether the system asks for high contrast, and applies it when it does.
pub fn follow_system_contrast(cx: &mut App) {
    #[cfg(target_os = "linux")]
    cx.spawn(async move |cx| {
        use ashpd::desktop::settings::{Contrast as Asked, Settings};
        let settings = Settings::new().await.ok()?;
        let asked = settings.contrast().await.ok()?;
        let high = matches!(asked, Asked::High);
        cx.update(|cx| set_contrast(None, Some(high), cx));
        Some(())
    })
    .detach();
    #[cfg(windows)]
    {
        let task = cx.background_spawn(async move { windows_high_contrast() });
        cx.spawn(async move |cx| {
            let high = task.await;
            cx.update(|cx| set_contrast(None, Some(high), cx));
        })
        .detach();
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = cx;
}

/// The High Contrast switch of Windows, from its setting in the registry.
#[cfg(windows)]
fn windows_high_contrast() -> bool {
    const HIGH_CONTRAST_ON: u32 = 1;
    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Control Panel\Accessibility\HighContrast",
            "/v",
            "Flags",
        ])
        .output();
    let Ok(output) = output else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .last()
        .and_then(|flags| flags.parse::<u32>().ok())
        .is_some_and(|flags| flags & HIGH_CONTRAST_ON != 0)
}

/// The kit's highlight theme with the code colors of the palette.
fn code_theme(p: &Palette) -> Arc<HighlightTheme> {
    let base = if p.dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    let mut theme = (*base).clone();
    let style = |color: u32, italic: bool| -> Option<ThemeStyle> {
        let mut value = serde_json::json!({ "color": format!("#{color:06x}") });
        if italic {
            value["font_style"] = "italic".into();
        }
        serde_json::from_value(value).ok()
    };
    let syntax = &mut theme.style.syntax;
    syntax.keyword = style(p.code_keyword, false);
    syntax.string = style(p.code_string, false);
    syntax.number = style(p.code_number, false);
    syntax.comment = style(p.code_comment, true);
    syntax.comment_doc = style(p.code_comment, true);
    syntax.type_ = style(p.code_type, false);
    syntax.constant = style(p.code_constant, false);
    syntax.boolean = style(p.code_constant, false);
    Arc::new(theme)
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
