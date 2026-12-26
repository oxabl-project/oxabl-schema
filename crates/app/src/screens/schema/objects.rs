//! The list of tables and sequences, with a filter.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Role, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, uniform_list,
};
use oxabl_schema_api::{ChangeKind, SchemaSummary};

use crate::actions::{
    AddSequence, AddTable, CellDown, CellEdit, CellFirst, CellLast, CellNext, CellPrevious, CellUp,
    GRID_KEYS, GoOverview,
};
use crate::session::{Selected, Session};
use crate::settings::Prefs;
use crate::theme::Look;
use crate::widgets::{change_mark, change_word, finding_dot, icon_button, quiet};

#[derive(Debug, Clone)]
struct Item {
    selected: Selected,
    name: SharedString,
    changed: Option<ChangeKind>,
    findings: u32,
    pinned: bool,
    /// Whether the last pinned table is this one, and others follow.
    rule_below: bool,
}

pub enum ObjectsEvent {
    /// The person pressed Enter on an object.
    Open,
}

pub struct ObjectList {
    session: Entity<Session>,
    filter: Entity<InputState>,
    filter_text: String,
    source: Option<Rc<SchemaSummary>>,
    items: Rc<Vec<Item>>,
    /// The pinned tables of the project, in lower case.
    pins: Vec<String>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ObjectsEvent> for ObjectList {}

impl Focusable for ObjectList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ObjectList {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let subscriptions = vec![
            cx.subscribe_in(
                &filter,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.refilter(cx),
                    InputEvent::PressEnter { .. } => {
                        this.select_at(0, cx);
                        window.focus(&this.focus, cx);
                    }
                    _ => {}
                },
            ),
            cx.observe(&session, |this, _, cx| this.sync(cx)),
        ];
        ObjectList {
            session,
            filter,
            filter_text: String::new(),
            source: None,
            items: Rc::new(Vec::new()),
            pins: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    #[must_use]
    pub fn filter_focus(&self, cx: &App) -> FocusHandle {
        self.filter.read(cx).focus_handle(cx)
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let summary = self.session.read(cx).summary.clone();
        let same = match (&summary, &self.source) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.source = summary;
            self.pins = self.pins_now(cx);
            self.rebuild();
            cx.notify();
        } else {
            self.refresh_pins(cx);
        }
    }

    fn pins_now(&self, cx: &App) -> Vec<String> {
        let session = self.session.read(cx);
        let Some(project) = &session.project else {
            return Vec::new();
        };
        Prefs::get(cx)
            .project(&project.path)
            .map(|prefs| {
                prefs
                    .pinned
                    .iter()
                    .map(|n| n.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Lists the tables again when the pins changed.
    pub fn refresh_pins(&mut self, cx: &mut Context<Self>) {
        let pins = self.pins_now(cx);
        if pins != self.pins {
            self.pins = pins;
            self.rebuild();
            cx.notify();
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter_text = self.filter.read(cx).value().trim().to_lowercase();
        self.rebuild();
        cx.notify();
    }

    fn rebuild(&mut self) {
        let Some(summary) = &self.source else {
            self.items = Rc::new(Vec::new());
            return;
        };
        let needle = self.filter_text.as_str();
        let keep = |name: &str, label: Option<&str>| {
            needle.is_empty()
                || name.to_lowercase().contains(needle)
                || label.is_some_and(|l| l.to_lowercase().contains(needle))
        };
        let pins = &self.pins;
        let (mut pinned, tables): (Vec<Item>, Vec<Item>) = summary
            .tables
            .iter()
            .filter(|t| keep(&t.name, t.label.as_deref()))
            .map(|t| Item {
                selected: Selected::Table(t.name.clone()),
                name: t.name.clone().into(),
                changed: t.changed,
                findings: t.finding_count,
                pinned: pins.contains(&t.name.to_ascii_lowercase()),
                rule_below: false,
            })
            .partition(|item| item.pinned);
        let sequences = summary
            .sequences
            .iter()
            .filter(|s| keep(&s.name, None))
            .map(|s| Item {
                selected: Selected::Sequence(s.name.clone()),
                name: s.name.clone().into(),
                changed: s.changed,
                findings: 0,
                pinned: false,
                rule_below: false,
            })
            .collect::<Vec<_>>();
        if let Some(last) = pinned.last_mut() {
            last.rule_below = !tables.is_empty() || !sequences.is_empty();
        }
        self.items = Rc::new(pinned.into_iter().chain(tables).chain(sequences).collect());
    }

    fn cursor(&self, cx: &App) -> Option<usize> {
        let selected = self.session.read(cx).selected.as_ref()?;
        self.items
            .iter()
            .position(|item| &item.selected == selected)
    }

    fn select_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        let selected = item.selected.clone();
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        self.session
            .update(cx, |session, cx| session.select(Some(selected), cx));
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        let next = match self.cursor(cx) {
            None => 0,
            Some(at) => at.saturating_add_signed(delta).min(last),
        };
        self.select_at(next, cx);
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        div()
            .flex_none()
            .p(look.grid(2))
            .flex()
            .items_center()
            .gap(look.grid(1))
            .child(
                icon_button("go-overview", IconName::LayoutDashboard, "Overview")
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(GoOverview), cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .capture_key_down(cx.listener(
                        |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                            let keys = &event.keystroke;
                            if keys.key == "down" && !keys.modifiers.modified() {
                                this.select_at(0, cx);
                                window.focus(&this.focus, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .child(
                        Input::new(&self.filter)
                            .id("object-filter")
                            .aria_label("Filter tables")
                            .small()
                            .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                    ),
            )
            .child(
                icon_button("add-table", IconName::Plus, "Add table")
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(AddTable), cx)),
            )
            .child(
                icon_button("add-sequence", Icons::Hash, "Add sequence")
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(AddSequence), cx)),
            )
    }
}

fn row(
    item: &Item,
    (index, count): (usize, usize),
    selected: bool,
    focused: bool,
    cx: &App,
) -> impl IntoElement + StatefulInteractiveElement + use<> {
    let look = *Look::global(cx);
    let mut label = item.name.to_string();
    if let Some(kind) = item.changed {
        label = format!("{label}, {}", change_word(kind));
    }
    if matches!(item.selected, Selected::Sequence(_)) {
        label = format!("{label}, sequence");
    }
    if item.pinned {
        label = format!("{label}, pinned");
    }
    let is_sequence = matches!(item.selected, Selected::Sequence(_));
    div()
        .id(ElementId::NamedInteger("object".into(), index as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(label))
        .aria_selected(selected)
        .when(selected, |row| row.aria_active_descendant())
        .aria_position_in_set(index + 1)
        .aria_size_of_set(count)
        .when(item.findings > 0, |this| {
            this.aria_description(SharedString::from(match item.findings {
                1 => "1 finding".to_string(),
                n => format!("{n} findings"),
            }))
        })
        .w_full()
        .h(look.grid(7))
        .min_w_0()
        .overflow_hidden()
        .px(look.grid(2))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .rounded(look.grid(1))
        .text_sm()
        .cursor_pointer()
        .when(item.rule_below, |this| {
            this.border_b_1().border_color(look.c(|p| p.border))
        })
        .when(selected, |this| this.bg(look.c(|p| p.selection)))
        .when(selected && focused, |this| {
            this.border_1().border_color(look.c(|p| p.accent))
        })
        .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
        .child(
            gpui_kit::component::Icon::new(if is_sequence {
                Icons::Hash
            } else {
                Icons::Table
            })
            .size(look.grid(3))
            .text_color(look.c(|p| p.text_faint)),
        )
        .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
        .when(item.pinned, |this| {
            this.child(
                gpui_kit::component::Icon::new(Icons::Pin)
                    .size(look.grid(3))
                    .text_color(look.c(|p| p.text_faint)),
            )
        })
        .when(item.findings > 0, |this| {
            this.child(finding_dot(item.findings, cx))
        })
        .children(item.changed.map(|kind| change_mark(kind, cx)))
}

impl Render for ObjectList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let items = self.items.clone();
        let cursor = self.cursor(cx);
        let focused = self.focus.contains_focused(window, cx);
        let this = cx.entity().downgrade();
        let count = items.len();
        let list = uniform_list("objects-list", items.len(), move |range, _, cx| {
            range
                .map(|index| {
                    let item = &items[index];
                    let this = this.clone();
                    row(item, (index, count), cursor == Some(index), focused, cx).on_click(
                        move |_, window, cx| {
                            this.update(cx, |list, cx| {
                                list.select_at(index, cx);
                                window.focus(&list.focus, cx);
                            })
                            .ok();
                        },
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .px(look.grid(1))
        .py(look.grid(1));
        div()
            .id("objects")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(
                div()
                    .id("object-list")
                    .test_support()
                    .key_context(GRID_KEYS)
                    .track_focus(&self.focus)
                    .role(Role::List)
                    .aria_label("Tables and sequences")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_action(|_: &CellNext, window, cx| window.focus_next(cx))
                    .on_action(|_: &CellPrevious, window, cx| window.focus_prev(cx))
                    .on_action(cx.listener(|this, _: &CellUp, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &CellDown, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &CellFirst, _, cx| this.select_at(0, cx)))
                    .on_action(cx.listener(|this, _: &CellLast, _, cx| {
                        let last = this.items.len().saturating_sub(1);
                        this.select_at(last, cx);
                    }))
                    .on_action(cx.listener(|_, _: &CellEdit, _, cx| cx.emit(ObjectsEvent::Open)))
                    .when(self.items.is_empty(), |this| {
                        let text = if self.source.is_none() {
                            "Loading…"
                        } else {
                            "Nothing matches."
                        };
                        this.child(quiet(text, cx))
                    })
                    .child(list),
            )
    }
}
