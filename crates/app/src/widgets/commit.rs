//! The small dialog that makes a version of the working copy.

use std::cell::Cell;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Focusable as _, Window, div};

use crate::session::Session;
use crate::theme::Look;
use crate::widgets::caption;

/// Opens the dialog. It commits when the message is not empty.
pub fn open(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    let changed = session
        .read(cx)
        .project
        .as_ref()
        .map_or(0, |p| p.changed_objects);
    let message = cx.new(|cx| InputState::new(window, cx).placeholder("What changed"));
    let tag = cx.new(|cx| InputState::new(window, cx).placeholder("Optional, such as v2"));
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            message.focus_handle(cx).focus(window, cx);
        }
        let look = *Look::global(cx);
        let message_ok = message.clone();
        let tag_ok = tag.clone();
        let session = session.clone();
        dialog
            .title("Commit")
            .w(look.grid(110))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(3))
                    .child(div().text_sm().text_color(look.c(|p| p.text_muted)).child(
                        match changed {
                            1 => "1 object changed.".to_string(),
                            n => format!("{n} objects changed."),
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(look.grid(1))
                            .child(caption("Message", cx))
                            .child(
                                Input::new(&message)
                                    .id("commit-message")
                                    .aria_label("Message"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(look.grid(1))
                            .child(caption("Tag", cx))
                            .child(Input::new(&tag).id("commit-tag").aria_label("Tag")),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|button| button.label("Cancel").ghost()))
                    .child(
                        DialogAction::new()
                            .child(Button::new("commit-ok").label("Commit").primary()),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let text = message_ok.read(cx).value().trim().to_string();
                if text.is_empty() {
                    return false;
                }
                let tag = tag_ok.read(cx).value().trim().to_string();
                let tag = (!tag.is_empty()).then_some(tag);
                session.update(cx, |session, cx| session.commit(text, tag, cx));
                true
            })
    });
}
