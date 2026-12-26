//! Tables and the relations that the app infers, as a diagram to pan, zoom and search.

pub mod export;
mod joins;
pub mod layout;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Entity, FocusHandle, Pixels, Point, Role, SharedString, Subscription,
    Task, Window, div, point, px,
};
use oxabl_schema_api::{Command, Relation, Reply, SchemaSummary, TableView, VersionRef};
use oxabl_schema_engine::RealWorld;

use self::layout::Layout;
use crate::actions::GoSchema;
use crate::session::{Selected, Session};
use crate::theme::Look;
use crate::widgets::{caption, choice, count, icon_button, quiet};

pub const ZOOM_MIN: f32 = 0.05;
pub const ZOOM_MAX: f32 = 2.0;
const ZOOM_STEP: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One table with its parents and children.
    Neighbours,
    All,
}

/// A file that the diagram writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    Svg,
    Dbml,
}

pub struct DiagramScreen {
    session: Entity<Session>,
    mode: Mode,
    center: Option<String>,
    /// The table of the Schema screen that the diagram last saw.
    seen: Option<String>,
    summary: Option<Rc<SchemaSummary>>,
    revision: Option<u64>,
    relations: Option<Arc<Vec<Relation>>>,
    layout: Option<Rc<Layout>>,
    /// Counts the layouts asked for, so that a late one is dropped.
    asked: u64,
    computing: Option<Task<()>>,
    offset: Point<Pixels>,
    zoom: f32,
    /// Whether the next layout should fill the view.
    fit_next: bool,
    drag: Option<Point<Pixels>>,
    dragged: bool,
    /// The line under the pointer, and where the pointer is in the view.
    hovered_edge: Option<usize>,
    pointer: Point<Pixels>,
    /// The focus of each table drawn as an element, by its place in the layout.
    node_focus: RefCell<HashMap<usize, FocusHandle>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    search: Entity<InputState>,
    note: Option<String>,
    saving: bool,
    _subscriptions: Vec<Subscription>,
}

impl DiagramScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a table"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.find(cx);
                }
            }),
            cx.observe(&session, |this, _, cx| this.sync(cx)),
        ];
        let mut screen = DiagramScreen {
            session,
            mode: Mode::Neighbours,
            center: None,
            seen: None,
            summary: None,
            revision: None,
            relations: None,
            layout: None,
            asked: 0,
            computing: None,
            offset: point(px(0.), px(0.)),
            zoom: 1.0,
            fit_next: true,
            drag: None,
            dragged: false,
            hovered_edge: None,
            pointer: point(px(0.), px(0.)),
            node_focus: RefCell::new(HashMap::new()),
            bounds: Rc::new(Cell::new(Bounds::default())),
            search,
            note: None,
            saving: false,
            _subscriptions: subscriptions,
        };
        screen.sync(cx);
        screen
    }

    /// The layout in view, once it is computed.
    #[must_use]
    pub fn layout(&self) -> Option<Rc<Layout>> {
        self.layout.clone()
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let revision = session.project.as_ref().map(|p| p.revision);
        let summary = session.summary.clone();
        let picked = match &session.selected {
            Some(Selected::Table(name)) if self.seen.as_deref() != Some(name.as_str()) => {
                Some(name.clone())
            }
            _ => None,
        };
        if let Some(name) = &picked {
            self.seen = Some(name.clone());
            if self.center.is_none() {
                self.center = Some(name.clone());
            }
        }
        let new_summary = match (&summary, &self.summary) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        self.summary = summary;
        if revision != self.revision {
            self.revision = revision;
            self.read_relations(cx);
        } else if new_summary {
            self.relayout(cx);
        }
        if let Some(name) = picked.filter(|name| self.center.as_ref() != Some(name)) {
            self.show_table(&name, cx);
        }
    }

    fn read_relations(&mut self, cx: &mut Context<Self>) {
        if self.revision.is_none() {
            self.layout = None;
            self.relations = None;
            return;
        }
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            let command = Command::Relations { table: None };
            session.send_cancellable(command, cx, move |_, answer, cx| {
                if let Ok(Reply::Relations(list)) = answer {
                    this.update(cx, |screen, cx| {
                        screen.relations = Some(Arc::new(list));
                        screen.relayout(cx);
                    })
                    .ok();
                }
            });
        });
    }

    fn tables(&self) -> Vec<(String, u32)> {
        self.summary
            .iter()
            .flat_map(|s| s.tables.iter())
            .map(|t| (t.name.clone(), t.field_count))
            .collect()
    }

    /// The table with the most relations: a good first view.
    fn busiest(&self) -> Option<String> {
        let relations = self.relations.as_ref()?;
        let tables = self.tables();
        tables
            .iter()
            .max_by_key(|(name, _)| {
                relations
                    .iter()
                    .filter(|r| {
                        r.parent.eq_ignore_ascii_case(name) || r.child.eq_ignore_ascii_case(name)
                    })
                    .count()
            })
            .map(|(name, _)| name.clone())
    }

    fn relayout(&mut self, cx: &mut Context<Self>) {
        let (Some(_), Some(relations)) = (&self.summary, self.relations.clone()) else {
            return;
        };
        let tables = self.tables();
        if self.mode == Mode::Neighbours {
            let known = self
                .center
                .as_ref()
                .is_some_and(|c| tables.iter().any(|(n, _)| n.eq_ignore_ascii_case(c)));
            if !known {
                self.center = self.busiest();
            }
        }
        let mode = self.mode;
        let center = self.center.clone().unwrap_or_default();
        self.asked += 1;
        let asked = self.asked;
        let work = cx.background_spawn(async move {
            match mode {
                Mode::All => layout::layout(&tables, &relations),
                Mode::Neighbours => layout::neighbours(&tables, &relations, &center),
            }
        });
        self.computing = Some(cx.spawn(async move |this, cx| {
            let done = work.await;
            this.update(cx, |screen, cx| {
                if screen.asked == asked {
                    screen.layout = Some(Rc::new(done));
                    screen.computing = None;
                    screen.hovered_edge = None;
                    screen.node_focus.borrow_mut().clear();
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.fit_next = true;
            self.relayout(cx);
        }
    }

    /// Shows a table, with its neighbours or among all.
    pub fn show_table(&mut self, name: &str, cx: &mut Context<Self>) {
        self.center = Some(name.to_string());
        match self.mode {
            Mode::Neighbours => {
                self.fit_next = true;
                self.relayout(cx);
            }
            Mode::All => {
                if let Some(at) = self.layout.as_ref().and_then(|l| l.find(name)) {
                    self.center_on(at);
                }
                cx.notify();
            }
        }
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().trim().to_lowercase();
        if text.is_empty() {
            return;
        }
        let tables = self.tables();
        let found = tables
            .iter()
            .find(|(n, _)| n.to_lowercase() == text)
            .or_else(|| {
                tables
                    .iter()
                    .find(|(n, _)| n.to_lowercase().starts_with(&text))
            })
            .or_else(|| {
                tables
                    .iter()
                    .find(|(n, _)| n.to_lowercase().contains(&text))
            })
            .map(|(n, _)| n.clone());
        match found {
            Some(name) => {
                self.note = None;
                self.show_table(&name, cx);
            }
            None => {
                self.note = Some("No table has that name.".to_string());
                cx.notify();
            }
        }
    }

    fn open(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragged {
            return;
        }
        let selected = Selected::Table(name.to_string());
        self.center = Some(name.to_string());
        self.session
            .update(cx, |session, cx| session.select(Some(selected), cx));
        window.dispatch_action(Box::new(GoSchema), cx);
    }

    fn view_size(&self) -> (f32, f32) {
        let size = self.bounds.get().size;
        let w = if size.width > px(0.) {
            f32::from(size.width)
        } else {
            800.0
        };
        let h = if size.height > px(0.) {
            f32::from(size.height)
        } else {
            600.0
        };
        (w, h)
    }

    /// Fills the view with the whole layout.
    /// Fills the view with the whole layout, with the chosen table in the middle
    /// when it shows the table with its neighbours.
    pub fn fit(&mut self) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let (w, h) = self.view_size();
        let pad = 40.0;
        let chosen = self.center.as_ref().and_then(|c| layout.find(c));
        let middle = match (self.mode, chosen.and_then(|at| layout.nodes.get(at))) {
            (Mode::Neighbours, Some(node)) => {
                (node.x + layout::NODE_W / 2.0, node.y + layout::NODE_H / 2.0)
            }
            _ => (layout.width / 2.0, layout.height / 2.0),
        };
        let half_w = middle.0.max(layout.width - middle.0).max(1.0);
        let half_h = middle.1.max(layout.height - middle.1).max(1.0);
        let zoom = ((w / 2.0 - pad) / half_w)
            .min((h / 2.0 - pad) / half_h)
            .clamp(ZOOM_MIN, 1.0);
        self.zoom = zoom;
        self.offset = point(px(w / 2.0 - middle.0 * zoom), px(h / 2.0 - middle.1 * zoom));
    }

    fn center_on(&mut self, at: usize) {
        let Some(node) = self.layout.as_ref().and_then(|l| l.nodes.get(at)) else {
            return;
        };
        let (w, h) = self.view_size();
        self.zoom = self.zoom.max(0.6);
        let cx = (node.x + layout::NODE_W / 2.0) * self.zoom;
        let cy = (node.y + layout::NODE_H / 2.0) * self.zoom;
        self.offset = point(px(w / 2.0 - cx), px(h / 2.0 - cy));
    }

    /// Zooms by `factor` and keeps the point `at`, in the view, in place.
    fn zoom_by(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let (w, h) = self.view_size();
        let at = at.unwrap_or(point(px(w / 2.0), px(h / 2.0)));
        let zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let world_x = f32::from(at.x - self.offset.x) / self.zoom;
        let world_y = f32::from(at.y - self.offset.y) / self.zoom;
        self.zoom = zoom;
        self.offset = point(at.x - px(world_x * zoom), at.y - px(world_y * zoom));
        cx.notify();
    }

    /// Writes the diagram or the tables to `path`, off the window's thread.
    pub fn save(&mut self, export: Export, path: PathBuf, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let relations = self.relations.clone().unwrap_or_default();
        let names: Vec<String> = self.tables().into_iter().map(|(n, _)| n).collect();
        let client = self.session.read(cx).client().clone();
        let svg = (export == Export::Svg).then(|| export::svg(&layout));
        self.saving = true;
        self.note = Some("Saving…".to_string());
        let work = cx.background_spawn(async move {
            let text = match svg {
                Some(text) => text,
                None => {
                    let mut tables: Vec<TableView> = Vec::with_capacity(names.len());
                    for name in names.into_iter().take(layout::TABLES_MAX) {
                        let command = Command::Table {
                            version: VersionRef::Draft,
                            name,
                        };
                        match client.call(command) {
                            Ok(Reply::Table(view)) => tables.push(*view),
                            Ok(_) => {}
                            Err(failure) => return Err(failure.message),
                        }
                    }
                    export::dbml(&tables, &relations)
                }
            };
            oxabl_schema_engine::World::write(&RealWorld::new(), &path, text.as_bytes())
                .map(|()| path)
                .map_err(|error| format!("Could not save the file: {error}"))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |screen, cx| {
                screen.saving = false;
                screen.note = Some(match result {
                    Ok(path) => format!("Saved {}.", path.display()),
                    Err(message) => message,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn ask_and_save(&mut self, export: Export, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self
            .session
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| std::path::Path::new(&p.path).parent().map(PathBuf::from))
            .unwrap_or_default();
        let name = match export {
            Export::Svg => "diagram.svg",
            Export::Dbml => "schema.dbml",
        };
        let path = cx.prompt_for_new_path(&directory, Some(name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            this.update(cx, |screen, cx| screen.save(export, path, cx))
                .ok();
        })
        .detach();
    }

    fn mode_button(&self, mode: Mode, cx: &mut Context<Self>) -> Button {
        let (id, label) = match mode {
            Mode::Neighbours => ("diagram-neighbours", "Neighbours"),
            Mode::All => ("diagram-all", "All tables"),
        };
        choice(id, label, self.mode == mode)
            .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
    }

    fn note_line(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let note = self.note.clone()?;
        Some(
            caption(note.clone(), cx)
                .id("diagram-note")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(note)),
        )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let neighbours = self.mode_button(Mode::Neighbours, cx);
        let all = self.mode_button(Mode::All, cx);
        div()
            .flex_none()
            .p(look.grid(2))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(1))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                div()
                    .id("diagram-mode")
                    .test_support()
                    .role(Role::Group)
                    .aria_label("Show")
                    .flex()
                    .child(neighbours)
                    .child(all),
            )
            .child(
                div().w(look.grid(56)).child(
                    Input::new(&self.search)
                        .id("diagram-find")
                        .aria_label("Find a table")
                        .small()
                        .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                icon_button("diagram-zoom-out", IconName::Minus, "Zoom out").on_click(
                    cx.listener(|this, _, _, cx| this.zoom_by(1.0 / ZOOM_STEP, None, cx)),
                ),
            )
            .child(
                icon_button("diagram-zoom-in", IconName::Plus, "Zoom in")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, None, cx))),
            )
            .child(
                icon_button("diagram-fit", IconName::Maximize, "Fit to the view").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.fit();
                        cx.notify();
                    }),
                ),
            )
            .child(div().flex_1())
            .children(self.note_line(cx))
            .child(
                Button::new("diagram-svg")
                    .small()
                    .ghost()
                    .label("Save SVG")
                    .accessibility_label("Save the diagram as SVG")
                    .on_click(cx.listener(|this, _, w, cx| this.ask_and_save(Export::Svg, w, cx))),
            )
            .child(
                Button::new("diagram-dbml")
                    .small()
                    .ghost()
                    .label("Save DBML")
                    .accessibility_label("Save the tables as DBML")
                    .on_click(cx.listener(|this, _, w, cx| this.ask_and_save(Export::Dbml, w, cx))),
            )
    }
}

impl Render for DiagramScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let measured = self.bounds.get().size.width > px(0.);
        if self.fit_next && measured && self.layout.is_some() {
            self.fit_next = false;
            self.fit();
        }
        let root = div()
            .id("diagram")
            .test_support()
            .role(Role::Main)
            .aria_label("Diagram")
            .size_full()
            .flex()
            .flex_col()
            .bg(look.c(|p| p.background));
        if self.session.read(cx).project.is_none() {
            return root.child(quiet("Open a project to see its diagram.", cx));
        }
        let toolbar = self.toolbar(cx);
        let body = match &self.layout {
            None => quiet("Laying out the tables…", cx).into_any_element(),
            Some(layout) if layout.nodes.is_empty() => {
                quiet("No tables yet.", cx).into_any_element()
            }
            Some(_) => self.canvas(window, cx).into_any_element(),
        };
        let status = self.status_line(cx);
        root.child(toolbar)
            .child(div().flex_1().min_h_0().child(body))
            .child(status)
    }
}

impl DiagramScreen {
    fn status_line(&self, cx: &App) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let text = match (&self.layout, self.mode) {
            (Some(layout), Mode::Neighbours) => format!(
                "{} with {} related tables. Click a table to open it.",
                self.center.clone().unwrap_or_default(),
                layout.nodes.len().saturating_sub(1)
            ),
            (Some(layout), Mode::All) => format!(
                "{} tables, {} relations. Drag to pan, Ctrl and the wheel to zoom.",
                count(layout.nodes.len() as u64),
                count(layout.edges.len() as u64)
            ),
            (None, _) => String::new(),
        };
        div()
            .id("diagram-status")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .flex_none()
            .h(look.grid(8))
            .px(look.grid(3))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(look.c(|p| p.border))
            .child(caption(text, cx))
    }
}
