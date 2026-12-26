//! The grid of fields, with editing in place.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, WindowExt as _};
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
    CellRight, CellToggle, CellUp, CopyFields, CursorDown, CursorUp, GRID_KEYS, MoveDown, MoveUp,
    SelectAll, SelectDown, SelectUp, ToggleMark,
};
use crate::session::{Session, SessionEvent};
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
    /// How many fields are chosen changed.
    Chosen,
}

pub struct FieldGrid {
    session: Entity<Session>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    row: usize,
    column: usize,
    editing: Option<Editing>,
    /// The chosen fields, by name. Empty means the field under the cursor.
    marked: BTreeSet<String>,
    /// Where a range of chosen fields starts.
    anchor: Option<usize>,
    /// The table whose fields `marked` names.
    marked_in: String,
    /// The field that the cursor follows when the table comes back in a new order.
    follow: Option<String>,
    /// The field that the cursor is on, so that rows that move or go do not move the cursor.
    named: Option<String>,
    /// Whether the field of the cursor went from the table.
    lost: bool,
    /// A rename of the field under the cursor that was sent, as old and new name.
    renaming: Option<(String, String)>,
    /// Whether the cursor followed its field to a new name, which the screen has yet to hear.
    followed: bool,
    /// The index in the table of the field on each row, in the order of `ORDER`.
    shown: Rc<[usize]>,
    shown_for: Option<Rc<TableView>>,
    /// A value sent to the engine, shown until the table comes back.
    sent: Option<(BTreeSet<String>, Column, String)>,
    /// The count of chosen fields that the screen knows.
    told: usize,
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
                cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
                    if matches!(event, SessionEvent::Failed(_)) && this.sent.take().is_some() {
                        cx.notify();
                    }
                }),
            ];
        FieldGrid {
            session,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            row: 0,
            column: 0,
            editing: None,
            marked: BTreeSet::new(),
            marked_in: String::new(),
            anchor: None,
            follow: None,
            named: None,
            lost: false,
            renaming: None,
            followed: false,
            shown: Rc::from(Vec::new()),
            shown_for: None,
            sent: None,
            told: 0,
            input,
            focused: false,
            me: cx.entity().downgrade(),
            _subscriptions: subscriptions,
        }
    }

    fn table(&self, cx: &App) -> Option<Rc<TableView>> {
        self.session.read(cx).table.clone()
    }

    /// Puts the rows in the order of `ORDER` when the table changed.
    fn sync(&mut self, table: Option<&Rc<TableView>>) {
        let same = match (table, &self.shown_for) {
            (Some(new), Some(old)) => Rc::ptr_eq(new, old),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let mut shown: Vec<usize> = (0..table.map_or(0, |t| t.fields.len())).collect();
        if let Some(table) = table {
            shown.sort_by_key(|&at| table.fields[at].order.unwrap_or(u32::MAX));
        }
        let kept = match (table, &self.shown_for) {
            (Some(new), Some(old)) => new.name == old.name,
            _ => false,
        };
        self.shown = Rc::from(shown);
        self.shown_for = table.cloned();
        self.sent = None;
        match table {
            Some(table) if kept => self.relocate(table),
            _ => {
                self.named = None;
                self.lost = false;
            }
        }
    }

    /// Keeps the cursor on its field when rows move, and takes it away when the field goes.
    fn relocate(&mut self, table: &TableView) {
        let Some(mut name) = self.named.clone() else {
            return;
        };
        if let Some((old, new)) = self.renaming.take()
            && old == name
            && self.row_of(table, &old).is_none()
            && self.row_of(table, &new).is_some()
        {
            self.followed = true;
            self.named = Some(new.clone());
            name = new;
        }
        match self.row_of(table, &name) {
            Some(row) => self.row = row,
            None => self.lost = true,
        }
    }

    fn field<'a>(&self, table: &'a TableView, row: usize) -> Option<&'a FieldView> {
        table.fields.get(*self.shown.get(row)?)
    }

    fn row_of(&self, table: &TableView, name: &str) -> Option<usize> {
        self.shown
            .iter()
            .position(|&at| table.fields.get(at).is_some_and(|f| f.name == name))
    }

    fn clamp(&mut self, cx: &mut Context<Self>) {
        let table = self.table(cx);
        self.sync(table.as_ref());
        if std::mem::take(&mut self.followed) {
            self.moved(cx);
        }
        let count = table.as_ref().map_or(0, |t| t.fields.len());
        if let Some(table) = &table {
            if let Some(name) = self.follow.take()
                && let Some(row) = self.row_of(table, &name)
            {
                self.row = row;
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            if self.marked_in != table.name {
                self.marked.clear();
                self.anchor = None;
                self.marked_in.clone_from(&table.name);
            }
            self.marked
                .retain(|name| table.fields.iter().any(|f| f.name == *name));
        } else {
            self.marked.clear();
        }
        if self.row >= count && count > 0 {
            self.row = count - 1;
        }
        if count == 0 {
            self.editing = None;
        }
        if self.named.is_none() && !self.lost {
            self.named = table
                .as_ref()
                .and_then(|t| self.field(t, self.row))
                .map(|f| f.name.clone());
        }
        self.tell_chosen(cx);
    }

    /// The field under the cursor.
    #[must_use]
    pub fn cursor_field(&self, cx: &App) -> Option<String> {
        if self.lost {
            return None;
        }
        let table = self.table(cx)?;
        self.field(&table, self.row).map(|f| f.name.clone())
    }

    /// Moves the cursor to a field by name and starts editing it when asked.
    pub fn go_to(&mut self, name: &str, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        self.sync(Some(&table));
        if let Some(row) = self.shown.iter().position(|&at| {
            table
                .fields
                .get(at)
                .is_some_and(|f| f.name.eq_ignore_ascii_case(name))
        }) {
            self.clear_marks();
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
        self.lost = false;
        let field = self.cursor_field(cx);
        self.named.clone_from(&field);
        cx.emit(GridEvent::Cursor(field));
        self.tell_chosen(cx);
        cx.notify();
    }

    fn tell_chosen(&mut self, cx: &mut Context<Self>) {
        if self.told != self.marked.len() {
            self.told = self.marked.len();
            cx.emit(GridEvent::Chosen);
        }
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

    fn clear_marks(&mut self) {
        self.marked.clear();
        self.anchor = None;
    }

    /// The chosen fields, in the order of the rows.
    #[must_use]
    pub fn chosen_fields(&self, cx: &App) -> Vec<String> {
        let Some(table) = self.table(cx) else {
            return Vec::new();
        };
        if self.marked.is_empty() {
            return self.cursor_field(cx).into_iter().collect();
        }
        self.shown
            .iter()
            .filter_map(|&at| table.fields.get(at))
            .filter(|f| self.marked.contains(&f.name))
            .map(|f| f.name.clone())
            .collect()
    }

    /// How many fields are chosen; 0 when only the field under the cursor counts.
    #[must_use]
    pub fn chosen_count(&self) -> usize {
        self.marked.len()
    }

    fn is_chosen(&self, row: usize, name: &str) -> bool {
        if self.marked.is_empty() {
            row == self.row && !self.lost
        } else {
            self.marked.contains(name)
        }
    }

    fn announce_chosen(&self, cx: &mut Context<Self>) {
        let count = self.marked.len().max(1);
        let text = match count {
            1 => "1 field chosen.".to_string(),
            n => format!("{n} fields chosen."),
        };
        self.session.update(cx, |s, cx| s.announce(text, cx));
    }

    /// Chooses the fields from the anchor to `row` and puts the cursor on `row`.
    fn choose_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        let count = table.fields.len();
        if count == 0 {
            return;
        }
        let row = row.min(count - 1);
        let anchor = *self.anchor.get_or_insert(self.row);
        let (low, high) = (anchor.min(row), anchor.max(row).min(count - 1));
        self.marked = (low..=high)
            .filter_map(|r| self.field(&table, r).map(|f| f.name.clone()))
            .collect();
        self.row = row;
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        self.moved(cx);
        self.announce_chosen(cx);
    }

    fn choose_step(&mut self, rows: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_and_focus(window, cx);
        self.choose_to(self.row.saturating_add_signed(rows), cx);
    }

    /// Adds the field on `row` to the chosen ones, or takes it out.
    fn toggle_mark(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        if self.marked.is_empty()
            && let Some(field) = self.field(&table, self.row)
        {
            self.marked.insert(field.name.clone());
        }
        if let Some(field) = self.field(&table, row) {
            if !self.marked.remove(&field.name) {
                self.marked.insert(field.name.clone());
            }
            self.row = row;
            self.anchor = Some(row);
        }
        self.moved(cx);
        self.announce_chosen(cx);
    }

    pub fn choose_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_and_focus(window, cx);
        let Some(table) = self.table(cx) else {
            return;
        };
        self.marked = table.fields.iter().map(|f| f.name.clone()).collect();
        self.anchor = Some(0);
        self.tell_chosen(cx);
        cx.notify();
        self.announce_chosen(cx);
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
        let Some(field) = self.field(&table, self.row) else {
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
        let Some(field) = self.field(&table, self.row) else {
            return;
        };
        if COLUMNS[self.column] != Column::Mandatory {
            return;
        }
        let mandatory = !field.mandatory;
        let targets = self.targets(&table, &field.name, Column::Mandatory);
        let edits: Vec<Edit> = targets
            .iter()
            .filter(|view| view.mandatory != mandatory)
            .map(|view| {
                let object = df::field(&table.name, &view.name);
                if mandatory {
                    Edit::Set {
                        object,
                        attribute: AttributeEdit {
                            keyword: "MANDATORY".into(),
                            value: None,
                        },
                    }
                } else {
                    Edit::Unset {
                        object,
                        keyword: "MANDATORY".into(),
                    }
                }
            })
            .collect();
        self.send_edits(edits, Column::Mandatory, targets.len(), cx);
    }

    /// The fields that an edit of `column` on `field` changes: the chosen ones when
    /// `field` is one of them, else `field` alone.
    fn targets<'a>(&self, table: &'a TableView, field: &str, column: Column) -> Vec<&'a FieldView> {
        let many = column != Column::Name && self.marked.len() > 1 && self.marked.contains(field);
        self.shown
            .iter()
            .filter_map(|&at| table.fields.get(at))
            .filter(|view| {
                if many {
                    self.marked.contains(&view.name)
                } else {
                    view.name == field
                }
            })
            .collect()
    }

    fn send_edits(
        &mut self,
        edits: Vec<Edit>,
        column: Column,
        fields: usize,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        self.session.update(cx, |s, cx| {
            if fields > 1 {
                let text = format!("{} set on {fields} fields.", column.title());
                s.edit_announced(edits, text, cx);
            } else {
                s.edit(edits, cx);
            }
        });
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
        let (column, targets, edits) = match editing {
            Editing::Text { column, field, .. } => {
                let value = self.input.read(cx).value().to_string();
                let targets = self.targets(&table, &field, column);
                let edits: Vec<Edit> = targets
                    .iter()
                    .flat_map(|view| text_edits(&table.name, view, column, value.trim()))
                    .collect();
                if !edits.is_empty() {
                    let names = targets.iter().map(|view| view.name.clone()).collect();
                    self.sent = Some((names, column, value.trim().to_string()));
                    if column == Column::Name && self.named.as_deref() == Some(field.as_str()) {
                        self.renaming = Some((field.clone(), value.trim().to_string()));
                    }
                }
                (column, targets.len(), edits)
            }
            Editing::Type { field, choice, .. } => {
                let data_type = df::TYPES[choice];
                let targets = self.targets(&table, &field, Column::Type);
                let edits = targets
                    .iter()
                    .filter(|view| view.data_type != data_type)
                    .map(|view| Edit::SetType {
                        object: df::field(&table.name, &view.name),
                        data_type: data_type.to_string(),
                    })
                    .collect();
                (Column::Type, targets.len(), edits)
            }
        };
        self.send_edits(edits, column, targets, cx);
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
        self.clear_marks();
        self.step(-1, 0, cx);
    }

    fn on_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Editing::Type { choice, .. }) = &mut self.editing {
            *choice = (*choice + 1).min(df::TYPES.len() - 1);
            cx.notify();
            return;
        }
        self.commit_and_focus(window, cx);
        self.clear_marks();
        self.step(1, 0, cx);
    }

    /// Accepts the cell that is being edited, before the table in view changes.
    pub fn finish_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit(cx);
        }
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

    /// Esc ends an edit, then lets go of the chosen fields, then goes to the window.
    fn on_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel(window, cx) {
            return;
        }
        if self.marked.is_empty() {
            cx.propagate();
        } else {
            self.clear_marks();
            self.tell_chosen(cx);
            cx.notify();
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

/// The `ORDER` that each row gets: the ones the fields have, from low to high, when
/// no two are the same, else steps of ten.
fn order_slots(table: &TableView) -> Vec<u32> {
    let mut orders: Vec<u32> = table.fields.iter().filter_map(|f| f.order).collect();
    orders.sort_unstable();
    orders.dedup();
    if orders.len() == table.fields.len() {
        return orders;
    }
    (1..=table.fields.len())
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX).saturating_mul(10))
        .collect()
}

/// The rows after the chosen ones move one row up or down; `None` when they cannot.
fn arranged(shown: &[usize], picked: impl Fn(usize) -> bool, down: bool) -> Option<Vec<usize>> {
    let mut rows = shown.to_vec();
    let mut moved = false;
    let count = rows.len();
    if down {
        for at in (0..count.saturating_sub(1)).rev() {
            if picked(rows[at]) && !picked(rows[at + 1]) {
                rows.swap(at, at + 1);
                moved = true;
            }
        }
    } else {
        for at in 1..count {
            if picked(rows[at]) && !picked(rows[at - 1]) {
                rows.swap(at - 1, at);
                moved = true;
            }
        }
    }
    moved.then_some(rows)
}

/// A spreadsheet row of a field: name, type, format and label.
fn sheet_row(field: &FieldView) -> String {
    let clean = |text: &Option<String>| {
        text.as_deref()
            .unwrap_or_default()
            .replace(['\t', '\n'], " ")
    };
    format!(
        "{}\t{}\t{}\t{}\n",
        field.name,
        field.data_type,
        clean(&field.format),
        clean(&field.label)
    )
}

impl FieldGrid {
    /// Moves the chosen fields one row up or down by changing their `ORDER`.
    pub fn move_chosen(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_and_focus(window, cx);
        let Some(table) = self.table(cx) else {
            return;
        };
        self.sync(Some(&table));
        let chosen: BTreeSet<String> = self.chosen_fields(cx).into_iter().collect();
        let picked = |at: usize| {
            table
                .fields
                .get(at)
                .is_some_and(|f| chosen.contains(&f.name))
        };
        let Some(rows) = arranged(&self.shown, picked, down) else {
            let text = if down {
                "Already at the bottom."
            } else {
                "Already at the top."
            };
            self.session.update(cx, |s, cx| s.announce(text, cx));
            return;
        };
        let slots = order_slots(&table);
        let before = Rc::clone(&self.shown);
        let edits: Vec<Edit> = rows
            .iter()
            .zip(before.iter())
            .zip(slots)
            .filter_map(|((&at, &was), order)| {
                let field = table.fields.get(at)?;
                (at != was || field.order != Some(order)).then(|| Edit::Set {
                    object: df::field(&table.name, &field.name),
                    attribute: AttributeEdit {
                        keyword: "ORDER".into(),
                        value: Some(order.to_string()),
                    },
                })
            })
            .collect();
        self.follow = self.cursor_field(cx);
        self.anchor = None;
        self.shown = Rc::from(rows);
        if let Some(name) = &self.follow
            && let Some(row) = self.row_of(&table, name)
        {
            self.row = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        let text = if down { "Moved down." } else { "Moved up." };
        self.session
            .update(cx, |s, cx| s.edit_announced(edits, text.to_string(), cx));
    }

    /// Copies the chosen fields as rows of a spreadsheet, which Paste fields reads.
    pub fn copy_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        let names = self.chosen_fields(cx);
        let text: String = names
            .iter()
            .filter_map(|name| table.fields.iter().find(|f| f.name == *name))
            .map(sheet_row)
            .collect();
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        let message = match names.len() {
            1 => "1 field copied.".to_string(),
            n => format!("{n} fields copied."),
        };
        window.push_notification(
            gpui_kit::component::notification::Notification::success(message.clone()),
            cx,
        );
        self.session.update(cx, |s, cx| s.announce(message, cx));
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
    /// The text of a cell and what a screen reader says for it.
    fn cell_text(&self, field: &FieldView, column: Column) -> (String, String) {
        let text = match &self.sent {
            Some((names, sent, value)) if *sent == column && names.contains(&field.name) => {
                value.clone()
            }
            _ => column.text(field),
        };
        let spoken = match (column, text.is_empty()) {
            (Column::Name, _) => format!("Name {text}"),
            (_, true) => format!("{} empty, {}", column.title(), field.name),
            (_, false) => format!("{} {text}, {}", column.title(), field.name),
        };
        (text, spoken)
    }

    fn cell(
        &self,
        field: &FieldView,
        (row, index): (usize, usize),
        this: &Entity<FieldGrid>,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        let focused = self.focused;
        let this = this.clone();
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
        let (text, spoken) = self.cell_text(field, column);
        let cell = div()
            .id(ElementId::NamedInteger(
                SharedString::from(format!("cell-{index}")),
                row as u64,
            ))
            .test_support()
            .role(Role::Cell)
            .aria_label(SharedString::from(spoken))
            .aria_selected(at_cursor)
            .aria_row_index(row + 2)
            .aria_column_index(index + 1)
            .when(at_cursor, |cell| cell.aria_active_descendant())
            .h_full()
            .px(look.grid(2))
            .flex()
            .items_center()
            .min_w_0()
            .map(|d| sized(d, column, &look))
            .on_click(move |event, window, cx| {
                this.update(cx, |grid, cx| {
                    grid.cell_clicked((row, index), event, window, cx)
                });
            })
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
        styled_text(cell, column, field, text, cx).into_any_element()
    }
}

/// The element with the width of its column.
fn sized<E: Styled>(element: E, column: Column, look: &Look) -> E {
    match column.width() {
        Some(width) => element.w(look.grid(width)).flex_none(),
        None => element
            .flex_basis(look.grid(LABEL_MAX))
            .flex_shrink(1.)
            .min_w(look.grid(LABEL_MIN)),
    }
}

/// The cell with its text, in the style of its column.
fn styled_text<E: Styled + ParentElement>(
    cell: E,
    column: Column,
    field: &FieldView,
    text: String,
    cx: &App,
) -> E {
    let look = *Look::global(cx);
    match column {
        Column::Mandatory => cell.child(if field.mandatory { "✓" } else { "" }),
        Column::Type | Column::Format | Column::Initial => cell
            .font_family(
                gpui_kit::component::Theme::global(cx)
                    .mono_font_family
                    .clone(),
            )
            .text_xs()
            .text_color(look.c(|p| p.text_muted))
            .child(clipped(text)),
        _ => cell.child(clipped(text)),
    }
}

/// Text that ends in an ellipsis when its cell is too narrow.
fn clipped(text: String) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .child(SharedString::from(text))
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

/// The actions that choose, move and copy several fields.
fn choice_actions<E: InteractiveElement>(element: E, cx: &mut Context<FieldGrid>) -> E {
    element
        .on_action(cx.listener(|this, _: &SelectUp, w, cx| this.choose_step(-1, w, cx)))
        .on_action(cx.listener(|this, _: &SelectDown, w, cx| this.choose_step(1, w, cx)))
        .on_action(cx.listener(|this, _: &CursorUp, w, cx| {
            this.commit_and_focus(w, cx);
            this.step(-1, 0, cx);
        }))
        .on_action(cx.listener(|this, _: &CursorDown, w, cx| {
            this.commit_and_focus(w, cx);
            this.step(1, 0, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleMark, _, cx| this.toggle_mark(this.row, cx)))
        .on_action(cx.listener(|this, _: &SelectAll, w, cx| this.choose_all(w, cx)))
        .on_action(cx.listener(|this, _: &MoveUp, w, cx| this.move_chosen(false, w, cx)))
        .on_action(cx.listener(|this, _: &MoveDown, w, cx| this.move_chosen(true, w, cx)))
        .on_action(cx.listener(|this, _: &CopyFields, w, cx| this.copy_chosen(w, cx)))
}

impl Render for FieldGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let table = self.table(cx);
        self.sync(table.as_ref());
        self.focused = self.focus.contains_focused(window, cx);
        let count = table.as_ref().map_or(0, |t| t.fields.len());
        let this = cx.entity();
        let list = uniform_list("field-rows", count, move |range, _, cx| {
            let grid = this.read(cx);
            let Some(table) = grid.table(cx) else {
                return Vec::new();
            };
            range
                .filter_map(|row| grid.field(&table, row).map(|f| (row, f)))
                .map(|(row, field)| grid.row(field, row, &this, cx))
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1();
        let root = div()
            .id("fields")
            .test_support()
            .key_context(GRID_KEYS)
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
            .on_action(cx.listener(|this, _: &CellCancel, w, cx| this.on_cancel(w, cx)));
        choice_actions(root, cx).child(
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
        let selected = self.is_chosen(row, &field.name);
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
            .when(selected && self.marked.len() > 1, |this| {
                this.relative().child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(look.grid(1))
                        .bg(look.c(|p| p.accent)),
                )
            })
            .children((0..COLUMNS.len()).map(|index| self.cell(field, (row, index), this, cx)))
            .child(div().flex_1())
            .into_any_element()
    }

    /// A click chooses a range with Shift, one more field with Ctrl, else moves there.
    fn cell_clicked(
        &mut self,
        (row, column): (usize, usize),
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = event.modifiers();
        if !keys.shift && !keys.control && !keys.platform {
            self.clicked((row, column), event.click_count(), window, cx);
            return;
        }
        self.commit_and_focus(window, cx);
        window.focus(&self.focus, cx);
        if keys.shift {
            self.choose_to(row, cx);
        } else {
            self.toggle_mark(row, cx);
        }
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
        let name = self
            .table(cx)
            .and_then(|t| self.field(&t, row).map(|f| f.name.clone()))
            .unwrap_or_default();
        if !((same || clicks > 1) && self.marked.contains(&name)) {
            self.clear_marks();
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
