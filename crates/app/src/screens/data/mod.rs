//! The rows of the connected database: a table at a time, or a search over many.

mod filter;
mod grid;
mod hits;
mod pages;
mod saved;
mod search;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Disableable as _, IconName, IndexPath, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, Role, SharedString, Subscription,
    UniformListScrollHandle, Window, div,
};
use oxabl_schema_api::{
    Command, ConnectionState, PageDirection, Reply, RowFilter, SchemaSummary, TableView, VersionRef,
};
use oxabl_schema_link::Cancel;

use self::pages::Pages;
use self::search::Search;
use crate::actions::OpenConnect;
use crate::session::{Session, failure_parts};
use crate::theme::Look;
use crate::widgets::{after_lost, caption, quiet};

type Choices = Entity<SelectState<Vec<SharedString>>>;

/// The label of the choice that orders rows by the primary index.
const PRIMARY: &str = "Primary index";

pub struct DataScreen {
    session: Entity<Session>,
    tables: Choices,
    table_names: Vec<SharedString>,
    summary: Option<Rc<SchemaSummary>>,
    order: Choices,
    order_names: Vec<SharedString>,
    /// Whether `order` needs `order_names` again.
    order_dirty: bool,
    table: Option<String>,
    view: Option<Rc<TableView>>,
    index: Option<String>,
    hidden: Vec<String>,
    columns_open: bool,
    pages: Pages,
    loading: Option<(PageDirection, Cancel)>,
    /// Counts the queries, so that a late page of an earlier one is dropped.
    query: u64,
    error: Option<String>,
    elapsed_ms: u64,
    /// The column to put the cursor on once the next page is there.
    want_column: Option<String>,
    /// Whether `tables` needs to show `table` again.
    table_dirty: bool,
    row: usize,
    column: usize,
    show_row: bool,
    top: Rc<Cell<usize>>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    search: Search,
    search_input: Entity<InputState>,
    hits_focus: FocusHandle,
    hits_scroll: UniformListScrollHandle,
    /// The conditions as the person edits them, and those the rows hold to.
    conditions: Vec<filter::Condition>,
    applied: Vec<RowFilter>,
    filter_open: bool,
    /// The saved filters of the table, and the one that the conditions came from.
    saved: Choices,
    saved_name: Option<String>,
    /// Whether `saved` needs the names again.
    saved_dirty: bool,
    /// Whether no index answered the filters of the last page.
    scan: bool,
    /// Whether a limit of a scan ended the last page before it was full.
    partial: bool,
    /// Whether the person stopped the page that was being read.
    stopped: bool,
    /// The index that the database read the last page by.
    read_by: Option<String>,
    /// The project and database that the rows come from.
    source: Option<(String, String, String)>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for DataScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DataScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tables = cx.new(|cx| {
            SelectState::new(Vec::<SharedString>::new(), None, window, cx).searchable(true)
        });
        let order = cx.new(|cx| {
            SelectState::new(
                vec![SharedString::from(PRIMARY)],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let saved = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search the data"));
        let subscriptions = subscribe(
            &session,
            (&tables, &order, &saved),
            &search_input,
            window,
            cx,
        );
        let mut screen = DataScreen {
            session,
            tables,
            table_names: Vec::new(),
            summary: None,
            order,
            order_names: vec![SharedString::from(PRIMARY)],
            order_dirty: false,
            table: None,
            view: None,
            index: None,
            hidden: Vec::new(),
            columns_open: false,
            pages: Pages::default(),
            loading: None,
            query: 0,
            error: None,
            elapsed_ms: 0,
            want_column: None,
            table_dirty: false,
            row: 0,
            column: 0,
            show_row: false,
            top: Rc::new(Cell::new(0)),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            search: Search::default(),
            search_input,
            hits_focus: cx.focus_handle(),
            hits_scroll: UniformListScrollHandle::new(),
            conditions: Vec::new(),
            applied: Vec::new(),
            filter_open: false,
            saved,
            saved_name: None,
            saved_dirty: false,
            scan: false,
            partial: false,
            stopped: false,
            read_by: None,
            source: None,
            _subscriptions: subscriptions,
        };
        screen.sync(window, cx);
        screen
    }

    fn connected(&self, cx: &App) -> bool {
        matches!(
            self.session.read(cx).connection,
            ConnectionState::Connected { .. }
        )
    }

    /// The project and database that the session holds now, when it holds both.
    fn source_now(&self, cx: &App) -> Option<(String, String, String)> {
        let session = self.session.read(cx);
        let project = session.project.as_ref()?;
        let ConnectionState::Connected { name, facts, .. } = &session.connection else {
            return None;
        };
        Some((
            project.path.clone(),
            name.clone(),
            facts.logical_name.clone(),
        ))
    }

    /// Drops the rows, filters and hits that another project or database left.
    fn forget(&mut self, cx: &mut Context<Self>) {
        self.stop_search(cx);
        self.search = Search::default();
        if let Some((_, cancel)) = self.loading.take() {
            cancel.cancel();
        }
        self.query += 1;
        self.table = None;
        self.table_dirty = true;
        self.view = None;
        self.index = None;
        self.hidden.clear();
        self.columns_open = false;
        self.pages.clear();
        self.error = None;
        self.want_column = None;
        self.scan = false;
        self.partial = false;
        self.stopped = false;
        self.read_by = None;
        self.row = 0;
        self.column = 0;
        self.show_row = false;
        self.conditions.clear();
        self.applied.clear();
        self.filter_open = false;
        self.saved_name = None;
        self.saved_dirty = true;
        self.order_names = vec![SharedString::from(PRIMARY)];
        self.order_dirty = true;
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(now) = self.source_now(cx) {
            if self.source.as_ref() != Some(&now) {
                if self.source.is_some() {
                    self.forget(cx);
                }
                self.source = Some(now);
            }
        }
        let summary = self.session.read(cx).summary.clone();
        let same = match (&summary, &self.summary) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.summary = summary;
        let names: Vec<SharedString> = self
            .summary
            .iter()
            .flat_map(|s| s.tables.iter())
            .map(|t| SharedString::from(t.name.clone()))
            .collect();
        if names != self.table_names {
            self.table_names = names.clone();
            let at = self
                .table
                .as_ref()
                .and_then(|t| names.iter().position(|n| n.as_ref() == t.as_str()));
            self.tables.update(cx, |state, cx| {
                state.set_items(names, window, cx);
                state.set_selected_index(at.map(IndexPath::new), window, cx);
            });
        }
        cx.notify();
    }

    /// Shows the rows of a table, in the order of its primary index.
    pub fn choose_table(&mut self, name: String, cx: &mut Context<Self>) {
        if self.table.as_deref() == Some(name.as_str()) && self.pages.loaded() {
            return;
        }
        self.table = Some(name.clone());
        self.table_dirty = true;
        self.view = None;
        self.index = None;
        self.hidden.clear();
        self.columns_open = false;
        self.conditions.clear();
        self.applied.clear();
        self.filter_open = false;
        self.saved_name = None;
        self.saved_dirty = true;
        let this = cx.entity().downgrade();
        let command = Command::Table {
            version: VersionRef::Draft,
            name: name.clone(),
        };
        self.session.update(cx, |session, cx| {
            session.send_cancellable(command, cx, move |_, answer, cx| {
                this.update(cx, |screen, cx| screen.table_read(&name, answer, cx))
                    .ok();
            });
        });
        self.reload(cx);
    }

    fn table_read(
        &mut self,
        name: &str,
        answer: Result<Reply, oxabl_schema_api::Failure>,
        cx: &mut Context<Self>,
    ) {
        if self.table.as_deref() != Some(name) {
            return;
        }
        if let Ok(Reply::Table(view)) = answer {
            self.view = Some(Rc::from(view));
            self.order_names = std::iter::once(SharedString::from(PRIMARY))
                .chain(
                    self.view
                        .iter()
                        .flat_map(|v| v.indexes.iter())
                        .filter(|i| !i.word)
                        .map(|i| SharedString::from(i.name.clone())),
                )
                .collect();
            self.order_dirty = true;
        }
        cx.notify();
    }

    /// The first choice of the order: the primary index, or the index that a
    /// filter made the database read by.
    fn primary_label(&self) -> SharedString {
        let primary = self
            .view
            .iter()
            .flat_map(|view| view.indexes.iter())
            .find(|index| index.primary)
            .map(|index| index.name.as_str());
        match &self.read_by {
            Some(read) if self.index.is_none() && !self.applied.is_empty() => {
                if Some(read.as_str()) == primary {
                    SharedString::from(PRIMARY)
                } else {
                    SharedString::from(format!("Read by {read}"))
                }
            }
            _ => SharedString::from(PRIMARY),
        }
    }

    fn refresh_primary_label(&mut self) {
        let label = self.primary_label();
        if let Some(first) = self.order_names.first_mut() {
            if *first != label {
                *first = label;
                self.order_dirty = true;
            }
        }
    }

    fn sync_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.table_dirty) {
            let at = self.table.as_ref().and_then(|t| {
                self.table_names
                    .iter()
                    .position(|n| n.as_ref() == t.as_str())
            });
            self.tables.update(cx, |state, cx| {
                state.set_selected_index(at.map(IndexPath::new), window, cx);
            });
        }
        if !std::mem::take(&mut self.order_dirty) {
            return;
        }
        let names = self.order_names.clone();
        let at = self
            .index
            .as_ref()
            .and_then(|index| names.iter().position(|n| n.as_ref() == index.as_str()))
            .unwrap_or(0);
        self.order.update(cx, |state, cx| {
            state.set_items(names, window, cx);
            state.set_selected_index(Some(IndexPath::new(at)), window, cx);
        });
    }

    fn choose_index(&mut self, index: Option<String>, cx: &mut Context<Self>) {
        if self.index != index {
            self.index = index;
            self.reload(cx);
        }
    }

    fn toggle_column(&mut self, field: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.hidden.iter().position(|h| h == field) {
            self.hidden.remove(at);
        } else {
            let shown = self.view.as_ref().map_or(0, |v| v.fields.len()) - self.hidden.len();
            if shown <= 1 {
                return;
            }
            self.hidden.push(field.to_string());
        }
        self.reload(cx);
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let has_table = self.view.is_some();
        div()
            .flex_none()
            .p(look.grid(2))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(2))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                div().w(look.grid(56)).child(
                    Select::new(&self.tables)
                        .id("data-table")
                        .placeholder("Pick a table")
                        .accessibility_label("Table")
                        .small(),
                ),
            )
            .child(
                div().w(look.grid(44)).child(
                    Select::new(&self.order)
                        .id("data-order")
                        .accessibility_label("Order by")
                        .disabled(!has_table)
                        .small(),
                ),
            )
            .child(
                Button::new("data-columns")
                    .small()
                    .outline()
                    .label("Columns")
                    .icon(IconName::ChevronDown)
                    .accessibility_label("Columns")
                    .aria_expanded(self.columns_open)
                    .disabled(!has_table)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.columns_open = !this.columns_open;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("data-filter-toggle")
                    .small()
                    .outline()
                    .icon(IconName::Search)
                    .label(SharedString::from(if self.applied.is_empty() {
                        "Filter".to_string()
                    } else {
                        format!("Filter ({})", self.applied.len())
                    }))
                    .accessibility_label("Filter the rows")
                    .aria_expanded(self.filter_open)
                    .disabled(!has_table)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.filter_open {
                            this.filter_open = false;
                        } else if this.conditions.is_empty() {
                            this.add_condition(window, cx);
                        } else {
                            this.filter_open = true;
                        }
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(self.search_bar(cx))
    }

    fn columns_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = *Look::global(cx);
        let view = self.view.clone()?;
        if !self.columns_open {
            return None;
        }
        let items = view.fields.iter().enumerate().map(|(at, field)| {
            let name = field.name.clone();
            let shown = !self.hidden.contains(&name);
            Checkbox::new(("data-column", at as u64))
                .label(SharedString::from(name.clone()))
                .checked(shown)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_column(&name, cx)))
        });
        Some(
            div()
                .id("data-columns-menu")
                .test_support()
                .role(Role::Group)
                .aria_label("Columns")
                .absolute()
                .top(look.grid(12))
                .left(look.grid(104))
                .w(look.grid(64))
                .max_h(look.grid(100))
                .overflow_y_scroll()
                .p(look.grid(2))
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .rounded(look.grid(2))
                .border_1()
                .border_color(look.c(|p| p.border_strong))
                .bg(look.c(|p| p.raised))
                .shadow_lg()
                .child(caption("Show these columns", cx))
                .children(items),
        )
    }

    fn body(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if self.search.is_open() {
            return self.results(cx).into_any_element();
        }
        if self.table.is_none() {
            return quiet("Pick a table to see its rows, or search the data.", cx)
                .into_any_element();
        }
        self.rows_view(window, cx).into_any_element()
    }
}

fn subscribe(
    session: &Entity<Session>,
    (tables, order, saved): (&Choices, &Choices, &Choices),
    search_input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<DataScreen>,
) -> Vec<Subscription> {
    vec![
        cx.subscribe_in(
            tables,
            window,
            |this, _, event: &SelectEvent<Vec<SharedString>>, _, cx| {
                if let SelectEvent::Confirm(Some(name)) = event {
                    this.choose_table(name.to_string(), cx);
                }
            },
        ),
        cx.subscribe_in(
            order,
            window,
            |this, _, event: &SelectEvent<Vec<SharedString>>, _, cx| {
                if let SelectEvent::Confirm(Some(name)) = event {
                    let first = this.order_names.first();
                    let index = (first != Some(name)).then(|| name.to_string());
                    this.choose_index(index, cx);
                }
            },
        ),
        cx.subscribe_in(
            saved,
            window,
            |this, _, event: &SelectEvent<Vec<SharedString>>, window, cx| {
                if let SelectEvent::Confirm(Some(name)) = event {
                    this.use_saved(name, window, cx);
                }
            },
        ),
        cx.subscribe_in(
            search_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.start_search(cx);
                    window.focus(&this.hits_focus, cx);
                }
            },
        ),
        cx.observe_in(session, window, |this, _, window, cx| {
            this.sync(window, cx);
            cx.notify();
        }),
    ]
}

impl DataScreen {
    /// Why there are no rows, and the one button that brings them.
    fn not_connected(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let (title, text, button) = match &session.connection {
            ConnectionState::Failed { message, .. } => {
                let why = failure_parts(message).0;
                if session.is_lost() {
                    (
                        "Lost the connection",
                        after_lost(why).to_string(),
                        ("Reconnect", true),
                    )
                } else {
                    ("Could not connect", why.to_string(), ("Retry", true))
                }
            }
            _ => (
                "Not connected",
                "Connect to a database to see its rows and search them.".to_string(),
                ("Connect…", false),
            ),
        };
        let (label, again) = button;
        div()
            .id("data-not-connected")
            .test_support()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(look.grid(2))
            .px(look.grid(6))
            .child(
                div()
                    .id("data-why")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title)
                    .text_lg()
                    .child(title),
            )
            .child(
                div()
                    .max_w(look.grid(140))
                    .text_center()
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(text)),
            )
            .child(
                Button::new("data-connect")
                    .small()
                    .outline()
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if again {
                            this.session.update(cx, |s, cx| s.reconnect(cx));
                        } else {
                            window.dispatch_action(Box::new(OpenConnect), cx);
                        }
                    })),
            )
    }
}

impl Render for DataScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        self.sync_order(window, cx);
        self.sync_saved(window, cx);
        let root = div()
            .id("data")
            .test_support()
            .role(Role::Main)
            .aria_label("Data")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .bg(look.c(|p| p.background));
        if self.session.read(cx).project.is_none() {
            return root.child(quiet("Open a project to see its data.", cx));
        }
        if !self.connected(cx) {
            return root.child(self.not_connected(cx));
        }
        let menu = self.columns_menu(cx);
        let toolbar = self.toolbar(cx);
        let filters = self.filter_bar(cx);
        let body = self.body(window, cx);
        root.child(toolbar)
            .children(filters)
            .child(div().flex_1().min_h(look.grid(60)).child(body))
            .children(menu)
    }
}
