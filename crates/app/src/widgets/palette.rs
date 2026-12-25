//! The command palette: objects by name and every action with its shortcut.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::{IconName, IndexPath};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role, Window, div};
use oxabl_schema_api::{ObjectKind, ObjectName, SearchMatch};

use crate::actions::PALETTE;
use crate::session::{Session, SessionEvent};
use crate::theme::Look;

/// The most objects that one search shows.
const MATCHES_MAX: u32 = 50;

pub enum PaletteEvent {
    GoTo(ObjectName),
    Dismissed,
}

pub struct Palette {
    state: Entity<CommandState>,
    session: Entity<Session>,
    matches: Vec<SearchMatch>,
    /// Grows with every query, so that a late answer is dropped.
    query: u64,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl Palette {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Palette {
            state: cx.new(|cx| CommandState::new(window, cx)),
            session,
            matches: Vec::new(),
            query: 0,
        }
    }

    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.matches = self.recent(cx);
        self.state
            .update(cx, |state, cx| state.set_query("", window, cx));
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.query = self.query.wrapping_add(1);
        let query = self.query;
        if text.trim().is_empty() {
            self.matches = self.recent(cx);
            cx.notify();
            return;
        }
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.find(text.to_string(), MATCHES_MAX, cx, move |matches, cx| {
                let said = match matches.len() {
                    0 => "Nothing found.".to_string(),
                    1 => "1 match.".to_string(),
                    n => format!("{n} matches."),
                };
                cx.emit(SessionEvent::Announce(said));
                this.update(cx, |palette, cx| {
                    if palette.query == query {
                        palette.matches = matches;
                        cx.notify();
                    }
                })
                .ok();
            });
        });
    }

    /// The tables that the person opened last, as matches of an empty search.
    fn recent(&self, cx: &App) -> Vec<SearchMatch> {
        let session = self.session.read(cx);
        let open = session.selected.as_ref().map(|s| s.name().to_string());
        session
            .recent_tables
            .iter()
            .filter(|name| Some(*name) != open.as_ref())
            .map(|name| SearchMatch {
                object: ObjectName {
                    kind: ObjectKind::Table,
                    table: None,
                    name: name.clone(),
                },
                text: name.clone(),
                ranges: Vec::new(),
            })
            .collect()
    }

    fn confirm(&mut self, index: IndexPath, cx: &mut Context<Self>) {
        if index.section == 0 {
            if let Some(found) = self.matches.get(index.row) {
                cx.emit(PaletteEvent::GoTo(found.object.clone()));
                return;
            }
        }
        cx.emit(PaletteEvent::Dismissed);
    }
}

fn object_label(object: &ObjectName) -> String {
    match &object.table {
        Some(table) => format!("{table}.{}", object.name),
        None => object.name.clone(),
    }
}

fn object_icon(kind: ObjectKind) -> gpui_kit::component::Icon {
    match kind {
        ObjectKind::Table => gpui_kit::assets::IconName::Table.into(),
        ObjectKind::Sequence => gpui_kit::assets::IconName::Hash.into(),
        ObjectKind::Field => IconName::Minus.into(),
        ObjectKind::Index => IconName::SortAscending.into(),
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let has_project = self.session.read(cx).project.is_some();
        let query = self.state.read(cx).query(cx).trim().to_lowercase();
        let searching = !query.is_empty();
        let wanted = |label: &str| {
            let label = label.to_lowercase();
            query.split_whitespace().all(|word| label.contains(word))
        };
        let objects = CommandGroup::new()
            .label(if searching { "Objects" } else { "Recent" })
            .items(self.matches.iter().map(|m| {
                CommandItem::new()
                    .label(object_label(&m.object))
                    .icon(object_icon(m.object.kind))
                    .keywords([m.text.clone()])
            }));
        let commands = CommandGroup::new().label("Actions").items(
            PALETTE
                .iter()
                .filter(|entry| has_project || !entry.project)
                .filter(|entry| wanted(entry.label))
                .map(|entry| {
                    CommandItem::new()
                        .label(entry.label)
                        .action((entry.action)())
                }),
        );
        let this = cx.entity().downgrade();
        let this_query = this.clone();
        let this_cancel = this.clone();
        div()
            .id("palette")
            .test_support()
            .role(Role::Dialog)
            .aria_label("Command palette")
            .w_full()
            .max_w(look.grid(150))
            .rounded(look.grid(2))
            .shadow_lg()
            .bg(look.c(|p| p.raised))
            .border_1()
            .border_color(look.c(|p| p.border_strong))
            .child(
                Command::new(&self.state)
                    .filterable(false)
                    .group(objects)
                    .group(commands)
                    .placeholder("Find a table, a field or an action")
                    .aria_label("Find")
                    .max_h(look.grid(100))
                    .bordered(false)
                    .on_query(move |text, _, cx| {
                        this_query
                            .update(cx, |palette, cx| palette.search(text, cx))
                            .ok();
                    })
                    .on_confirm(move |index, _, cx| {
                        this.update(cx, |palette, cx| palette.confirm(index, cx))
                            .ok();
                    })
                    .on_cancel(move |_, cx| {
                        this_cancel
                            .update(cx, |_, cx| cx.emit(PaletteEvent::Dismissed))
                            .ok();
                    }),
            )
    }
}
