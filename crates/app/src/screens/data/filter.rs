//! The row filter: conditions on fields, joined with AND, that the database
//! answers with an index when it can.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{Disableable as _, IconName, IndexPath, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Role, SharedString, Window, div};
use oxabl_schema_api::{FilterOp, RowFilter, TableView};
use oxabl_schema_link::FILTERS_MAX;

use super::DataScreen;
use crate::theme::Look;
use crate::widgets::{caption, icon_button};

const OPS: [(FilterOp, &str); 6] = [
    (FilterOp::Equals, "="),
    (FilterOp::Begins, "begins"),
    (FilterOp::Contains, "contains"),
    (FilterOp::Greater, ">"),
    (FilterOp::Less, "<"),
    (FilterOp::Unknown, "is unknown"),
];

/// One condition as the person edits it.
pub(super) struct Condition {
    field: Entity<SelectState<Vec<SharedString>>>,
    op: Entity<SelectState<Vec<SharedString>>>,
    value: Entity<InputState>,
}

/// The names that a filter takes: each field, and each element of an array.
fn field_names(view: &TableView) -> Vec<SharedString> {
    let mut names = Vec::with_capacity(view.fields.len());
    for field in &view.fields {
        match field.extent.filter(|e| *e > 0) {
            Some(extent) => names
                .extend((1..=extent).map(|at| SharedString::from(format!("{}[{at}]", field.name)))),
            None => names.push(SharedString::from(field.name.clone())),
        }
    }
    names
}

fn op_label(op: FilterOp) -> &'static str {
    OPS.iter().find(|(o, _)| *o == op).map_or("=", |(_, l)| l)
}

fn op_of(label: &str) -> FilterOp {
    OPS.iter()
        .find(|(_, l)| *l == label)
        .map_or(FilterOp::Equals, |(o, _)| *o)
}

/// "Name begins Zoë", "Since is unknown".
pub(super) fn describe(filter: &RowFilter) -> String {
    match (&filter.value, filter.op) {
        (_, FilterOp::Unknown) | (None, _) => format!("{} {}", filter.field, op_label(filter.op)),
        (Some(value), op) => format!("{} {} {value}", filter.field, op_label(op)),
    }
}

impl DataScreen {
    pub(super) fn new_condition(
        &self,
        filter: Option<&RowFilter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Condition {
        let names = self.view.as_deref().map(field_names).unwrap_or_default();
        let field_at = filter.and_then(|f| names.iter().position(|n| n.as_ref() == f.field));
        let op_at = OPS
            .iter()
            .position(|(o, _)| Some(*o) == filter.map(|f| f.op))
            .unwrap_or(0);
        let labels: Vec<SharedString> = OPS.iter().map(|(_, l)| SharedString::from(*l)).collect();
        let value = filter.and_then(|f| f.value.clone()).unwrap_or_default();
        Condition {
            field: cx.new(|cx| {
                SelectState::new(names, field_at.map(IndexPath::new), window, cx).searchable(true)
            }),
            op: cx.new(|cx| SelectState::new(labels, Some(IndexPath::new(op_at)), window, cx)),
            value: cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("Value");
                state.set_value(value, window, cx);
                state
            }),
        }
    }

    pub(super) fn add_condition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conditions.len() >= FILTERS_MAX || self.view.is_none() {
            return;
        }
        let condition = self.new_condition(None, window, cx);
        self.conditions.push(condition);
        self.filter_open = true;
        cx.notify();
    }

    /// The filters that the conditions say; a condition with no field is left out.
    pub(super) fn written(&self, cx: &Context<Self>) -> Vec<RowFilter> {
        self.conditions
            .iter()
            .filter_map(|c| {
                let field = c.field.read(cx).selected_value()?.to_string();
                let op =
                    c.op.read(cx)
                        .selected_value()
                        .map_or(FilterOp::Equals, |l| op_of(l));
                let text = c.value.read(cx).value().trim().to_string();
                let value = (op != FilterOp::Unknown).then_some(text);
                Some(RowFilter { field, op, value })
            })
            .collect()
    }

    pub(super) fn apply_filters(&mut self, cx: &mut Context<Self>) {
        self.applied = self.written(cx);
        self.reload(cx);
    }

    pub(super) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.conditions.clear();
        self.filter_open = false;
        self.saved_name = None;
        self.saved_dirty = true;
        if !self.applied.is_empty() {
            self.applied.clear();
            self.reload(cx);
        }
        cx.notify();
    }

    /// Adds a condition that the cell under the cursor holds its value, and applies it.
    pub(super) fn filter_by_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.pages.row(self.row) else {
            return;
        };
        let Some(field) = self.pages.fields.get(self.column).cloned() else {
            return;
        };
        let value = row.values.get(self.column).cloned().flatten();
        let filter = RowFilter {
            field,
            op: if value.is_some() {
                FilterOp::Equals
            } else {
                FilterOp::Unknown
            },
            value,
        };
        if self.conditions.len() >= FILTERS_MAX {
            return;
        }
        let condition = self.new_condition(Some(&filter), window, cx);
        self.conditions.push(condition);
        self.filter_open = true;
        self.apply_filters(cx);
    }

    fn condition_row(
        &self,
        at: usize,
        condition: &Condition,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let unknown = condition
            .op
            .read(cx)
            .selected_value()
            .is_some_and(|l| op_of(l) == FilterOp::Unknown);
        div()
            .id(("data-condition", at as u64))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Condition {}", at + 1)))
            .flex()
            .items_center()
            .gap(look.grid(1))
            .child(caption(if at == 0 { "Where" } else { "and" }, cx).w(look.grid(12)))
            .child(
                div().w(look.grid(48)).child(
                    Select::new(&condition.field)
                        .id(("data-filter-field", at as u64))
                        .placeholder("Field")
                        .accessibility_label("Field")
                        .small(),
                ),
            )
            .child(
                div().w(look.grid(28)).child(
                    Select::new(&condition.op)
                        .id(("data-filter-op", at as u64))
                        .accessibility_label("Compare")
                        .small(),
                ),
            )
            .when(!unknown, |d| {
                d.child(
                    div().w(look.grid(56)).child(
                        Input::new(&condition.value)
                            .id(("data-filter-value", at as u64))
                            .aria_label("Value")
                            .small(),
                    ),
                )
            })
            .child(
                icon_button(
                    ("data-filter-remove", at as u64),
                    IconName::Close,
                    "Remove the condition",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if at < this.conditions.len() {
                        this.conditions.remove(at);
                        cx.notify();
                    }
                })),
            )
    }

    pub(super) fn filter_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.filter_open || self.view.is_none() {
            return None;
        }
        let look = *Look::global(cx);
        let rows: Vec<_> = self
            .conditions
            .iter()
            .enumerate()
            .map(|(at, c)| self.condition_row(at, c, cx).into_any_element())
            .collect();
        let full = self.conditions.len() >= FILTERS_MAX;
        Some(
            div()
                .id("data-filter")
                .test_support()
                .role(Role::Form)
                .aria_label("Filter the rows")
                .flex_none()
                .p(look.grid(2))
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .border_b_1()
                .border_color(look.c(|p| p.border))
                .bg(look.c(|p| p.surface))
                .children(rows)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(look.grid(1))
                        .pl(look.grid(13))
                        .child(
                            Button::new("data-filter-add")
                                .small()
                                .ghost()
                                .icon(IconName::Plus)
                                .label("Condition")
                                .accessibility_label("Add a condition")
                                .disabled(full)
                                .on_click(cx.listener(|this, _, w, cx| this.add_condition(w, cx))),
                        )
                        .child(
                            Button::new("data-filter-apply")
                                .small()
                                .primary()
                                .label("Apply")
                                .accessibility_label("Apply the filter")
                                .on_click(cx.listener(|this, _, _, cx| this.apply_filters(cx))),
                        )
                        .child(
                            Button::new("data-filter-clear")
                                .small()
                                .ghost()
                                .label("Clear")
                                .accessibility_label("Clear the filter")
                                .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx))),
                        )
                        .child(div().flex_1())
                        .child(self.saved_controls(cx)),
                ),
        )
    }
}
