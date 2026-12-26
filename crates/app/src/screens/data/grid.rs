//! The grid of rows: pages that load as it scrolls, a cell cursor, copy and the row view.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::button::Button;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, ElementId, Entity, Pixels, Role, ScrollStrategy,
    SharedString, Stateful, Window, div, uniform_list,
};
use oxabl_schema_api::{ColumnValue, Command, Failure, PageDirection, Reply, Row, RowQuery};

use super::pages::{PAGE_ROWS, Shift};
use super::{DataScreen, filter};
use crate::actions::{
    CellCancel, CellDown, CellEdit, CellFirst, CellLast, CellLeft, CellRight, CellUp, CopyCell,
    CopyRow, DATA, FilterByCell, PageDown, PageUp,
};
use crate::theme::Look;
use crate::widgets::{caption, count, icon_button, quiet};

/// Rows from the end of those in memory at which the next page loads.
const LOAD_AHEAD: usize = 40;
/// Rows that Page Up and Page Down move.
const PAGE_STEP: isize = 20;
/// Characters of a value that the grid shows; the row view shows all.
const CELL_CHARS_MAX: usize = 200;
/// Below this width the row view floats over the grid.
const NARROW_PX: f32 = 900.0;

/// Where a page starts: after a cursor, or at a row.
struct Page {
    cursor: Option<String>,
    start: Option<String>,
}

/// The width of a column, and whether its values align right, as numbers do.
#[derive(Debug, Clone, Copy)]
struct Column {
    width: Pixels,
    right: bool,
    /// The decimals of a decimal field, which every value shows.
    decimals: Option<u32>,
}

/// A number with at least `decimals` digits after the point: `-16.3` as `-16.30`.
fn padded(text: &str, decimals: Option<u32>) -> String {
    let Some(want) = decimals.filter(|d| *d > 0 && *d <= 10) else {
        return text.to_string();
    };
    let want = usize::try_from(want).unwrap_or(0);
    let have = text.split_once('.').map_or(0, |(_, after)| after.len());
    if have >= want
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return text.to_string();
    }
    let point = if have == 0 { "." } else { "" };
    format!("{text}{point}{}", "0".repeat(want - have))
}

/// The text of a value, and whether it is the unknown value.
fn shown(value: &ColumnValue) -> (&str, bool) {
    match value {
        Some(text) => (text.as_str(), false),
        None => ("?", true),
    }
}

fn spoken(value: &ColumnValue) -> String {
    match value {
        Some(text) if text.is_empty() => "empty".to_string(),
        Some(text) => text.chars().take(CELL_CHARS_MAX).collect(),
        None => "unknown".to_string(),
    }
}

impl DataScreen {
    /// Reads the first page again, as the table, order, columns or filters now say.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_from(None, cx);
    }

    fn reload_from(&mut self, start: Option<String>, cx: &mut Context<Self>) {
        if let Some((_, cancel)) = self.loading.take() {
            cancel.cancel();
        }
        self.pages.clear();
        self.error = None;
        self.scan = false;
        self.partial = false;
        self.stopped = false;
        self.row = 0;
        self.column = 0;
        self.top.set(0);
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.query += 1;
        self.load(
            PageDirection::Next,
            Page {
                cursor: None,
                start,
            },
            cx,
        );
        cx.notify();
    }

    /// Reads the rows from one record on, with the cursor on it and on `field`.
    /// The filters go, since the record may not pass them.
    pub(super) fn reload_at(&mut self, rowid: String, field: String, cx: &mut Context<Self>) {
        self.conditions.clear();
        self.applied.clear();
        self.filter_open = false;
        self.want_column = Some(field);
        self.reload_from(Some(rowid), cx);
    }

    /// Stops the page that is being read.
    pub(super) fn stop_loading(&mut self, cx: &mut Context<Self>) {
        if let Some((_, cancel)) = self.loading.take() {
            cancel.cancel();
            self.query += 1;
            self.stopped = true;
            cx.notify();
        }
    }

    /// Reads on after a scan that a limit ended.
    pub(super) fn continue_scan(&mut self, cx: &mut Context<Self>) {
        self.stopped = false;
        if let Some(cursor) = self.pages.next() {
            self.load(
                PageDirection::Next,
                Page {
                    cursor: Some(cursor),
                    start: None,
                },
                cx,
            );
        }
        cx.notify();
    }

    fn load(&mut self, direction: PageDirection, at: Page, cx: &mut Context<Self>) {
        let Some(table) = self.table.clone() else {
            return;
        };
        if self.loading.is_some() {
            return;
        }
        let fields = match &self.view {
            Some(view) if !self.hidden.is_empty() => view
                .fields
                .iter()
                .filter(|f| !self.hidden.contains(&f.name))
                .map(|f| f.name.clone())
                .collect(),
            _ => Vec::new(),
        };
        let query = RowQuery {
            table,
            fields,
            index: self.index.clone(),
            cursor: at.cursor,
            direction,
            limit: PAGE_ROWS,
            filters: self.applied.clone(),
            start: at.start,
        };
        let this = cx.entity().downgrade();
        let id = self.query;
        let cancel = self.session.update(cx, |session, cx| {
            session.send_cancellable(Command::Rows { query }, cx, move |_, answer, cx| {
                this.update(cx, |screen, cx| screen.page_read(id, direction, answer, cx))
                    .ok();
            })
        });
        self.loading = Some((direction, cancel));
    }

    fn page_read(
        &mut self,
        id: u64,
        direction: PageDirection,
        answer: Result<Reply, Failure>,
        cx: &mut Context<Self>,
    ) {
        if id != self.query {
            return;
        }
        self.loading = None;
        match answer {
            Ok(Reply::Rows(page)) => {
                self.elapsed_ms = page.elapsed_ms;
                self.scan = page.scan;
                self.partial = page.partial;
                self.read_by = page.index.clone();
                self.refresh_primary_label();
                let shift = self.pages.put(page, direction);
                self.shifted(shift);
                if let Some(field) = self.want_column.take() {
                    let base = |f: &String| f.split('[').next().unwrap_or(f).to_lowercase();
                    let want = field.to_lowercase();
                    self.column = self
                        .pages
                        .fields
                        .iter()
                        .position(|f| base(f) == want)
                        .unwrap_or(0);
                }
            }
            Ok(_) => {}
            Err(failure) => self.error = Some(failure.message),
        }
        cx.notify();
    }

    /// Keeps the same rows in view after rows came or went before them.
    fn shifted(&mut self, shift: Shift) {
        if shift.added_before == 0 && shift.dropped_before == 0 {
            return;
        }
        let move_by = |at: usize| (at + shift.added_before).saturating_sub(shift.dropped_before);
        let top = move_by(self.top.get());
        self.row = move_by(self.row).min(self.pages.len().saturating_sub(1));
        self.top.set(top);
        self.scroll.scroll_to_item_strict(top, ScrollStrategy::Top);
    }

    /// Reads the page past either end when the rows in view come near it.
    fn near(&mut self, first: usize, last: usize, cx: &mut Context<Self>) {
        self.top.set(first);
        if self.loading.is_some() || self.error.is_some() || self.stopped {
            return;
        }
        // A scan that a limit ended goes on only when the person asks.
        if last + LOAD_AHEAD >= self.pages.len() && !self.partial {
            if let Some(cursor) = self.pages.next() {
                self.load(
                    PageDirection::Next,
                    Page {
                        cursor: Some(cursor),
                        start: None,
                    },
                    cx,
                );
                return;
            }
        }
        if first < LOAD_AHEAD {
            if let Some(cursor) = self.pages.previous() {
                self.load(
                    PageDirection::Previous,
                    Page {
                        cursor: Some(cursor),
                        start: None,
                    },
                    cx,
                );
            }
        }
    }

    fn step(&mut self, rows: isize, columns: isize, cx: &mut Context<Self>) {
        let count = self.pages.len();
        if count == 0 {
            return;
        }
        self.row = self.row.saturating_add_signed(rows).min(count - 1);
        let last = self.pages.fields.len().saturating_sub(1);
        self.column = self.column.saturating_add_signed(columns).min(last);
        self.scroll
            .scroll_to_item(self.row, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn cursor_row(&self) -> Option<&Row> {
        self.pages.row(self.row)
    }

    fn copy_cell(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        let text = row.values.get(self.column).map_or("", |v| shown(v).0);
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    }

    fn copy_row(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        let text: Vec<&str> = row.values.iter().map(|v| shown(v).0).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\t")));
    }

    fn widths(&self, cx: &App) -> Rc<Vec<Column>> {
        let look = *Look::global(cx);
        let column = |field: &str| {
            let base = field.split('[').next().unwrap_or(field);
            let found = self
                .view
                .as_ref()
                .and_then(|v| v.fields.iter().find(|f| f.name.eq_ignore_ascii_case(base)));
            let decimals = found
                .filter(|f| f.data_type == "decimal")
                .map(|f| f.decimals.unwrap_or(2));
            let (steps, right) = match found.map(|f| f.data_type.as_str()) {
                Some("character" | "clob") => (56, false),
                Some("logical") => (18, false),
                Some("date" | "datetime" | "datetime-tz") => (26, false),
                Some("integer" | "int64" | "recid") => (24, true),
                Some("decimal") => (32, true),
                _ => (32, false),
            };
            Column {
                width: look.grid(steps),
                right,
                decimals,
            }
        };
        Rc::new(self.pages.fields.iter().map(|f| column(f)).collect())
    }

    pub(super) fn rows_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let narrow =
            window.viewport_size().width < gpui_kit::px(NARROW_PX * f32::from(look.scale) / 100.0);
        let panel =
            (self.show_row && self.cursor_row().is_some()).then(|| self.row_panel(narrow, cx));
        let grid = self.grid(cx);
        let footer = self.footer(cx);
        div()
            .relative()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(grid)
                    .child(footer),
            )
            .children(panel)
            .into_any_element()
    }

    /// The line under the grid: what is in memory, and what a filter did.
    fn footer_text(&self) -> String {
        let rows = self.pages.len();
        let mut parts: Vec<String> = Vec::new();
        if !self.applied.is_empty() {
            let shown: Vec<String> = self.applied.iter().map(filter::describe).collect();
            parts.push(format!("Where {}", shown.join(" and ")));
        }
        if self.pages.loaded() {
            let mut held = format!("{} rows in memory", count(rows as u64));
            if self.pages.next().is_some() && !self.partial {
                held.push_str(", more below");
            }
            parts.push(held);
        }
        if self.scan {
            parts.push("No index answers this filter: the rows are read one by one".to_string());
        } else if let (false, Some(index)) = (self.applied.is_empty(), &self.read_by) {
            parts.push(format!("read by index {index}"));
        }
        if self.partial {
            parts.push(format!(
                "Stopped after reading {} rows",
                count(u64::from(oxabl_schema_link::SEARCH_RECORDS_MAX))
            ));
        }
        if self.pages.loaded() {
            parts.push(format!("last page {} ms", self.elapsed_ms));
        }
        if self.stopped {
            parts.push("Stopped".to_string());
        }
        let text = parts.join(" · ");
        if self.loading.is_some() {
            return format!("Reading… {text}");
        }
        text
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let text = self.footer_text();
        let loading = self.loading.is_some();
        let more = (self.partial || self.stopped) && self.pages.next().is_some() && !loading;
        div()
            .id("data-status")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .flex_none()
            .min_h(look.grid(8))
            .px(look.grid(3))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .border_t_1()
            .border_color(look.c(|p| p.border))
            .child(div().flex_1().min_w_0().child(caption(text, cx)))
            .when(loading, |d| {
                d.child(
                    Button::new("data-stop")
                        .small()
                        .label("Stop")
                        .accessibility_label("Stop reading")
                        .on_click(cx.listener(|this, _, _, cx| this.stop_loading(cx))),
                )
            })
            .when(more, |d| {
                d.child(
                    Button::new("data-continue")
                        .small()
                        .outline()
                        .label("Continue")
                        .accessibility_label("Read on")
                        .on_click(cx.listener(|this, _, _, cx| this.continue_scan(cx))),
                )
            })
            .child(
                icon_button(
                    "data-filter-cell",
                    IconName::Search,
                    "Filter by this value (Ctrl Shift F)",
                )
                .on_click(cx.listener(|this, _, w, cx| this.filter_by_cell(w, cx))),
            )
            .child(
                icon_button("data-copy-cell", IconName::Copy, "Copy cell (Ctrl C)")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_cell(cx))),
            )
            .child(
                icon_button("data-copy-row", Icons::Rows3, "Copy row (Ctrl Shift C)")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_row(cx))),
            )
            .child(
                icon_button(
                    "data-show-row",
                    IconName::PanelRight,
                    "Show the row (Enter)",
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_row = !this.show_row;
                    cx.notify();
                })),
            )
    }

    fn grid(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let widths = self.widths(cx);
        let total: Pixels = widths.iter().fold(gpui_kit::px(0.), |a, c| a + c.width);
        let this = cx.entity();
        let count = self.pages.len();
        let list = uniform_list("data-rows", count, {
            let widths = widths.clone();
            move |range, _, cx| {
                let first = range.start;
                let last = range.end.saturating_sub(1);
                let weak = this.downgrade();
                // The list draws one row alone to measure it; that says nothing of the view.
                if range.len() > 1 {
                    cx.defer(move |cx| {
                        weak.update(cx, |screen, cx| screen.near(first, last, cx))
                            .ok();
                    });
                }
                let screen = this.read(cx);
                range
                    .filter_map(|at| screen.pages.row(at).map(|row| (at, row)))
                    .map(|(at, row)| screen.row_element((at, row), &widths, &this, cx))
                    .collect()
            }
        })
        .track_scroll(&self.scroll)
        .flex_1();
        let status = if let Some(error) = &self.error {
            let error = quiet(error.clone(), cx).text_color(look.c(|p| p.problem));
            Some(error.into_any_element())
        } else if self.pages.loaded() && self.pages.is_empty() {
            let none = if self.applied.is_empty() {
                "This table has no rows."
            } else {
                "No row matches the filter."
            };
            let said = quiet(none, cx).id("data-empty").test_support();
            Some(said.role(Role::Status).aria_label(none).into_any_element())
        } else {
            None
        };
        div()
            .id("data-grid")
            .test_support()
            .key_context(DATA)
            .track_focus(&self.focus)
            .role(Role::Grid)
            .aria_label("Rows")
            .flex_1()
            .min_h_0()
            .map(|d| keys(d, cx))
            .child(
                div()
                    .id("data-scroll")
                    .size_full()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .size_full()
                            .min_w(total)
                            .flex()
                            .flex_col()
                            .child(self.header(&widths, cx))
                            .children(status)
                            .child(list),
                    ),
            )
    }

    fn header(&self, widths: &[Column], cx: &App) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        div()
            .id("data-header")
            .test_support()
            .role(Role::Row)
            .aria_label("Columns")
            .flex_none()
            .h(look.grid(8))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .text_xs()
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(look.c(|p| p.text_muted))
            .children(self.pages.fields.iter().zip(widths).enumerate().map(
                |(at, (name, column))| {
                    div()
                        .id(("data-column-head", at as u64))
                        .test_support()
                        .role(Role::ColumnHeader)
                        .aria_label(SharedString::from(name.clone()))
                        .w(column.width)
                        .flex_none()
                        .px(look.grid(2))
                        .truncate()
                        .when(column.right, |d| d.text_right())
                        .child(SharedString::from(name.clone()))
                },
            ))
    }

    fn row_element(
        &self,
        (at, row): (usize, &Row),
        widths: &Rc<Vec<Column>>,
        this: &Entity<DataScreen>,
        cx: &App,
    ) -> AnyElement {
        let look = *Look::global(cx);
        let selected = at == self.row;
        div()
            .id(ElementId::NamedInteger("data-row".into(), at as u64))
            .test_support()
            .role(Role::Row)
            .aria_label(SharedString::from(format!("Row {}", at + 1)))
            .aria_selected(selected)
            .w_full()
            .h(look.grid(7))
            .flex()
            .items_center()
            .text_sm()
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .when(selected, |d| d.bg(look.c(|p| p.selection)))
            .when(!selected, |d| d.hover(|s| s.bg(look.c(|p| p.hover))))
            .children(row.values.iter().zip(widths.iter()).enumerate().map(
                |(column, (value, shape))| {
                    let this = this.clone();
                    self.cell((at, column), value, *shape, cx)
                        .on_click(move |event, window, cx| {
                            this.update(cx, |screen, cx| {
                                screen.row = at;
                                screen.column = column;
                                if event.click_count() > 1 {
                                    screen.show_row = true;
                                }
                                window.focus(&screen.focus, cx);
                                cx.notify();
                            });
                        })
                },
            ))
            .into_any_element()
    }

    fn cell(
        &self,
        (row, column): (usize, usize),
        value: &ColumnValue,
        shape: Column,
        cx: &App,
    ) -> ObservedElement<Stateful<Div>> {
        let look = *Look::global(cx);
        let at_cursor = row == self.row && column == self.column;
        let (text, unknown) = shown(value);
        let name = self.pages.fields.get(column).map_or("", String::as_str);
        let text: String = padded(text, shape.decimals)
            .chars()
            .take(CELL_CHARS_MAX)
            .collect();
        div()
            .id(ElementId::NamedInteger(
                SharedString::from(format!("data-cell-{column}")),
                row as u64,
            ))
            .test_support()
            .role(Role::Cell)
            .aria_label(SharedString::from(format!("{name} {}", spoken(value))))
            .aria_selected(at_cursor)
            .w(shape.width)
            .flex_none()
            .h_full()
            .px(look.grid(2))
            .flex()
            .items_center()
            .when(shape.right, |d| d.justify_end())
            .min_w_0()
            .when(at_cursor, |d| {
                d.border_1()
                    .border_color(look.c(|p| p.accent))
                    .rounded(look.grid(1))
            })
            .child(if unknown {
                div()
                    .px(look.grid(1))
                    .rounded(look.grid(1))
                    .bg(look.c(|p| p.surface))
                    .text_color(look.c(|p| p.text_faint))
                    .italic()
                    .child("?")
            } else {
                div().truncate().child(SharedString::from(text))
            })
    }

    fn row_panel(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let row = self.cursor_row();
        let shapes = self.widths(cx);
        let pairs: Vec<(String, ColumnValue)> = row
            .map(|row| {
                self.pages
                    .fields
                    .iter()
                    .cloned()
                    .zip(row.values.iter().zip(shapes.iter()).map(|(value, shape)| {
                        value.as_deref().map(|text| padded(text, shape.decimals))
                    }))
                    .collect()
            })
            .unwrap_or_default();
        div()
            .id("data-row-view")
            .test_support()
            .role(Role::Complementary)
            .aria_label("The row")
            .when(narrow, |d| {
                d.absolute().top_0().right_0().bottom_0().shadow_lg()
            })
            .w(look.grid(90))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(look.c(|p| p.border))
            .bg(look.c(|p| p.surface))
            .child(
                div()
                    .flex_none()
                    .p(look.grid(2))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(SharedString::from(format!("Row {}", self.row + 1))),
                    )
                    .child(
                        icon_button("data-row-close", IconName::Close, "Close (Esc)").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.show_row = false;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("data-row-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(look.grid(3))
                    .pb(look.grid(3))
                    .flex()
                    .flex_col()
                    .gap(look.grid(3))
                    .children(
                        pairs
                            .into_iter()
                            .map(|(name, value)| field_value(name, &value, cx)),
                    ),
            )
    }
}

fn keys<E: InteractiveElement>(grid: E, cx: &mut Context<DataScreen>) -> E {
    grid.on_action(cx.listener(|this, _: &CellUp, _, cx| this.step(-1, 0, cx)))
        .on_action(cx.listener(|this, _: &CellDown, _, cx| this.step(1, 0, cx)))
        .on_action(cx.listener(|this, _: &CellLeft, _, cx| this.step(0, -1, cx)))
        .on_action(cx.listener(|this, _: &CellRight, _, cx| this.step(0, 1, cx)))
        .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step(-PAGE_STEP, 0, cx)))
        .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step(PAGE_STEP, 0, cx)))
        .on_action(cx.listener(|this, _: &CellFirst, _, cx| this.step(0, isize::MIN, cx)))
        .on_action(cx.listener(|this, _: &CellLast, _, cx| this.step(0, isize::MAX, cx)))
        .on_action(cx.listener(|this, _: &CopyCell, _, cx| this.copy_cell(cx)))
        .on_action(cx.listener(|this, _: &CopyRow, _, cx| this.copy_row(cx)))
        .on_action(cx.listener(|this, _: &FilterByCell, w, cx| this.filter_by_cell(w, cx)))
        .on_action(cx.listener(|this, _: &CellEdit, _, cx| {
            this.show_row = !this.show_row;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &CellCancel, _, cx| {
            if this.show_row {
                this.show_row = false;
                cx.notify();
            } else {
                cx.propagate();
            }
        }))
}

fn field_value(name: String, value: &ColumnValue, cx: &App) -> impl IntoElement + use<> {
    let look = *Look::global(cx);
    let (text, unknown) = shown(value);
    div()
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .child(caption(name, cx))
        .child(
            div()
                .text_sm()
                .when(unknown, |d| d.italic().text_color(look.c(|p| p.text_faint)))
                .child(SharedString::from(if unknown {
                    "? (unknown)".to_string()
                } else {
                    text.to_string()
                })),
        )
}
