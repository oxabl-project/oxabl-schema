//! The indexes of a table, and an editor of the order and direction of their fields.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Role,
    SharedString, Subscription, Window, div,
};
use oxabl_schema_api::{Edit, IndexFieldView, IndexView, TableView};

use super::df;
use crate::actions::{CellDown, CellFirst, CellLast, CellNext, CellPrevious, CellUp, GRID_KEYS};
use crate::session::{Session, SessionEvent};
use crate::theme::Look;
use crate::widgets::{caption, icon_button, quiet};

pub enum IndexEvent {
    Cursor(Option<String>),
}

pub struct IndexPanel {
    session: Entity<Session>,
    focus: FocusHandle,
    selected: Option<String>,
    add: Entity<SelectState<Vec<SharedString>>>,
    /// The choices of `add`, to know when to set them again.
    choices: Vec<SharedString>,
    /// The last change sent and the table it was made on, until the table comes back.
    sent: Option<(Rc<TableView>, IndexView)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<IndexEvent> for IndexPanel {}

impl Focusable for IndexPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl IndexPanel {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let add = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let subscriptions = vec![
            cx.subscribe_in(
                &add,
                window,
                |this, _, event: &SelectEvent<Vec<SharedString>>, _, cx| {
                    let SelectEvent::Confirm(Some(name)) = event else {
                        return;
                    };
                    let name = name.to_string();
                    this.change(cx, |index| {
                        index.fields.push(IndexFieldView {
                            name,
                            ascending: true,
                            abbreviated: false,
                        });
                    });
                },
            ),
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.subscribe(&session, |this, _, event: &SessionEvent, _| {
                if matches!(event, SessionEvent::Failed(_)) {
                    this.sent = None;
                }
            }),
        ];
        IndexPanel {
            session,
            focus: cx.focus_handle().tab_stop(true),
            selected: None,
            add,
            choices: Vec::new(),
            sent: None,
            _subscriptions: subscriptions,
        }
    }

    fn table(&self, cx: &App) -> Option<Rc<TableView>> {
        self.session.read(cx).table.clone()
    }

    fn current(&self, cx: &App) -> Option<(Rc<TableView>, usize)> {
        let table = self.table(cx)?;
        let name = self.selected.as_ref()?;
        let at = table.indexes.iter().position(|i| &i.name == name)?;
        Some((table, at))
    }

    /// The index under the cursor: the selected one, or the first.
    #[must_use]
    pub fn cursor_index(&self, cx: &App) -> Option<String> {
        self.selected.clone().or_else(|| {
            let table = self.table(cx)?;
            table.indexes.first().map(|i| i.name.clone())
        })
    }

    pub fn go_to(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(name.to_string());
        window.focus(&self.focus, cx);
        cx.emit(IndexEvent::Cursor(self.selected.clone()));
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(table) = self.table(cx) else {
            return;
        };
        if table.indexes.is_empty() {
            return;
        }
        let last = table.indexes.len() - 1;
        let at = self
            .selected
            .as_ref()
            .and_then(|name| table.indexes.iter().position(|i| &i.name == name))
            .map_or(0, |at| at.saturating_add_signed(delta).min(last));
        self.selected = Some(table.indexes[at].name.clone());
        cx.emit(IndexEvent::Cursor(self.selected.clone()));
        cx.notify();
    }

    /// Writes the index again with a change, as one step of undo.
    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut IndexView)) {
        let Some((table, at)) = self.current(cx) else {
            return;
        };
        let sent = self.sent.take();
        let mut index = match sent {
            Some((from, sent))
                if Rc::ptr_eq(&from, &table) && sent.name == table.indexes[at].name =>
            {
                sent
            }
            _ => table.indexes[at].clone(),
        };
        let before = index.clone();
        f(&mut index);
        if index == before || index.fields.is_empty() {
            self.sent = Some((table, before));
            return;
        }
        self.sent = Some((table.clone(), index.clone()));
        let edits = vec![
            Edit::Remove {
                object: df::index(&table.name, &index.name),
            },
            Edit::Add {
                df: df::index_text(&table.name, &index),
            },
        ];
        self.session.update(cx, |s, cx| s.edit(edits, cx));
    }

    fn sync_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices: Vec<SharedString> = match self.current(cx) {
            Some((table, at)) => table
                .fields
                .iter()
                .filter(|f| !table.indexes[at].fields.iter().any(|p| p.name == f.name))
                .map(|f| SharedString::from(f.name.clone()))
                .collect(),
            None => Vec::new(),
        };
        if choices != self.choices {
            self.choices = choices.clone();
            self.add
                .update(cx, |state, cx| state.set_items(choices, window, cx));
        }
    }
}

fn flags(index: &IndexView) -> String {
    let mut parts = Vec::new();
    if index.primary {
        parts.push("primary");
    }
    if index.unique {
        parts.push("unique");
    }
    if index.word {
        parts.push("word");
    }
    if index.inactive {
        parts.push("inactive");
    }
    parts.join(" · ")
}

/// A flag of an index, as the editor shows it.
struct Flag {
    id: &'static str,
    title: &'static str,
    get: fn(&IndexView) -> bool,
    set: fn(&mut IndexView, bool),
}

const FLAGS: [Flag; 4] = [
    Flag {
        id: "index-primary",
        title: "Primary",
        get: |i| i.primary,
        set: |i, on| i.primary = on,
    },
    Flag {
        id: "index-unique",
        title: "Unique",
        get: |i| i.unique,
        set: |i, on| i.unique = on,
    },
    Flag {
        id: "index-word",
        title: "Word",
        get: |i| i.word,
        set: |i, on| i.word = on,
    },
    Flag {
        id: "index-inactive",
        title: "Inactive",
        get: |i| i.inactive,
        set: |i, on| i.inactive = on,
    },
];

struct PartButton {
    id: &'static str,
    icon: Icon,
    label: &'static str,
    step: Move,
    disabled: bool,
}

/// A step of the editor of the fields of an index.
#[derive(Clone, Copy)]
enum Move {
    Flip,
    Up,
    Down,
    Remove,
}

impl IndexPanel {
    fn list(&self, table: &TableView, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let rows: Vec<_> = table
            .indexes
            .iter()
            .enumerate()
            .map(|(at, index)| self.index_row(at, index, focused, cx))
            .collect();
        div()
            .id("index-list")
            .test_support()
            .key_context(GRID_KEYS)
            .track_focus(&self.focus)
            .role(Role::List)
            .aria_label("Indexes of the table")
            .w(look.grid(64))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(look.c(|p| p.border))
            .p(look.grid(1))
            .on_action(|_: &CellNext, window, cx| window.focus_next(cx))
            .on_action(|_: &CellPrevious, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|this, _: &CellUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &CellDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &CellFirst, _, cx| this.step(-(1 << 20), cx)))
            .on_action(cx.listener(|this, _: &CellLast, _, cx| this.step(1 << 20, cx)))
            .when(table.indexes.is_empty(), |this| {
                this.child(quiet("No indexes yet.", cx))
            })
            .children(rows)
    }

    fn index_row(
        &self,
        at: usize,
        index: &IndexView,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = *Look::global(cx);
        let selected = self.selected.as_deref() == Some(index.name.as_str());
        let name = index.name.clone();
        let fields = index
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        div()
            .id(ElementId::NamedInteger("index".into(), at as u64))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(index.name.clone()))
            .aria_description(SharedString::from(fields.clone()))
            .aria_selected(selected)
            .when(selected, |row| row.aria_active_descendant())
            .w_full()
            .px(look.grid(2))
            .py(look.grid(2))
            .rounded(look.grid(1))
            .cursor_pointer()
            .when(selected, |this| this.bg(look.c(|p| p.selection)))
            .when(selected && focused, |this| {
                this.border_1().border_color(look.c(|p| p.accent))
            })
            .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
            .child(
                div()
                    .flex()
                    .gap(look.grid(2))
                    .items_baseline()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .truncate()
                            .child(SharedString::from(index.name.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(flags(index))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(look.c(|p| p.text_faint))
                    .truncate()
                    .child(SharedString::from(fields)),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(&name, window, cx)))
            .into_any_element()
    }

    fn editor(&self, index: &IndexView, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let count = index.fields.len();
        let checks: Vec<_> = FLAGS
            .iter()
            .map(|flag| {
                let set = flag.set;
                Checkbox::new(flag.id)
                    .label(flag.title)
                    .accessibility_label(flag.title)
                    .checked((flag.get)(index))
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        let on = *on;
                        this.change(cx, move |index| set(index, on));
                    }))
            })
            .collect();
        let parts: Vec<_> = index
            .fields
            .iter()
            .enumerate()
            .map(|(at, part)| self.part(at, count, part, cx))
            .collect();
        div()
            .id("index-editor")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p(look.grid(4))
            .flex()
            .flex_col()
            .gap(look.grid(4))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(SharedString::from(index.name.clone())),
            )
            .child(div().flex().flex_wrap().gap(look.grid(4)).children(checks))
            .child(caption("Fields, in order", cx))
            .child(
                div()
                    .id("index-fields")
                    .test_support()
                    .role(Role::List)
                    .aria_label("Fields of the index")
                    .flex()
                    .flex_col()
                    .rounded(look.grid(2))
                    .border_1()
                    .border_color(look.c(|p| p.border))
                    .children(parts),
            )
            .child(
                div().w(look.grid(64)).child(
                    Select::new(&self.add)
                        .id("index-add-field")
                        .placeholder("Add a field")
                        .accessibility_label("Add a field")
                        .small(),
                ),
            )
            .into_any_element()
    }

    fn part(
        &self,
        at: usize,
        count: usize,
        part: &IndexFieldView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = *Look::global(cx);
        let buttons = self.part_buttons(at, count, part.ascending, cx);
        let direction = if part.ascending {
            "Ascending"
        } else {
            "Descending"
        };
        div()
            .id(ElementId::NamedInteger("index-part".into(), at as u64))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(format!(
                "{} {}",
                part.name,
                direction.to_lowercase()
            )))
            .h(look.grid(9))
            .px(look.grid(2))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .when(at > 0, |this| {
                this.border_t_1().border_color(look.c(|p| p.border))
            })
            .child(
                div()
                    .w(look.grid(5))
                    .text_xs()
                    .text_color(look.c(|p| p.text_faint))
                    .child(SharedString::from((at + 1).to_string())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(SharedString::from(part.name.clone())),
            )
            .children(buttons)
            .into_any_element()
    }

    fn part_buttons(
        &self,
        at: usize,
        count: usize,
        ascending: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (flip, direction) = if ascending {
            (Icons::ArrowUpNarrowWide, "Ascending")
        } else {
            (Icons::ArrowDownWideNarrow, "Descending")
        };
        let specs: [(&'static str, Icon, &'static str, Move, bool); 4] = [
            ("part-direction", flip.into(), direction, Move::Flip, false),
            (
                "part-up",
                Icons::MoveUp.into(),
                "Move up",
                Move::Up,
                at == 0,
            ),
            (
                "part-down",
                Icons::MoveDown.into(),
                "Move down",
                Move::Down,
                at + 1 >= count,
            ),
            (
                "part-remove",
                IconName::Close.into(),
                "Remove field",
                Move::Remove,
                count <= 1,
            ),
        ];
        let mut buttons = Vec::with_capacity(specs.len());
        for (id, icon, label, step, disabled) in specs {
            let button = PartButton {
                id,
                icon,
                label,
                step,
                disabled,
            };
            buttons.push(self.part_button(at, button, cx).into_any_element());
        }
        buttons
    }

    fn part_button(
        &self,
        at: usize,
        button: PartButton,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let step = button.step;
        icon_button(
            ElementId::NamedInteger(button.id.into(), at as u64),
            button.icon,
            button.label,
        )
        .disabled(button.disabled)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.change(cx, |index| match step {
                Move::Flip => index.fields[at].ascending = !index.fields[at].ascending,
                Move::Up => index.fields.swap(at, at - 1),
                Move::Down => index.fields.swap(at, at + 1),
                Move::Remove => {
                    index.fields.remove(at);
                }
            });
        }))
    }
}

impl Render for IndexPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(table) = self.table(cx) else {
            return div().size_full().into_any_element();
        };
        if self.current(cx).is_none() {
            self.selected = table.indexes.first().map(|i| i.name.clone());
        }
        self.sync_choices(window, cx);
        let focused = self.focus.contains_focused(window, cx);
        let current = self.current(cx).map(|(t, at)| t.indexes[at].clone());
        div()
            .id("indexes")
            .test_support()
            .size_full()
            .flex()
            .child(self.list(&table, focused, cx))
            .children(current.map(|index| self.editor(&index, cx)))
            .into_any_element()
    }
}
