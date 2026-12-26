//! The question about text that was typed on the Text tab and not applied.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, Window, div};

use super::SchemaScreen;
use crate::theme::Look;

/// The tables whose typed text is kept until Apply or Revert. A new one is not kept past this.
pub const DRAFTS_MAX: usize = 256;

/// The text typed on the Text tab and not applied.
#[derive(Default)]
pub struct Typed {
    /// The table whose text the editor holds.
    pub of: Option<String>,
    /// The text of the table that the editor text was typed on.
    pub base: String,
    /// The text typed for tables that are not in the editor, by name.
    pub drafts: std::collections::BTreeMap<String, Draft>,
    /// The project that `drafts` belong to.
    pub project: Option<String>,
}

impl Typed {
    /// Keeps the text typed for a table that leaves the editor. The words say that it is let go,
    /// when too many tables have such text.
    pub fn keep(&mut self, table: String, text: String) -> Option<String> {
        if self.drafts.len() >= DRAFTS_MAX {
            return Some(format!(
                "The text that you typed for {table} was let go: {DRAFTS_MAX} other tables have text that is not applied."
            ));
        }
        let base = self.base.clone();
        self.drafts.insert(table, Draft { text, base });
        None
    }

    /// Counts `text` as applied to `table`, once the engine took it. `shown` is what the editor
    /// holds by then: a text that was put back meanwhile has nothing typed in it.
    pub fn applied(&mut self, table: &str, text: String, shown: &str) {
        if self.of.as_deref() == Some(table) {
            if shown != self.base {
                self.base = text;
            }
        } else if let Some(draft) = self.drafts.get_mut(table) {
            if draft.text == text {
                self.drafts.remove(table);
            } else {
                draft.base = text;
            }
        }
    }
}

/// Text typed for a table that is not in the editor now.
pub struct Draft {
    pub text: String,
    /// The text of the table that it was typed on.
    pub base: String,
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

/// Asks before typed text replaces a table that changed after the text was typed. **Replace**
/// applies the text; **Cancel** leaves it in the editor.
pub fn ask_replace_newer(
    window: &mut Window,
    cx: &mut App,
    screen: Entity<SchemaScreen>,
    table: &str,
) {
    let text = SharedString::from(format!(
        "{table} changed after you typed. Your text would undo that change."
    ));
    let title = SharedString::from(format!("Replace {table}?"));
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let screen = screen.clone();
        let cancel = Button::new("text-cancel")
            .label("Cancel")
            .ghost()
            .on_click(|_, window: &mut Window, cx: &mut App| window.close_dialog(cx));
        let replace = Button::new("text-replace")
            .label("Replace")
            .danger()
            .on_click(move |_, window: &mut Window, cx: &mut App| {
                screen.update(cx, |screen, cx| screen.apply_text_now(cx));
                window.close_dialog(cx);
            });
        dialog
            .title(title.clone())
            .w(look.grid(120))
            .child(
                div()
                    .id("text-newer-text")
                    .test_support()
                    .aria_label(text.clone())
                    .text_sm()
                    .child(text.clone()),
            )
            .footer(DialogFooter::new().child(cancel).child(replace))
    });
}
