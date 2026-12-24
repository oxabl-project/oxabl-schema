//! A search over the data of one table or of all, with hits grouped by table.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, ElementId, Role, SharedString, div, uniform_list};
use oxabl_schema_api::{
    Command, Failure, FailureKind, Reply, SearchHit, SearchQuery, SearchResult,
};
use oxabl_schema_link::{Cancel, HITS_MAX};

use super::DataScreen;
use super::hits::{Keys, marked};
use crate::actions::{CellCancel, CellDown, CellEdit, CellUp, DATA};
use crate::theme::Look;
use crate::widgets::{caption, count, quiet};

/// The longest text that a search takes.
const SEARCH_TEXT_MAX: usize = 200;

enum Item {
    Table { name: String, hits: usize },
    Hit(SearchHit),
}

#[derive(Default)]
pub(super) struct Search {
    open: bool,
    all_tables: bool,
    running: Option<Cancel>,
    result: Option<SearchResult>,
    items: Rc<Vec<Item>>,
    note: Option<String>,
    /// Counts the searches, so that the answer of a stopped one is dropped.
    pub(super) id: u64,
    pub(super) keys: Keys,
    /// The text that the hits hold.
    text: String,
    /// The item under the cursor.
    cursor: usize,
}

impl Search {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

fn grouped(hits: &[SearchHit]) -> Vec<Item> {
    let mut tables: Vec<&str> = Vec::new();
    for hit in hits {
        if !tables.iter().any(|t| *t == hit.table) {
            tables.push(&hit.table);
        }
    }
    let mut items = Vec::with_capacity(hits.len() + tables.len());
    for table in tables {
        let found: Vec<&SearchHit> = hits.iter().filter(|h| h.table == table).collect();
        items.push(Item::Table {
            name: table.to_string(),
            hits: found.len(),
        });
        items.extend(found.into_iter().cloned().map(Item::Hit));
    }
    items
}

/// `1 hit`, `2 hits`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n as u64), if n == 1 { one } else { many })
}

fn summary(result: &SearchResult) -> String {
    let tables = result.indexed.len() + result.scanned.len();
    let mut text = format!(
        "{} in {}, {} ms.",
        counted(result.hits.len(), "hit", "hits"),
        counted(tables, "table", "tables"),
        count(result.elapsed_ms)
    );
    if !result.scanned.is_empty() {
        let n = result.scanned.len();
        text.push_str(&format!(
            " {} no word index and {} read in part.",
            counted(n, "table has", "tables have"),
            if n == 1 { "was" } else { "were" }
        ));
    }
    text
}

impl DataScreen {
    pub(super) fn start_search(&mut self, cx: &mut Context<Self>) {
        let text: String = self
            .search_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(SEARCH_TEXT_MAX)
            .collect();
        if text.is_empty() {
            return;
        }
        self.stop_search(cx);
        let tables = match (&self.table, self.search.all_tables) {
            (Some(table), false) => vec![table.clone()],
            _ => Vec::new(),
        };
        self.search.text = text.clone();
        let query = SearchQuery {
            text,
            tables,
            limit: HITS_MAX,
        };
        self.search.id += 1;
        let id = self.search.id;
        let this = cx.entity().downgrade();
        let cancel = self.session.update(cx, |session, cx| {
            session.send_cancellable(Command::SearchRows { query }, cx, move |_, answer, cx| {
                this.update(cx, |screen, cx| screen.search_read(id, answer, cx))
                    .ok();
            })
        });
        self.search.open = true;
        self.search.running = Some(cancel);
        self.search.result = None;
        self.search.items = Rc::new(Vec::new());
        self.search.note = None;
        self.search.keys = Keys::default();
        self.search.cursor = 0;
        cx.notify();
    }

    fn stop_search(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.search.running.take() {
            cancel.cancel();
            self.search.id += 1;
            self.search.note = Some("Stopped.".to_string());
            cx.notify();
        }
    }

    fn search_read(&mut self, id: u64, answer: Result<Reply, Failure>, cx: &mut Context<Self>) {
        if id != self.search.id {
            return;
        }
        self.search.running = None;
        match answer {
            Ok(Reply::SearchRows(result)) => {
                self.search.items = Rc::new(grouped(&result.hits));
                self.search.cursor = self
                    .search
                    .items
                    .iter()
                    .position(|i| matches!(i, Item::Hit(_)))
                    .unwrap_or(0);
                self.search.result = Some(result);
            }
            Ok(_) => {}
            Err(failure) if failure.kind == FailureKind::Cancelled => {
                self.search.note = Some("Stopped.".to_string());
            }
            Err(failure) => self.search.note = Some(failure.message),
        }
        cx.notify();
    }

    fn close_search(&mut self, cx: &mut Context<Self>) {
        self.stop_search(cx);
        self.search.open = false;
        cx.notify();
    }

    /// Opens the record of a hit in the grid, with the cursor on the field that holds the text.
    fn open_hit(&mut self, at: usize, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        let Some(Item::Hit(hit)) = self.search.items.get(at) else {
            return;
        };
        let hit = hit.clone();
        self.close_search(cx);
        self.choose_table(hit.table.clone(), cx);
        self.reload_at(hit.rowid, hit.field, cx);
        window.focus(&self.focus, cx);
    }

    fn step_hit(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.search.items.clone();
        let mut at = self.search.cursor;
        for _ in 0..items.len() {
            let next = at.saturating_add_signed(delta);
            if next >= items.len() || next == at {
                break;
            }
            at = next;
            if matches!(items[at], Item::Hit(_)) {
                self.search.cursor = at;
                self.hits_scroll
                    .scroll_to_item(at, gpui_kit::ScrollStrategy::Nearest);
                break;
            }
        }
        cx.notify();
    }

    /// Reads the records of the hits in view.
    fn hits_in_view(&mut self, first: usize, last: usize, cx: &mut Context<Self>) {
        let items = self.search.items.clone();
        let hits: Vec<SearchHit> = items
            .iter()
            .skip(first)
            .take(last.saturating_sub(first) + 1)
            .filter_map(|i| match i {
                Item::Hit(hit) => Some(hit.clone()),
                Item::Table { .. } => None,
            })
            .collect();
        self.want_keys(&hits, cx);
    }

    pub(super) fn search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let running = self.search.running.is_some();
        let all = self.search.all_tables || self.table.is_none();
        div()
            .flex()
            .items_center()
            .gap(look.grid(1))
            .child(
                div().w(look.grid(60)).child(
                    Input::new(&self.search_input)
                        .id("data-search")
                        .aria_label("Search the data")
                        .small()
                        .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                Button::new("data-search-all")
                    .small()
                    .outline()
                    .label(if all { "All tables" } else { "This table" })
                    .accessibility_label(if all {
                        "Search all tables"
                    } else {
                        "Search this table"
                    })
                    .toggled(all)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search.all_tables = !this.search.all_tables;
                        cx.notify();
                    })),
            )
            .child(if running {
                Button::new("data-search-stop")
                    .small()
                    .label("Stop")
                    .accessibility_label("Stop the search")
                    .on_click(cx.listener(|this, _, _, cx| this.stop_search(cx)))
            } else {
                Button::new("data-search-go")
                    .small()
                    .primary()
                    .label("Search")
                    .accessibility_label("Search")
                    .on_click(cx.listener(|this, _, _, cx| this.start_search(cx)))
            })
    }

    fn results_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let running = self.search.running.is_some();
        let mut lines: Vec<String> = Vec::new();
        if running {
            lines.push("Searching…".to_string());
        }
        if let Some(result) = &self.search.result {
            lines.push(summary(result));
        }
        let partial = self.search.result.as_ref().is_some_and(|r| r.partial);
        let note = self.search.note.clone();
        div()
            .id("data-search-head")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(lines.join(" ")))
            .flex_none()
            .p(look.grid(2))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                Button::new("data-search-back")
                    .small()
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .label("Rows")
                    .accessibility_label("Back to the rows")
                    .on_click(cx.listener(|this, _, _, cx| this.close_search(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .child(SharedString::from(lines.join(" "))),
            )
            .when(partial, |d| {
                d.child(
                    div()
                        .id("data-search-partial")
                        .test_support()
                        .role(Role::Note)
                        .aria_label("Partial: a limit ended the search. There may be more hits.")
                        .px(look.grid(2))
                        .py(look.grid(1))
                        .rounded(look.grid(1))
                        .border_1()
                        .border_color(look.c(|p| p.changed))
                        .text_color(look.c(|p| p.changed))
                        .text_sm()
                        .child("Partial: a limit ended the search. There may be more hits."),
                )
            })
            .children(note.map(|n| caption(n, cx)))
    }

    pub(super) fn results(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items = self.search.items.clone();
        let empty =
            items.is_empty() && self.search.running.is_none() && self.search.result.is_some();
        let this = cx.entity();
        let list = uniform_list("data-hits", items.len(), move |range, _, cx| {
            let (first, last) = (range.start, range.end.saturating_sub(1));
            if range.len() > 1 {
                let weak = this.downgrade();
                cx.defer(move |cx| {
                    weak.update(cx, |screen, cx| screen.hits_in_view(first, last, cx))
                        .ok();
                });
            }
            let screen = this.read(cx);
            let weak = this.downgrade();
            range
                .filter_map(|at| items.get(at).map(|item| (at, item)))
                .map(|(at, item)| hit_row((at, item), screen, &weak, cx))
                .collect()
        })
        .track_scroll(&self.hits_scroll)
        .flex_1();
        let head = self.results_head(cx);
        div()
            .id("data-results")
            .test_support()
            .key_context(DATA)
            .track_focus(&self.hits_focus)
            .role(Role::List)
            .aria_label("Search hits")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &CellUp, _, cx| this.step_hit(-1, cx)))
            .on_action(cx.listener(|this, _: &CellDown, _, cx| this.step_hit(1, cx)))
            .on_action(cx.listener(|this, _: &CellEdit, window, cx| {
                this.open_hit(this.search.cursor, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CellCancel, _, cx| this.close_search(cx)))
            .child(head)
            .when(empty, |d| d.child(quiet("No rows hold that text.", cx)))
            .child(list)
    }
}

fn hit_row(
    (at, item): (usize, &Item),
    screen: &DataScreen,
    this: &gpui_kit::WeakEntity<DataScreen>,
    cx: &App,
) -> gpui_kit::AnyElement {
    let look = *Look::global(cx);
    let row = div()
        .id(ElementId::NamedInteger("data-hit".into(), at as u64))
        .test_support()
        .w_full()
        .px(look.grid(3))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_sm();
    match item {
        Item::Table { name, hits } => row
            .h(look.grid(8))
            .role(Role::Heading)
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                counted(*hits, "hit", "hits")
            )))
            .bg(look.c(|p| p.surface))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .child(SharedString::from(name.clone()))
            .child(caption(counted(*hits, "hit", "hits"), cx))
            .into_any_element(),
        Item::Hit(hit) => {
            let selected = screen.search.cursor == at;
            let key = screen.search.keys.of(&hit.rowid).unwrap_or("").to_string();
            let this = this.clone();
            row.h(look.grid(8))
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!(
                    "{key} {}: {}",
                    hit.field, hit.text
                )))
                .aria_selected(selected)
                .cursor_pointer()
                .when(selected, |d| d.bg(look.c(|p| p.selection)))
                .when(!selected, |d| d.hover(|s| s.bg(look.c(|p| p.hover))))
                .child(
                    div()
                        .w(look.grid(56))
                        .flex_none()
                        .truncate()
                        .child(SharedString::from(if key.is_empty() {
                            "…".to_string()
                        } else {
                            key
                        })),
                )
                .child(
                    div()
                        .w(look.grid(32))
                        .flex_none()
                        .truncate()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(hit.field.clone())),
                )
                .child(found_text(marked(&hit.text, &screen.search.text), cx))
                .on_click(move |_, window, cx| {
                    this.update(cx, |screen, cx| screen.open_hit(at, window, cx))
                        .ok();
                })
                .into_any_element()
        }
    }
}

/// The text of a hit with the found part marked by a tint, weight and underline.
fn found_text(
    (before, found, after): (String, String, String),
    cx: &App,
) -> impl IntoElement + use<> {
    let look = *Look::global(cx);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(SharedString::from(before))
        .child(
            div()
                .flex_none()
                .rounded(look.grid(1))
                .bg(look.c(|p| p.selection))
                .border_b_1()
                .border_color(look.c(|p| p.accent))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(SharedString::from(found)),
        )
        .child(div().truncate().child(SharedString::from(after)))
}
