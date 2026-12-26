//! The question about text that was typed on the Text tab and not applied.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Window, div};

use super::SchemaScreen;
use crate::theme::Look;

/// The tables whose typed text is kept until Apply or Revert. A new one is not kept past this.
pub const DRAFTS_MAX: usize = 256;

/// The text typed on the Text tab and not applied.
#[derive(Default)]
pub struct Typed {
    /// The table whose text the editor holds.
    pub of: Option<String>,
    /// The text that the editor started from.
    pub base: String,
    /// The text typed for tables that are not in the editor, by name.
    pub drafts: std::collections::BTreeMap<String, String>,
    /// The project that `drafts` belong to.
    pub project: Option<String>,
}

/// What the question says.
const TEXT_UNSAVED: &str =
    "The text that you typed is not applied. Apply it on the Text tab, or lose it.";

/// Asks before text that was typed and not applied is lost. `Leave` lets it go; `then` runs
/// after it. The words are the title, the way to stay, and the way to leave.
pub fn ask_text_unsaved(
    window: &mut Window,
    cx: &mut App,
    screen: Entity<SchemaScreen>,
    words: (&'static str, &'static str, &'static str),
    then: impl Fn(&mut Window, &mut App) + 'static,
) {
    let (title, keep, leave) = words;
    let then = Rc::new(then);
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (screen, then) = (screen.clone(), then.clone());
        dialog
            .title(title)
            .w(look.grid(120))
            .child(
                div()
                    .id("text-unsaved-text")
                    .test_support()
                    .aria_label(TEXT_UNSAVED)
                    .text_sm()
                    .child(TEXT_UNSAVED),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(move |b| b.label(keep).ghost()))
                    .child(
                        DialogAction::new().child(Button::new("text-leave").label(leave).danger()),
                    ),
            )
            .on_ok(move |_, window, cx| {
                screen.update(cx, |screen, cx| screen.forget_text(cx));
                then(window, cx);
                true
            })
    });
}
