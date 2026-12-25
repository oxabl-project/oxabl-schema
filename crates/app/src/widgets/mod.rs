//! Small parts that every screen shares.

pub mod abl;
pub mod commit;
pub mod df_highlight;
pub mod format;
pub mod history;
pub mod palette;
pub mod review;
pub mod run_panel;
pub mod step_detail;
pub mod text_diff;
pub mod version_pick;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, Hsla, SharedString, div};
use oxabl_schema_api::{ChangeKind, FindingLevel};

use crate::theme::Look;

/// A small button with an icon only. `label` names it for a screen reader and
/// shows as its tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
}

/// One choice of a group of which one is on: outlined when on, so it shows
/// without color, and named as selected for a screen reader.
pub fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Button {
    let label = label.into();
    let button = Button::new(id)
        .small()
        .label(label.clone())
        .accessibility_label(label)
        .aria_selected(on)
        .toggled(on);
    if on { button.outline() } else { button.ghost() }
}

/// A mark of a change: a letter in a shape, so it reads without color.
pub fn change_mark(kind: ChangeKind, cx: &App) -> Div {
    let look = Look::global(cx);
    let (letter, color) = match kind {
        ChangeKind::Added => ("A", look.c(|p| p.added)),
        ChangeKind::Removed => ("D", look.c(|p| p.removed)),
        ChangeKind::Renamed => ("R", look.c(|p| p.accent)),
        ChangeKind::Changed => ("M", look.c(|p| p.changed)),
    };
    div()
        .flex_none()
        .w(look.grid(4))
        .h(look.grid(4))
        .rounded(look.grid(1))
        .border_1()
        .border_color(color)
        .text_color(color)
        .text_size(gpui_kit::rems(0.625))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(letter)
}

/// A mark of the level of a finding: a letter in a shape, so it reads without color.
pub fn level_mark(level: FindingLevel, cx: &App) -> Div {
    let look = Look::global(cx);
    let (letter, color) = match level {
        FindingLevel::Problem => ("!", look.c(|p| p.problem)),
        FindingLevel::Warning => ("W", look.c(|p| p.changed)),
        FindingLevel::Hint => ("i", look.c(|p| p.text_muted)),
    };
    div()
        .flex_none()
        .w(look.grid(4))
        .h(look.grid(4))
        .rounded(look.grid(1))
        .border_1()
        .border_color(color)
        .text_color(color)
        .text_size(gpui_kit::rems(0.625))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(letter)
}

/// The word of the level of a finding, for a screen reader.
#[must_use]
pub fn level_word(level: FindingLevel) -> &'static str {
    match level {
        FindingLevel::Problem => "Problem",
        FindingLevel::Warning => "Warning",
        FindingLevel::Hint => "Hint",
    }
}

/// What a lost connection says besides that it was lost.
#[must_use]
pub fn after_lost(why: &str) -> &str {
    why.strip_prefix("The connection was lost.")
        .unwrap_or(why)
        .trim()
}

/// The words of a change, for a screen reader.
#[must_use]
pub fn change_word(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "added",
        ChangeKind::Removed => "removed",
        ChangeKind::Renamed => "renamed",
        ChangeKind::Changed => "changed",
    }
}

/// A dot that says that an object has findings.
pub fn finding_dot(count: u32, cx: &App) -> Div {
    let look = Look::global(cx);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(look.grid(1))
        .text_xs()
        .text_color(look.c(|p| p.text_muted))
        .child(
            div()
                .w(look.grid(2))
                .h(look.grid(2))
                .rounded_full()
                .bg(look.c(|p| p.changed)),
        )
        .child(SharedString::from(count.to_string()))
}

/// A short muted line for an empty place.
pub fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    let look = Look::global(cx);
    div()
        .p(look.grid(4))
        .text_sm()
        .text_color(look.c(|p| p.text_muted))
        .child(text.into())
}

/// The small heading of a group of controls.
pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    let look = Look::global(cx);
    div()
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(look.c(|p| p.text_muted))
        .child(text.into())
}

/// A count with a separator between thousands, such as `80,000`.
#[must_use]
pub fn count(n: impl Into<u64>) -> String {
    let digits = n.into().to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A thin line between parts.
pub fn rule(color: Hsla) -> Div {
    div().flex_none().h_px().w_full().bg(color)
}
