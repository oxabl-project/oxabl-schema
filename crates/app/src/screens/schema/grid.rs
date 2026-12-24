//! The grid of fields, with editing in place.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Role,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, div,
    uniform_list,
};
use oxabl_schema_api::{AttributeEdit, Edit, FieldView, TableView};

use super::df;
use crate::actions::{
    CellCancel, CellDown, CellEdit, CellFirst, CellLast, CellLeft, CellNext, CellPrevious,
    CellRight, CellToggle, CellUp, GRID,
};
use crate::session::Session;
use crate::theme::Look;
use crate::widgets::quiet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Type,
    Format,
    Label,
    Initial,
    Mandatory,
    Extent,
}

/// The widest that the label column grows, in steps of the grid.
const LABEL_MAX: u16 = 100;
/// The narrowest that the label column shrinks, in steps of the grid.
const LABEL_MIN: u16 = 30;
/// The narrowest that the grid gets before it scrolls sideways, in steps.
const GRID_MIN: u16 = 210;

pub const COLUMNS: [Column; 7] = [
    Column::Name,
    Column::Type,
    Column::Format,
    Column::Label,
    Column::Initial,
    Column::Mandatory,
    Column::Extent,
];

impl Column {
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Type => "Type",
            Column::Format => "Format",
            Column::Label => "Label",
            Column::Initial => "Initial",
            Column::Mandatory => "Mandatory",
            Column::Extent => "Extent",
        }
    }

    /// The width in steps of the grid; `None` takes the space that is left, up to
    /// [`LABEL_MAX`].
    fn width(self) -> Option<u16> {
        match self {
            Column::Name => Some(48),
            Column::Type => Some(26),
            Column::Format => Some(32),
            Column::Label => None,
            Column::Initial => Some(24),
            Column::Mandatory => Some(20),
            Column::Extent => Some(16),
        }
    }

    fn text(self, field: &FieldView) -> String {
        match self {
            Column::Name => field.name.clone(),
            Column::Type => field.data_type.clone(),
            Column::Format => field.format.clone().unwrap_or_default(),
            Column::Label => field.label.clone().unwrap_or_default(),
            Column::Initial => field.initial.clone().unwrap_or_default(),
            Column::Mandatory => if field.mandatory { "yes" } else { "no" }.to_string(),
            Column::Extent => field
                .extent
                .filter(|e| *e > 0)
                .map(|e| e.to_string())
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    Text {
        row: usize,
        column: Column,
        field: String,
    },
    Type {
        row: usize,
        field: String,
        choice: usize,
    },
}

pub enum GridEvent {
    /// The field under the cursor.
    Cursor(Option<String>),
}

pub struct FieldGrid {
    session: Entity<Session>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    row: usize,
    column: usize,
    editing: Option<Editing>,
    input: Entity<InputState>,
    /// Whether the grid had the focus when it was drawn last.
    focused: bool,
    me: WeakEntity<FieldGrid>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GridEvent> for FieldGrid {}

impl Focusable for FieldGrid {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FieldGrid {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscriptions =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => {
                            this.commit(cx);
                            window.focus(&this.focus, cx);
                        }
                        InputEvent::Blur => this.commit(cx),
                        _ => {}
                    }
                }),
                cx.observe(&session, |this, _, cx| this.clamp(cx)),
            ];
        FieldGrid {
            session,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            row: 0,
            column: 0,
            editing: None,
            input,
            focused: false,
            me: cx.entity().downgrade(),
            _subscriptions: subscriptions,
        }
    }

    fn table(&self, cx: &App) -> Option<Rc<TableView>> {
        self.session.read(cx).table.clone()
    }

    fn clamp(&mut self, cx: &mut Context<Self>) {
        let count = self.table(cx).map_or(0, |t| t.fields.len());
        if self.row >= count && count > 0 {
            self.row = count - 1;
        }
        if count == 0 {
            self.editing = None;
        }
    }

    /// The field under the cursor.
    #[must_use]
    pub fn cursor_field(&self, cx: &App) -> Option<String> {
        let table = self.table(cx)?;
        table.fields.get(self.row).map(|f| f.name.clone())
    }

    /// Moves the cursor to a field by name and starts editing it when asked.
    pub fn go_to(&mut self, name: &str, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        if let Some(row) = table
            .fields
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
        {
            self.row = row;
            self.column = 0;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            window.focus(&self.focus, cx);
            if edit {
                self.start_edit(None, window, cx);
            }
            self.moved(cx);
        }
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let field = self.cursor_field(cx);
        cx.emit(GridEvent::Cursor(field));
        cx.notify();
    }

    fn step(&mut self, rows: isize, columns: isize, cx: &mut Context<Self>) {
        let count = self.table(cx).map_or(0, |t| t.fields.len());
        if count == 0 {
            return;
        }
        self.row = self.row.saturating_add_signed(rows).min(count - 1);
        self.column = self
            .column
            .saturating_add_signed(columns)
            .min(COLUMNS.len() - 1);
        self.scroll
            .scroll_to_item(self.row, ScrollStrategy::Nearest);
        self.moved(cx);
    }

    fn edge(&mut self, last: bool, cx: &mut Context<Self>) {
        if self.editing.is_none() {
            self.column = if last { COLUMNS.len() - 1 } else { 0 };
            self.moved(cx);
        }
    }

    /// Moves one cell on, to the next row after the last column.
    fn advance(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let count = self.table(cx).map_or(0, |t| t.fields.len());
        let last = COLUMNS.len() - 1;
        let (row, column) = match (forward, self.column) {
            (true, c) if c < last => (self.row, c + 1),
            (true, _) if self.row + 1 < count => (self.row + 1, 0),
            (false, c) if c > 0 => (self.row, c - 1),
            (false, _) if self.row > 0 => (self.row - 1, last),
            _ => return false,
        };
        self.row = row;
        self.column = column;
        self.scroll
            .scroll_to_item(self.row, ScrollStrategy::Nearest);
        self.moved(cx);
        true
    }

    fn start_edit(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        let Some(field) = table.fields.get(self.row) else {
            return;
        };
        let column = COLUMNS[self.column];
        match column {
            Column::Mandatory => self.toggle(cx),
            Column::Type => {
                let choice = df::TYPES
                    .iter()
                    .position(|t| *t == field.data_type)
                    .unwrap_or(0);
                self.editing = Some(Editing::Type {
                    row: self.row,
                    field: field.name.clone(),
                    choice,
                });
            }
            _ => {
                let value = text.map_or_else(|| column.text(field), str::to_string);
                self.input.update(cx, |input, cx| {
                    input.set_value(value, window, cx);
                    input.focus(window, cx);
                });
                self.editing = Some(Editing::Text {
                    row: self.row,
                    column,
                    field: field.name.clone(),
                });
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        let Some(field) = table.fields.get(self.row) else {
            return;
        };
        if COLUMNS[self.column] != Column::Mandatory {
            return;
        }
        let object = df::field(&table.name, &field.name);
        let edit = if field.mandatory {
            Edit::Unset {
                object,
                keyword: "MANDATORY".into(),
            }
        } else {
            Edit::Set {
                object,
                attribute: AttributeEdit {
                    keyword: "MANDATORY".into(),
                    value: None,
                },
            }
        };
        self.session.update(cx, |s, cx| s.edit(vec![edit], cx));
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// Ends editing and sends the change, if any.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let Some(table) = self.table(cx) else {
            return;
        };
        let edits = match editing {
            Editing::Text { column, field, .. } => {
                let value = self.input.read(cx).value().to_string();
                let Some(view) = table.fields.iter().find(|f| f.name == field) else {
                    return;
                };
                text_edits(&table.name, view, column, value.trim())
            }
            Editing::Type { field, choice, .. } => {
                let Some(view) = table.fields.iter().find(|f| f.name == field) else {
                    return;
                };
                let data_type = df::TYPES[choice];
                if data_type == view.data_type {
                    Vec::new()
                } else {
                    vec![Edit::SetType {
                        object: df::field(&table.name, &view.name),
                        data_type: data_type.to_string(),
                    }]
                }
            }
        };
        self.session.update(cx, |s, cx| s.edit(edits, cx));
        cx.notify();
    }

    fn choose_type(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Editing::Type { choice, .. }) = &mut self.editing {
            *choice = index.min(df::TYPES.len() - 1);
            self.commit_and_focus(window, cx);
        }
    }

    /// A letter or a digit on a cell starts its edit with that text.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let modified = keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform;
        if self.editing.is_some() || modified {
            return;
        }
        let Some(text) = keys.key_char.as_deref() else {
            return;
        };
        let printable =
            text.chars().count() == 1 && !text.chars().any(|c| c.is_control() || c == ' ');
        let column = COLUMNS[self.column];
        if !printable || matches!(column, Column::Mandatory | Column::Type) {
            return;
        }
        self.start_edit(Some(text), window, cx);
        cx.stop_propagation();
    }

    fn on_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Editing::Type { choice, .. }) = &mut self.editing {
            *choice = choice.saturating_sub(1);
            cx.notify();
            return;
        }
        self.commit_and_focus(window, cx);
        self.step(-1, 0, cx);
    }

    fn on_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Editing::Type { choice, .. }) = &mut self.editing {
            *choice = (*choice + 1).min(df::TYPES.len() - 1);
            cx.notify();
            return;
        }
        self.commit_and_focus(window, cx);
        self.step(1, 0, cx);
    }

    fn commit_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit(cx);
            window.focus(&self.focus, cx);
        }
    }

    fn on_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was_editing = self.editing.is_some();
        if !was_editing {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            return;
        }
        self.commit_and_focus(window, cx);
        if self.advance(forward, cx) && was_editing && COLUMNS[self.column] != Column::Mandatory {
            self.start_edit(None, window, cx);
        }
    }

    fn on_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit_and_focus(window, cx);
        } else {
            self.start_edit(None, window, cx);
        }
    }
}

/// The edits that make the cell hold `value`.
fn text_edits(table: &str, view: &FieldView, column: Column, value: &str) -> Vec<Edit> {
    if value == column.text(view) {
        return Vec::new();
    }
    let object = df::field(table, &view.name);
    let set = |keyword: &str, value: String| Edit::Set {
        object: object.clone(),
        attribute: AttributeEdit {
            keyword: keyword.into(),
            value: Some(value),
        },
    };
    match column {
        Column::Name if !value.is_empty() => vec![Edit::Rename {
            object,
            new_name: value.to_string(),
        }],
        Column::Format => vec![set("FORMAT", value.to_string())],
        Column::Label if value.is_empty() => vec![Edit::Unset {
            object,
            keyword: "LABEL".into(),
        }],
        Column::Label => vec![set("LABEL", value.to_string())],
        Column::Initial => vec![set("INITIAL", value.to_string())],
        Column::Extent if value.is_empty() || value == "0" => {
            vec![Edit::Unset {
                object,
                keyword: "EXTENT".into(),
            }]
        }
        Column::Extent => vec![set("EXTENT", value.to_string())],
        _ => Vec::new(),
    }
}

impl FieldGrid {
    fn cell(&self, field: &FieldView, row: usize, index: usize, cx: &App) -> gpui_kit::AnyElement {
        let focused = self.focused;
        let look = *Look::global(cx);
        let column = COLUMNS[index];
        let at_cursor = row == self.row && index == self.column;
        let editing_here = match &self.editing {
            Some(Editing::Text {
                row: r, column: c, ..
            }) => *r == row && *c == column,
            Some(Editing::Type { row: r, .. }) => *r == row && column == Column::Type,
            None => false,
        };
        let text = column.text(field);
        let cell = div()
            .id(ElementId::NamedInteger(
                SharedString::from(format!("cell-{index}")),
                row as u64,
            ))
            .test_support()
            .role(Role::Cell)
            .aria_label(SharedString::from(format!("{} {}", column.title(), text)))
            .aria_selected(at_cursor)
            .aria_row_index(row + 2)
            .aria_column_index(index + 1)
            .size_full()
            .px(look.grid(2))
            .flex()
            .items_center()
            .min_w_0()
            .when(at_cursor && focused, |this| {
                this.border_1()
                    .border_color(look.c(|p| p.accent))
                    .rounded(look.grid(1))
            })
            .when(column == Column::Name, |this| {
                this.font_weight(gpui_kit::FontWeight::MEDIUM)
            });
        if editing_here && column != Column::Type {
            return cell
                .px(look.grid(0))
                .child(
                    Input::new(&self.input)
                        .id("cell-editor")
                        .aria_label(column.title())
                        .small()
                        .w_full(),
                )
                .into_any_element();
        }
        if let (true, Some(Editing::Type { choice, .. })) = (editing_here, &self.editing) {
            let menu = gpui_kit::deferred(gpui_kit::anchored().snap_to_window().child(type_menu(
                *choice,
                self.me.clone(),
                cx,
            )));
            return cell
                .child(div().truncate().child(SharedString::from(text)))
                .child(div().absolute().top(look.grid(7)).left_0().child(menu))
                .relative()
                .into_any_element();
        }
        cell.child(cell_text(column, field, text, cx))
            .into_any_element()
    }
}

fn cell_text(column: Column, field: &FieldView, text: String, cx: &App) -> gpui_kit::Div {
    let look = *Look::global(cx);
    match column {
        Column::Mandatory => div().child(if field.mandatory { "✓" } else { "" }),
        Column::Type | Column::Format | Column::Initial => div()
            .font_family(
                gpui_kit::component::Theme::global(cx)
                    .mono_font_family
                    .clone(),
            )
            .text_xs()
            .text_color(look.c(|p| p.text_muted))
            .truncate()
            .child(SharedString::from(text)),
        _ => div().truncate().child(SharedString::from(text)),
    }
}

fn header(cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .id("grid-header")
        .test_support()
        .role(Role::Row)
        .aria_label("Columns")
        .aria_row_index(1)
        .flex_none()
        .h(look.grid(8))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(look.c(|p| p.border))
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(look.c(|p| p.text_muted))
        .children(COLUMNS.iter().enumerate().map(|(index, column)| {
            div()
                .id(ElementId::NamedInteger("grid-column".into(), index as u64))
                .test_support()
                .role(Role::ColumnHeader)
                .aria_label(column.title())
                .aria_column_index(index + 1)
                .px(look.grid(2))
                .min_w_0()
                .truncate()
                .when_some(column.width(), |this, w| this.w(look.grid(w)).flex_none())
                .when(column.width().is_none(), |this| {
                    this.flex_basis(look.grid(LABEL_MAX))
                        .flex_shrink(1.)
                        .min_w(look.grid(LABEL_MIN))
                })
                .child(column.title())
        }))
        .child(div().flex_1())
}

fn type_menu(choice: usize, grid: WeakEntity<FieldGrid>, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .id("type-menu")
        .test_support()
        .role(Role::ListBox)
        .aria_label("Type")
        .w(look.grid(36))
        .py(look.grid(1))
        .rounded(look.grid(2))
        .border_1()
        .border_color(look.c(|p| p.border_strong))
        .bg(look.c(|p| p.raised))
        .shadow_lg()
        .children(df::TYPES.iter().enumerate().map(|(index, name)| {
            div()
                .id(ElementId::NamedInteger("type".into(), index as u64))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(*name)
                .aria_selected(index == choice)
                .mx(look.grid(1))
                .px(look.grid(2))
                .h(look.grid(6))
                .flex()
                .items_center()
                .rounded(look.grid(1))
                .text_sm()
                .cursor_pointer()
                .when(index == choice, |this| this.bg(look.c(|p| p.selection)))
                .when(index != choice, |this| {
                    this.hover(|s| s.bg(look.c(|p| p.hover)))
                })
                .child(*name)
                .on_click({
                    let grid = grid.clone();
                    move |_, window, cx| {
                        grid.update(cx, |grid, cx| grid.choose_type(index, window, cx))
                            .ok();
                    }
                })
        }))
}

impl Render for FieldGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let table = self.table(cx);
        self.focused = self.focus.contains_focused(window, cx);
        let count = table.as_ref().map_or(0, |t| t.fields.len());
        let this = cx.entity();
        let list = uniform_list("field-rows", count, move |range, _, cx| {
            let grid = this.read(cx);
            let Some(table) = grid.table(cx) else {
                return Vec::new();
            };
            range
                .filter_map(|row| table.fields.get(row).map(|f| (row, f)))
                .map(|(row, field)| grid.row(field, row, &this, cx))
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1();
        div()
            .id("fields")
            .test_support()
            .key_context(GRID)
            .track_focus(&self.focus)
            .role(Role::Grid)
            .aria_label("Fields of the table")
            .aria_row_count(count + 1)
            .aria_column_count(COLUMNS.len())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &CellUp, w, cx| this.on_up(w, cx)))
            .on_action(cx.listener(|this, _: &CellDown, w, cx| this.on_down(w, cx)))
            .on_action(cx.listener(|this, _: &CellLeft, _, cx| {
                if this.editing.is_none() {
                    this.step(0, -1, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &CellRight, _, cx| {
                if this.editing.is_none() {
                    this.step(0, 1, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &CellNext, w, cx| this.on_tab(true, w, cx)))
            .on_action(cx.listener(|this, _: &CellPrevious, w, cx| this.on_tab(false, w, cx)))
            .on_action(cx.listener(|this, _: &CellEdit, w, cx| this.on_enter(w, cx)))
            .on_action(cx.listener(|this, _: &CellToggle, _, cx| this.toggle(cx)))
            .on_action(cx.listener(|this, _: &CellFirst, _, cx| this.edge(false, cx)))
            .on_action(cx.listener(|this, _: &CellLast, _, cx| this.edge(true, cx)))
            .on_action(cx.listener(|this, _: &CellCancel, w, cx| {
                if !this.cancel(w, cx) {
                    cx.propagate();
                }
            }))
            .child(
                div()
                    .id("grid-scroll")
                    .size_full()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .size_full()
                            .min_w(look.grid(GRID_MIN))
                            .flex()
                            .flex_col()
                            .child(header(cx))
                            .when(count == 0, |this| this.child(quiet("No fields yet.", cx)))
                            .child(list),
                    ),
            )
    }
}

impl FieldGrid {
    fn row(
        &self,
        field: &FieldView,
        row: usize,
        this: &Entity<FieldGrid>,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        let look = *Look::global(cx);
        let selected = row == self.row;
        div()
            .id(ElementId::NamedInteger("field".into(), row as u64))
            .test_support()
            .role(Role::Row)
            .aria_label(SharedString::from(field.name.clone()))
            .aria_selected(selected)
            .aria_row_index(row + 2)
            .w_full()
            .h(look.grid(7))
            .flex()
            .items_center()
            .text_sm()
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .when(selected, |this| this.bg(look.c(|p| p.selection)))
            .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
            .children((0..COLUMNS.len()).map(|index| {
                let this = this.clone();
                div()
                    .id(ElementId::NamedInteger(
                        SharedString::from(format!("hit-{index}")),
                        row as u64,
                    ))
                    .test_support()
                    .h_full()
                    .min_w_0()
                    .when_some(COLUMNS[index].width(), |d, w| d.w(look.grid(w)).flex_none())
                    .when(COLUMNS[index].width().is_none(), |d| {
                        d.flex_basis(look.grid(LABEL_MAX))
                            .flex_shrink(1.)
                            .min_w(look.grid(LABEL_MIN))
                    })
                    .child(self.cell(field, row, index, cx))
                    .on_click(move |event, window, cx| {
                        this.update(cx, |grid, cx| {
                            grid.clicked((row, index), event.click_count(), window, cx)
                        });
                    })
            }))
            .child(div().flex_1())
            .into_any_element()
    }

    fn clicked(
        &mut self,
        (row, column): (usize, usize),
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.row == row && self.column == column;
        if self.editing.is_some() {
            self.commit(cx);
        }
        self.row = row;
        self.column = column;
        window.focus(&self.focus, cx);
        if same || clicks > 1 {
            self.start_edit(None, window, cx);
        }
        self.moved(cx);
    }
}
