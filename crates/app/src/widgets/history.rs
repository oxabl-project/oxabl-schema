//! The versions where one table, sequence, field or index changed, newest
//! first, a page at a time.
//!
//! A screen makes a [`HistoryPanel`] once, calls [`HistoryPanel::show`] with
//! the object in view, and renders the entity.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, Entity, Role, SharedString, Window, div};
use oxabl_schema_api::{
    AttributeChange, ChangeKind, Command, ObjectName, ObjectVersion, Reply, VersionId,
};

use crate::session::Session;
use crate::theme::Look;
use crate::widgets::format::{ago, now_ms};
use crate::widgets::version_pick::first_line;
use crate::widgets::{change_mark, change_word, quiet};

/// The entries that one page asks for.
const PAGE: u32 = 30;
/// The most entries that the panel keeps.
const ENTRIES_MAX: usize = 3_000;
/// The most attributes that one entry shows.
const ATTRIBUTES_SHOWN: usize = 12;

pub struct HistoryPanel {
    session: Entity<Session>,
    object: Option<ObjectName>,
    entries: Vec<ObjectVersion>,
    next: Option<(VersionId, ObjectName)>,
    loading: bool,
    failure: Option<String>,
    request: u64,
}

impl HistoryPanel {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        HistoryPanel {
            session,
            object: None,
            entries: Vec::new(),
            next: None,
            loading: false,
            failure: None,
            request: 0,
        }
    }

    /// Shows the history of `object`, as the newest version names it.
    pub fn show(&mut self, object: Option<ObjectName>, cx: &mut Context<Self>) {
        if object == self.object {
            return;
        }
        self.object = object.clone();
        self.entries.clear();
        self.next = None;
        self.failure = None;
        if let Some(object) = object {
            self.load(object, None, cx);
        }
        cx.notify();
    }

    /// The entries shown so far, newest first.
    #[must_use]
    pub fn entries(&self) -> &[ObjectVersion] {
        &self.entries
    }

    fn more(&mut self, cx: &mut Context<Self>) {
        if let Some((before, object)) = self.next.take() {
            self.load(object, Some(before), cx);
        }
    }

    fn load(&mut self, object: ObjectName, before: Option<VersionId>, cx: &mut Context<Self>) {
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        self.loading = true;
        let command = Command::ObjectHistory {
            object,
            before,
            limit: PAGE,
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.try_send(command, cx, move |_, reply, cx| {
                this.update(cx, |panel, cx| {
                    if panel.request != request {
                        return;
                    }
                    panel.loading = false;
                    match reply {
                        Ok(Reply::ObjectHistory(page)) => {
                            let room = ENTRIES_MAX.saturating_sub(panel.entries.len());
                            panel.entries.extend(page.entries.into_iter().take(room));
                            panel.next = page.next.zip(page.next_object);
                        }
                        Ok(_) => {}
                        Err(failure) => panel.failure = Some(failure.message),
                    }
                    cx.notify();
                })
                .ok();
            });
        });
    }
}

fn shown(value: Option<&str>) -> String {
    let Some(text) = value else {
        return "none".to_string();
    };
    text.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(|| text.to_string(), |inner| inner.replace("\"\"", "\""))
}

fn attribute_line(change: &AttributeChange, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let text = format!(
        "{}: {} → {}",
        change.keyword,
        shown(change.old.as_deref()),
        shown(change.new.as_deref())
    );
    div()
        .pl(look.grid(6))
        .text_xs()
        .text_color(look.c(|p| p.text_muted))
        .truncate()
        .child(SharedString::from(text))
}

fn what(entry: &ObjectVersion) -> String {
    let change = &entry.change;
    match (change.kind, &change.old_name) {
        (Some(ChangeKind::Renamed), Some(old)) => {
            format!("Renamed from {old}")
        }
        (Some(ChangeKind::Added), _) => "Added".to_string(),
        (Some(ChangeKind::Removed), _) => "Removed".to_string(),
        _ => {
            let members = change.members.len();
            let attributes = change.attributes.len();
            match (attributes, members) {
                (0, 1) => "1 field or index changed".to_string(),
                (0, n) => format!("{n} fields or indexes changed"),
                (1, _) => "1 attribute changed".to_string(),
                (n, _) => format!("{n} attributes changed"),
            }
        }
    }
}

fn entry_row(at: usize, entry: &ObjectVersion, now: i64, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let kind = entry.change.kind.unwrap_or(ChangeKind::Changed);
    let message = first_line(&entry.message);
    let summary = what(entry);
    let label = format!(
        "Version {}, {}, {summary}, {message}",
        entry.version.0,
        change_word(kind)
    );
    div()
        .id(ElementId::NamedInteger("history".into(), at as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(label))
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .py(look.grid(2))
        .border_b_1()
        .border_color(look.c(|p| p.border))
        .child(
            div()
                .flex()
                .items_center()
                .gap(look.grid(2))
                .text_sm()
                .child(change_mark(kind, cx))
                .child(
                    div()
                        .flex_none()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(SharedString::from(format!("v{}", entry.version.0))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(summary)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(ago(entry.created_ms, now))),
                ),
        )
        .child(
            div()
                .pl(look.grid(6))
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .truncate()
                .child(SharedString::from(format!("{message} · {}", entry.author))),
        )
        .children(
            (entry.change.attributes.iter().take(ATTRIBUTES_SHOWN))
                .map(|change| attribute_line(change, cx)),
        )
}

impl Render for HistoryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let now = now_ms();
        let empty: Option<AnyElement> = match (&self.failure, &self.object) {
            (Some(failure), _) => Some(quiet(failure.clone(), cx).into_any_element()),
            (None, None) => Some(quiet("Pick an object.", cx).into_any_element()),
            (None, Some(_)) if self.entries.is_empty() && self.loading => {
                Some(quiet("Loading…", cx).into_any_element())
            }
            (None, Some(_)) if self.entries.is_empty() => {
                Some(quiet("No version has this object yet.", cx).into_any_element())
            }
            _ => None,
        };
        div()
            .id("object-history")
            .test_support()
            .role(Role::List)
            .aria_label("History")
            .size_full()
            .overflow_y_scroll()
            .px(look.grid(4))
            .py(look.grid(2))
            .flex()
            .flex_col()
            .children(empty)
            .children((self.entries.iter().enumerate()).map(|(at, e)| entry_row(at, e, now, cx)))
            .when(self.next.is_some(), |this| {
                this.child(
                    div().pt(look.grid(2)).child(
                        Button::new("history-more")
                            .small()
                            .outline()
                            .label("Older versions")
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.more(cx))),
                    ),
                )
            })
    }
}
