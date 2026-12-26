//! The schema: the list of objects, the table with its tabs, and the inspector.

mod df;
pub mod draft;
pub mod grid;
pub mod indexes;
pub mod inspector;
pub mod objects;
pub mod overview;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable as _, Role, SharedString, Subscription, Window,
    div, px,
};
use oxabl_schema_api::{
    ChangeKind, Command, Edit, IndexFieldView, IndexView, ObjectKind, ObjectName, Relation, Reply,
    TableView,
};

use self::grid::{FieldGrid, GridEvent};
use self::indexes::{IndexEvent, IndexPanel};
use self::inspector::{Inspector, Target};
use self::objects::{ObjectList, ObjectsEvent};
use self::overview::{Overview, OverviewEvent};
use crate::actions::{
    AddField, AddIndex, CopyFields, CopyFind, CopyForEach, CopyTableDf, CopyTableJson,
    CopyTempTable, DuplicateTable, GoBack, GoForward, GoOverview, MoveDown, MoveUp, PasteFields,
    RemoveTable, RenameTable, ToggleInspector, TogglePin,
};
use crate::session::{Selected, Session};
use crate::settings::{PINS_MAX, Prefs};
use crate::theme::Look;
use crate::widgets::history::HistoryPanel;
use crate::widgets::{df_highlight, icon_button, quiet};

/// Below this width the list of objects floats over the table.
const NARROW_OBJECTS_PX: f32 = 900.0;
/// Below this width the inspector floats over the table.
const NARROW_INSPECTOR_PX: f32 = 1200.0;
/// The places that back and forward each remember.
const HISTORY_MAX: usize = 64;
/// The joined tables shown above the tabs of a table.
const JOINS_SHOWN: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableTab {
    Fields,
    Indexes,
    Triggers,
    Text,
    History,
}

const TABS: [TableTab; 5] = [
    TableTab::Fields,
    TableTab::Indexes,
    TableTab::Triggers,
    TableTab::Text,
    TableTab::History,
];

impl TableTab {
    fn title(self) -> &'static str {
        match self {
            TableTab::Fields => "Fields",
            TableTab::Indexes => "Indexes",
            TableTab::Triggers => "Triggers",
            TableTab::Text => "Text",
            TableTab::History => "History",
        }
    }
}

/// Where to go once the table in view holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    Field { name: String, edit: bool },
    Index(String),
}

pub struct SchemaScreen {
    session: Entity<Session>,
    objects: Entity<ObjectList>,
    grid: Entity<FieldGrid>,
    indexes: Entity<IndexPanel>,
    inspector: Entity<Inspector>,
    text: Entity<EditorState>,
    history: Entity<HistoryPanel>,
    overview: Entity<Overview>,
    text_source: Option<Rc<TableView>>,
    back: Vec<Selected>,
    forward: Vec<Selected>,
    /// The selection that back and forward last saw.
    seen: Option<Selected>,
    /// Whether the next change of selection comes from back or forward.
    walking: bool,
    /// The tables that likely join the table in view, best first.
    joins: Rc<Vec<Join>>,
    tab: TableTab,
    show_objects: bool,
    show_inspector: bool,
    float_objects: bool,
    float_inspector: bool,
    pending: Option<Pending>,
    crowded: bool,
    /// Whether the editor of the Text tab still shows an older table.
    text_stale: bool,
    /// What was typed in the editor, and for other tables.
    typed: draft::Typed,
    /// Whether the table takes the focus when it arrives.
    focus_on_load: bool,
    _subscriptions: Vec<Subscription>,
}

impl SchemaScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let objects = cx.new(|cx| ObjectList::new(session.clone(), window, cx));
        let grid = cx.new(|cx| FieldGrid::new(session.clone(), window, cx));
        let indexes = cx.new(|cx| IndexPanel::new(session.clone(), window, cx));
        let inspector = cx.new(|cx| Inspector::new(session.clone(), window, cx));
        let text = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(df_highlight::LANGUAGE)
                .line_number(true);
            state.set_highlighter_factory(df_highlight::factory(), cx);
            state
        });
        let history = cx.new(|cx| HistoryPanel::new(session.clone(), window, cx));
        let overview = cx.new(|cx| Overview::new(session.clone(), cx));
        let subscriptions = vec![
            cx.subscribe_in(
                &overview,
                window,
                |this, _, event: &OverviewEvent, window, cx| match event {
                    OverviewEvent::Open(object) => this.go_to(object, window, cx),
                },
            ),
            cx.subscribe_in(
                &objects,
                window,
                |this, _, event: &ObjectsEvent, window, cx| match event {
                    ObjectsEvent::Open => this.focus_table(window, cx),
                },
            ),
            cx.subscribe(&grid, |this, _, event: &GridEvent, cx| match event {
                GridEvent::Cursor(field) => {
                    this.set_target(field.clone().map_or(Target::Table, Target::Field), cx)
                }
                GridEvent::Chosen => cx.notify(),
            }),
            cx.subscribe(&indexes, |this, _, event: &IndexEvent, cx| match event {
                IndexEvent::Cursor(index) => {
                    this.set_target(index.clone().map_or(Target::Table, Target::Index), cx)
                }
            }),
            cx.observe_in(&session, window, |this, _, window, cx| {
                this.session_changed(window, cx)
            }),
        ];
        SchemaScreen {
            session,
            objects,
            grid,
            indexes,
            inspector,
            text,
            history,
            overview,
            text_source: None,
            back: Vec::new(),
            forward: Vec::new(),
            seen: None,
            walking: false,
            joins: Rc::new(Vec::new()),
            tab: TableTab::Fields,
            show_objects: true,
            show_inspector: true,
            float_objects: false,
            float_inspector: false,
            pending: None,
            crowded: false,
            text_stale: false,
            typed: draft::Typed::default(),
            focus_on_load: false,
            _subscriptions: subscriptions,
        }
    }

    fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        self.inspector
            .update(cx, |inspector, cx| inspector.set_target(target, cx));
    }

    /// Shows the history of the table in view when its tab is open.
    fn sync_history(&mut self, cx: &mut Context<Self>) {
        if self.tab != TableTab::History {
            return;
        }
        let object = match self.session.read(cx).selected.clone() {
            Some(selected @ Selected::Table(_)) => Some(selected.object()),
            _ => None,
        };
        self.history
            .update(cx, |history, cx| history.show(object, cx));
    }

    fn set_tab(&mut self, tab: TableTab, cx: &mut Context<Self>) {
        self.tab = tab;
        let target = match tab {
            TableTab::Fields => self.grid.read(cx).cursor_field(cx).map(Target::Field),
            TableTab::Indexes => self.indexes.read(cx).cursor_index(cx).map(Target::Index),
            TableTab::Triggers | TableTab::Text | TableTab::History => None,
        };
        self.set_target(target.unwrap_or(Target::Table), cx);
        self.sync_history(cx);
        cx.notify();
    }

    fn session_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self
            .session
            .read(cx)
            .project
            .as_ref()
            .map(|p| p.path.clone());
        if project != self.typed.project {
            let lost = self.typed.project.is_some() && self.text_unsaved(cx);
            self.typed.project = project;
            self.typed.drafts.clear();
            self.typed.of = None;
            if lost {
                self.session.update(cx, |s, cx| {
                    s.announce(
                        "Another project opened. The text that you typed was not applied.",
                        cx,
                    );
                });
            }
        }
        self.drop_gone_text(cx);
        let session = self.session.read(cx);
        let table = session.table.clone();
        let selected = session.selected.clone();
        match &selected {
            Some(Selected::Sequence(name)) => self.set_target(Target::Sequence(name.clone()), cx),
            Some(Selected::Table(_)) => {}
            None => self.set_target(Target::None, cx),
        }
        let to_overview = selected.is_none() && self.seen.is_some();
        self.remember(selected.clone());
        self.sync_history(cx);
        if to_overview && !self.objects.focus_handle(cx).contains_focused(window, cx) {
            self.overview.focus_handle(cx).focus(window, cx);
        }
        let Some(table) = table else {
            cx.notify();
            return;
        };
        let fresh = !self
            .text_source
            .as_ref()
            .is_some_and(|t| Rc::ptr_eq(t, &table));
        if fresh {
            let same_table = self
                .text_source
                .as_ref()
                .is_some_and(|t| t.name == table.name);
            self.text_source = Some(table.clone());
            self.text_stale = true;
            if !same_table {
                let field = self.grid.read(cx).cursor_field(cx);
                self.set_target(field.map_or(Target::Table, Target::Field), cx);
                self.joins = Rc::new(Vec::new());
            }
            self.read_joins(table.name.clone(), cx);
        }
        self.resolve_pending(&table, window, cx);
        if std::mem::take(&mut self.focus_on_load) {
            self.focus_table(window, cx);
        }
        cx.notify();
    }

    fn resolve_pending(&mut self, table: &TableView, window: &mut Window, cx: &mut Context<Self>) {
        match self.pending.clone() {
            Some(Pending::Field { name, edit })
                if table
                    .fields
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&name)) =>
            {
                self.pending = None;
                self.tab = TableTab::Fields;
                self.grid
                    .update(cx, |grid, cx| grid.go_to(&name, edit, window, cx));
            }
            Some(Pending::Index(name))
                if table
                    .indexes
                    .iter()
                    .any(|i| i.name.eq_ignore_ascii_case(&name)) =>
            {
                self.pending = None;
                self.tab = TableTab::Indexes;
                self.indexes
                    .update(cx, |panel, cx| panel.go_to(&name, window, cx));
            }
            _ => {}
        }
    }

    fn focus_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.float_objects = false;
        if self.session.read(cx).table.is_none() {
            self.focus_on_load = true;
            return;
        }
        match self.tab {
            TableTab::Indexes => self.indexes.focus_handle(cx).focus(window, cx),
            _ => self.grid.focus_handle(cx).focus(window, cx),
        }
        cx.notify();
    }

    /// Opens an object from the palette.
    pub fn go_to(&mut self, object: &ObjectName, window: &mut Window, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.finish_edit(cx));
        let (selected, pending) = match object.kind {
            ObjectKind::Table => (Selected::Table(object.name.clone()), None),
            ObjectKind::Sequence => (Selected::Sequence(object.name.clone()), None),
            ObjectKind::Field => (
                Selected::Table(object.table.clone().unwrap_or_default()),
                Some(Pending::Field {
                    name: object.name.clone(),
                    edit: false,
                }),
            ),
            ObjectKind::Index => (
                Selected::Table(object.table.clone().unwrap_or_default()),
                Some(Pending::Index(object.name.clone())),
            ),
        };
        self.pending = pending;
        self.session
            .update(cx, |s, cx| s.select(Some(selected), cx));
        if let Some(table) = self.session.read(cx).table.clone() {
            self.resolve_pending(&table, window, cx);
        }
        self.focus_table(window, cx);
    }

    pub fn add_table(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let name = {
            let session = self.session.read(cx);
            let tables = session
                .summary
                .as_ref()
                .map(|s| s.tables.iter().map(|t| t.name.clone()).collect::<Vec<_>>())
                .unwrap_or_default();
            df::fresh_name("new-table", tables.iter().map(String::as_str))
        };
        let edits = vec![Edit::Add {
            df: df::new_table(&name),
        }];
        self.session.update(cx, |s, cx| {
            s.edit_and_select(edits, Selected::Table(name), cx)
        });
    }

    pub fn add_sequence(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let name = {
            let session = self.session.read(cx);
            let sequences = session
                .summary
                .as_ref()
                .map(|s| {
                    s.sequences
                        .iter()
                        .map(|q| q.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            df::fresh_name("new-sequence", sequences.iter().map(String::as_str))
        };
        let edits = vec![Edit::Add {
            df: df::new_sequence(&name),
        }];
        self.session.update(cx, |s, cx| {
            s.edit_and_select(edits, Selected::Sequence(name), cx)
        });
    }

    pub fn add_field(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.session.read(cx).table.clone() else {
            return;
        };
        let name = df::fresh_name("new-field", table.fields.iter().map(|f| f.name.as_str()));
        let order = table
            .fields
            .iter()
            .filter_map(|f| f.order)
            .max()
            .unwrap_or(0)
            .saturating_add(10);
        self.tab = TableTab::Fields;
        self.pending = Some(Pending::Field {
            name: name.clone(),
            edit: true,
        });
        let edits = vec![Edit::Add {
            df: df::new_field(&table.name, &name, order),
        }];
        self.session.update(cx, |s, cx| s.edit(edits, cx));
    }

    pub fn copy_df(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.session.read(cx).table.clone() {
            copy_text(table.df.clone(), ".df text", window, cx);
        }
    }

    pub fn copy_temp_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.session.read(cx).table.clone() {
            copy_text(df::temp_table(&table), "Temp-table", window, cx);
        }
    }

    pub fn copy_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.session.read(cx).table.clone() {
            copy_text(df::find(&table), "FIND", window, cx);
        }
    }

    pub fn copy_for_each(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.session.read(cx).table.clone() {
            copy_text(df::for_each(&table), "FOR EACH", window, cx);
        }
    }

    /// Keeps the place that the person leaves, for back.
    fn remember(&mut self, selected: Option<Selected>) {
        if selected == self.seen {
            return;
        }
        let left = std::mem::replace(&mut self.seen, selected);
        if std::mem::take(&mut self.walking) {
            return;
        }
        if let Some(left) = left {
            push_bounded(&mut self.back, left);
            self.forward.clear();
        }
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.finish_edit(cx));
        let mut from = std::mem::take(&mut self.back);
        let mut to = std::mem::take(&mut self.forward);
        self.walk(&mut from, &mut to, window, cx);
        self.back = from;
        self.forward = to;
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.finish_edit(cx));
        let mut from = std::mem::take(&mut self.forward);
        let mut to = std::mem::take(&mut self.back);
        self.walk(&mut from, &mut to, window, cx);
        self.forward = from;
        self.back = to;
    }

    /// Opens the newest place of `from` that still exists, and keeps the
    /// current one in `to`.
    fn walk(
        &mut self,
        from: &mut Vec<Selected>,
        to: &mut Vec<Selected>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let current = session.selected.clone();
        let Some(summary) = session.summary.clone() else {
            return;
        };
        while let Some(place) = from.pop() {
            let exists = match &place {
                Selected::Table(name) => summary.tables.iter().any(|t| &t.name == name),
                Selected::Sequence(name) => summary.sequences.iter().any(|q| &q.name == name),
            };
            if !exists || current.as_ref() == Some(&place) {
                continue;
            }
            if let Some(current) = current {
                push_bounded(to, current);
            }
            self.walking = true;
            self.session.update(cx, |s, cx| s.select(Some(place), cx));
            self.focus_table(window, cx);
            return;
        }
    }

    /// The project file and the table in view, when there are both.
    fn pin_target(&self, cx: &App) -> Option<(String, String)> {
        let session = self.session.read(cx);
        let Some(Selected::Table(name)) = &session.selected else {
            return None;
        };
        let project = session.project.as_ref()?;
        Some((project.path.clone(), name.clone()))
    }

    fn is_pinned(&self, cx: &App) -> bool {
        let Some((path, table)) = self.pin_target(cx) else {
            return false;
        };
        Prefs::get(cx)
            .project(&path)
            .is_some_and(|prefs| prefs.is_pinned(&table))
    }

    pub fn toggle_pin(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some((path, table)) = self.pin_target(cx) else {
            return;
        };
        let room = Prefs::get(cx)
            .project(&path)
            .is_none_or(|prefs| prefs.has_room_to_pin(&table));
        if !room {
            let message = format!("You can pin {PINS_MAX} tables for a project.");
            self.session
                .update(cx, |session, cx| session.fail(message, cx));
            return;
        }
        Prefs::update(cx, |settings| {
            settings.project_mut(&path).toggle_pin(&table);
        });
        self.objects
            .update(cx, |objects, cx| objects.refresh_pins(cx));
        cx.notify();
    }

    pub fn go_overview(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.finish_edit(cx));
        self.session.update(cx, |s, cx| s.select(None, cx));
    }

    fn read_joins(&mut self, table: String, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let command = Command::Relations {
            table: Some(table.clone()),
        };
        self.session.update(cx, |session, cx| {
            session.send(command, cx, move |session, reply, cx| {
                let current = session.table.as_ref().is_some_and(|t| t.name == table);
                if let (true, Reply::Relations(list)) = (current, reply) {
                    this.update(cx, |screen, cx| {
                        screen.joins = Rc::new(joins_of(&table, &list));
                        cx.notify();
                    })
                    .ok();
                }
            });
        });
    }

    pub fn duplicate_table(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let Some(table) = session.table.clone() else {
            return;
        };
        let tables = session
            .summary
            .as_ref()
            .map(|s| s.tables.iter().map(|t| t.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        let name = df::fresh_name(
            &format!("{}-copy", table.name),
            tables.iter().map(String::as_str),
        );
        let edits = vec![Edit::Add {
            df: df::renamed_table(&table.df, &table.name, &name),
        }];
        self.session.update(cx, |s, cx| {
            s.edit_and_select(edits, Selected::Table(name), cx)
        });
    }

    /// Adds a field for each row of a spreadsheet in the clipboard.
    pub fn paste_fields(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.session.read(cx).table.clone() else {
            return;
        };
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let order = table
            .fields
            .iter()
            .filter_map(|f| f.order)
            .max()
            .unwrap_or(0);
        let taken: Vec<String> = table.fields.iter().map(|f| f.name.clone()).collect();
        match df::pasted_fields(&table.name, &text, order.saturating_add(10), &taken) {
            Ok(fields) if fields.is_empty() => {}
            Ok(fields) => {
                let count = fields.len();
                let edits = fields.into_iter().map(|df| Edit::Add { df }).collect();
                self.tab = TableTab::Fields;
                let text = match count {
                    1 => "1 field added.".to_string(),
                    n => format!("{n} fields added."),
                };
                self.session
                    .update(cx, |s, cx| s.edit_announced(edits, text, cx));
            }
            Err(message) => self.session.update(cx, |s, cx| s.fail(message, cx)),
        }
    }

    pub fn add_index(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.session.read(cx).table.clone() else {
            return;
        };
        let Some(first) = table.fields.first() else {
            self.session
                .update(cx, |s, cx| s.fail("Add a field first.", cx));
            return;
        };
        let name = df::fresh_name("new-index", table.indexes.iter().map(|i| i.name.as_str()));
        let index = IndexView {
            name: name.clone(),
            primary: false,
            unique: false,
            word: false,
            inactive: false,
            area: table.area.clone(),
            description: None,
            fields: vec![IndexFieldView {
                name: first.name.clone(),
                ascending: true,
                abbreviated: false,
            }],
        };
        self.tab = TableTab::Indexes;
        self.pending = Some(Pending::Index(name));
        let edits = vec![Edit::Add {
            df: df::index_text(&table.name, &index),
        }];
        self.session.update(cx, |s, cx| s.edit(edits, cx));
    }

    /// The object that remove and rename act on: the row that has the focus.
    fn focused_object(&self, window: &Window, cx: &App) -> Option<ObjectName> {
        let selected = self.session.read(cx).selected.clone()?;
        if self.objects.focus_handle(cx).contains_focused(window, cx) {
            return Some(selected.object());
        }
        let Selected::Table(table) = selected else {
            return None;
        };
        match self.tab {
            TableTab::Fields if self.grid.focus_handle(cx).contains_focused(window, cx) => self
                .grid
                .read(cx)
                .cursor_field(cx)
                .map(|f| df::field(&table, &f)),
            TableTab::Indexes if self.indexes.focus_handle(cx).contains_focused(window, cx) => {
                (self.indexes.read(cx).cursor_index(cx)).map(|i| df::index(&table, &i))
            }
            _ => None,
        }
    }

    fn nothing_focused(&self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| {
            s.announce("Pick a table, a field or an index.", cx)
        });
    }

    /// Removes the table or sequence that a button named, when it is still the one on screen.
    pub fn remove_named(&mut self, object: ObjectName, cx: &mut Context<Self>) {
        if self.is_selected(&object, cx) {
            self.session
                .update(cx, |s, cx| s.edit(vec![Edit::Remove { object }], cx));
        }
    }

    /// Renames the table or sequence that a button named, when it is still the one on screen.
    pub fn rename_named(
        &mut self,
        object: ObjectName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selected(&object, cx) {
            rename_dialog(self.session.clone(), object, window, cx);
        }
    }

    fn is_selected(&self, object: &ObjectName, cx: &App) -> bool {
        let selected = self.session.read(cx).selected.clone();
        selected.is_some_and(|selected| selected.object() == *object)
    }

    pub fn remove_table(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected @ Selected::Table(_)) = self.session.read(cx).selected.clone() {
            self.remove_named(selected.object(), cx);
        }
    }

    pub fn rename_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected @ Selected::Table(_)) = self.session.read(cx).selected.clone() {
            self.rename_named(selected.object(), window, cx);
        }
    }

    pub fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(object) = self.focused_object(window, cx) else {
            self.nothing_focused(cx);
            return;
        };
        let fields = match (&object.kind, &object.table) {
            (ObjectKind::Field, Some(_)) => self.grid.read(cx).chosen_fields(cx),
            _ => Vec::new(),
        };
        if fields.len() > 1 {
            let table = object.table.clone().unwrap_or_default();
            let count = fields.len();
            let edits = fields
                .iter()
                .map(|name| Edit::Remove {
                    object: df::field(&table, name),
                })
                .collect();
            let text = format!("{count} fields removed.");
            self.session
                .update(cx, |s, cx| s.edit_announced(edits, text, cx));
            return;
        }
        self.session
            .update(cx, |s, cx| s.edit(vec![Edit::Remove { object }], cx));
    }

    pub fn move_fields(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = TableTab::Fields;
        self.grid
            .update(cx, |grid, cx| grid.move_chosen(down, window, cx));
    }

    pub fn choose_all_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = TableTab::Fields;
        let focus = self.grid.focus_handle(cx);
        window.focus(&focus, cx);
        self.grid.update(cx, |grid, cx| grid.choose_all(window, cx));
    }

    pub fn copy_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grid
            .update(cx, |grid, cx| grid.copy_chosen(window, cx));
    }

    pub fn copy_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.session.read(cx).table.clone() else {
            return;
        };
        match serde_json::to_string_pretty(&*table) {
            Ok(text) => copy_text(text, "JSON", window, cx),
            Err(error) => self
                .session
                .update(cx, |s, cx| s.fail(error.to_string(), cx)),
        }
    }

    pub fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(object) = self.focused_object(window, cx) else {
            self.nothing_focused(cx);
            return;
        };
        if object.kind == ObjectKind::Field {
            let name = object.name.clone();
            self.grid
                .update(cx, |grid, cx| grid.go_to(&name, true, window, cx));
            return;
        }
        rename_dialog(self.session.clone(), object, window, cx);
    }

    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow_objects(window, cx) {
            self.float_objects = true;
        } else {
            self.show_objects = true;
        }
        let filter = self.objects.read(cx).filter_focus(cx);
        filter.focus(window, cx);
        cx.notify();
    }

    pub fn toggle_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow_objects(window, cx) {
            self.float_objects = !self.float_objects;
        } else {
            self.show_objects = !self.show_objects;
        }
        cx.notify();
    }

    pub fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow_inspector(window, cx) {
            self.float_inspector = !self.float_inspector;
        } else {
            self.show_inspector = !self.show_inspector;
        }
        cx.notify();
    }

    /// Closes a floating panel. Returns whether one was open.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.float_objects || self.float_inspector;
        self.float_objects = false;
        self.float_inspector = false;
        cx.notify();
        open
    }

    fn is_narrow_objects(&self, window: &Window, cx: &App) -> bool {
        self.crowded || narrow(NARROW_OBJECTS_PX, window, cx)
    }

    fn is_narrow_inspector(&self, window: &Window, cx: &App) -> bool {
        self.crowded || narrow(NARROW_INSPECTOR_PX, window, cx)
    }

    /// Whether a panel beside the screen takes its room, such as the guide.
    pub fn set_crowded(&mut self, crowded: bool) {
        self.crowded = crowded;
    }

    fn apply_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.text_changed_since(cx) {
            Some(table) => {
                let screen = cx.entity();
                draft::ask_replace_newer(window, cx, screen, &table);
            }
            None => self.apply_text_now(cx),
        }
    }

    /// Whether the table changed after the text in the editor was typed, and its name when so.
    fn text_changed_since(&self, cx: &App) -> Option<String> {
        let table = self.text_source.as_ref()?;
        let typed = self.text.read(cx).value() != self.typed.base.as_str();
        let newer = self.typed.of.as_deref() == Some(table.name.as_str())
            && typed
            && table.df != self.typed.base;
        newer.then(|| table.name.clone())
    }

    pub(crate) fn apply_text_now(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.text_source.clone() else {
            return;
        };
        let text = self.text.read(cx).value().to_string();
        if text == table.df {
            return;
        }
        let object = ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: table.name.clone(),
        };
        let edit = Edit::Replace {
            object,
            df: text.clone(),
        };
        let screen = cx.entity().downgrade();
        self.session.update(cx, |s, cx| {
            s.edit_then(vec![edit], cx, move |cx| {
                screen
                    .update(cx, |screen, cx| {
                        let shown = screen.text.read(cx).value().to_string();
                        screen.typed.applied(&table.name, text, &shown);
                    })
                    .ok();
            });
        });
    }
}

/// A table that likely joins the table in view.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Join {
    table: String,
    fields: Vec<String>,
}

fn joins_of(table: &str, relations: &[Relation]) -> Vec<Join> {
    let mut sorted: Vec<&Relation> = relations.iter().collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.confidence));
    let mut joins: Vec<Join> = Vec::new();
    for relation in sorted {
        let other = if relation.parent == table {
            &relation.child
        } else if relation.child == table {
            &relation.parent
        } else {
            continue;
        };
        if other != table && !joins.iter().any(|j| &j.table == other) {
            joins.push(Join {
                table: other.clone(),
                fields: relation.fields.clone(),
            });
        }
    }
    joins
}

fn push_bounded(places: &mut Vec<Selected>, place: Selected) {
    if places.last() == Some(&place) {
        return;
    }
    if places.len() >= HISTORY_MAX {
        places.remove(0);
    }
    places.push(place);
}

fn copy_text(text: String, what: &str, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    window.push_notification(
        gpui_kit::component::notification::Notification::success(format!("{what} copied.")),
        cx,
    );
}

/// Whether the window is narrower than `threshold` at the current text scale.
fn narrow(threshold: f32, window: &Window, cx: &App) -> bool {
    let scale = f32::from(Look::global(cx).scale) / 100.0;
    window.viewport_size().width < px(threshold * scale)
}

fn rename_dialog(session: Entity<Session>, object: ObjectName, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(object.name.clone()));
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let look = *Look::global(cx);
        let input_ok = input.clone();
        let session = session.clone();
        let object = object.clone();
        dialog
            .title("Rename")
            .w(look.grid(100))
            .child(Input::new(&input).id("rename-input").aria_label("New name"))
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|button| button.label("Cancel").ghost()))
                    .child(
                        DialogAction::new()
                            .child(Button::new("rename-ok").label("Rename").primary()),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let name = input_ok.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return false;
                }
                if name != object.name {
                    let then = match object.kind {
                        ObjectKind::Sequence => Some(Selected::Sequence(name.clone())),
                        ObjectKind::Table => Some(Selected::Table(name.clone())),
                        ObjectKind::Field | ObjectKind::Index => None,
                    };
                    let edits = vec![Edit::Rename {
                        object: object.clone(),
                        new_name: name,
                    }];
                    session.update(cx, |s, cx| match then {
                        Some(then) => s.edit_and_select(edits, then, cx),
                        None => s.edit(edits, cx),
                    });
                }
                true
            })
    });
}

impl SchemaScreen {
    fn table_header(
        &self,
        table: &TableView,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = *Look::global(cx);
        let chosen = if self.tab == TableTab::Fields {
            self.grid.read(cx).chosen_count()
        } else {
            0
        };
        div()
            .flex_none()
            .px(look.grid(4))
            .pt(look.grid(3))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .when(narrow, |this| {
                this.child(
                    icon_button("show-objects", IconName::PanelLeftOpen, "Tables")
                        .on_click(cx.listener(|this, _, w, cx| this.toggle_objects(w, cx))),
                )
            })
            .child(self.walk_buttons())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(look.grid(2))
                    .child(
                        div()
                            .id("table-name")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(SharedString::from(table.name.clone()))
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(SharedString::from(table.name.clone())),
                    )
                    .children(table.label.clone().map(|label| {
                        div()
                            .text_sm()
                            .text_color(look.c(|p| p.text_muted))
                            .truncate()
                            .child(SharedString::from(label))
                    }))
                    .when(chosen > 1, |this| this.child(chosen_caption(chosen, &look))),
            )
            .child(
                icon_button("table-add-field", IconName::Plus, "Add field")
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(AddField), cx)),
            )
            .when(!narrow, |this| {
                this.child(
                    icon_button("table-add-index", IconName::SortAscending, "Add index")
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(AddIndex), cx)),
                )
                .child(self.rename_button("table-rename", Selected::Table(table.name.clone()), cx))
                .child(self.remove_button("table-remove", Selected::Table(table.name.clone()), cx))
                .child(
                    icon_button("table-details", IconName::PanelRight, "Details")
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleInspector), cx)),
                )
            })
            .child(more_menu(narrow, self.is_pinned(cx)))
    }

    /// A button for the object it names, whatever has the focus.
    fn rename_button(
        &self,
        id: &'static str,
        selected: Selected,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let object = selected.object();
        let label = format!("Rename {} {}", kind_word(object.kind), object.name);
        icon_button(id, Icons::Pencil, label).on_click(cx.listener(move |this, _, w, cx| {
            this.rename_named(object.clone(), w, cx);
        }))
    }

    fn remove_button(
        &self,
        id: &'static str,
        selected: Selected,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let object = selected.object();
        let label = format!("Remove {} {}", kind_word(object.kind), object.name);
        icon_button(id, Icons::Trash, label).on_click(cx.listener(move |this, _, _, cx| {
            this.remove_named(object.clone(), cx);
        }))
    }

    fn walk_buttons(&self) -> impl IntoElement {
        div()
            .flex_none()
            .flex()
            .when(self.back.is_empty() && self.forward.is_empty(), |this| {
                this.hidden()
            })
            .child(
                icon_button("go-back", IconName::ArrowLeft, "Back")
                    .disabled(self.back.is_empty())
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(GoBack), cx)),
            )
            .child(
                icon_button("go-forward", IconName::ArrowRight, "Forward")
                    .disabled(self.forward.is_empty())
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(GoForward), cx)),
            )
    }

    /// The tables that likely join this one, each a button that opens it.
    fn joins_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.joins.is_empty() {
            return None;
        }
        let look = *Look::global(cx);
        let more = self.joins.len().saturating_sub(JOINS_SHOWN);
        let buttons = self
            .joins
            .iter()
            .take(JOINS_SHOWN)
            .enumerate()
            .map(|(at, join)| {
                let table = join.table.clone();
                Button::new(gpui_kit::ElementId::NamedInteger("join".into(), at as u64))
                    .ghost()
                    .xsmall()
                    .label(SharedString::from(join.table.clone()))
                    .accessibility_label(SharedString::from(format!("Open {}", join.table)))
                    .tooltip(SharedString::from(join.fields.join(", ")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let object = ObjectName {
                            kind: ObjectKind::Table,
                            table: None,
                            name: table.clone(),
                        };
                        this.go_to(&object, window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .id("joins")
                .test_support()
                .role(Role::Group)
                .aria_label("Likely joins")
                .flex_none()
                .px(look.grid(4))
                .pt(look.grid(1))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(look.grid(1))
                .child(
                    div()
                        .mr(look.grid(1))
                        .child(crate::widgets::caption("Joins", cx)),
                )
                .children(buttons)
                .when(more > 0, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(format!("+{more}"))),
                    )
                })
                .into_any_element(),
        )
    }

    fn tabs(&self, table: &TableView, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let selected = TABS.iter().position(|t| *t == self.tab).unwrap_or(0);
        let counts = [
            table.fields.len(),
            table.indexes.len(),
            table.triggers.len(),
        ];
        let newer = self.text_changed_since(cx).is_some();
        div().flex_none().px(look.grid(3)).pt(look.grid(2)).child(
            TabBar::new("table-tabs")
                .underline()
                .small()
                .selected_index(selected)
                .children(TABS.iter().enumerate().map(|(at, tab)| {
                    let (label, name) = match counts.get(at) {
                        Some(n) => (format!("{} {n}", tab.title()), tab.title().to_string()),
                        None if newer && *tab == TableTab::Text => {
                            ("Text •".to_string(), "Text, table changed".to_string())
                        }
                        None => (tab.title().to_string(), tab.title().to_string()),
                    };
                    Tab::new().label(label).aria_label(name)
                }))
                .on_click(cx.listener(|this, at: &usize, _, cx| {
                    this.set_tab(TABS[(*at).min(TABS.len() - 1)], cx);
                })),
        )
    }

    fn triggers(&self, table: &TableView, cx: &App) -> AnyElement {
        let look = *Look::global(cx);
        if table.triggers.is_empty() {
            return quiet("No triggers.", cx).into_any_element();
        }
        div()
            .id("triggers")
            .test_support()
            .role(Role::List)
            .aria_label("Triggers of the table")
            .p(look.grid(4))
            .flex()
            .flex_col()
            .gap(look.grid(2))
            .children(table.triggers.iter().map(|t| {
                div()
                    .flex()
                    .gap(look.grid(3))
                    .text_sm()
                    .child(
                        div()
                            .w(look.grid(24))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(SharedString::from(t.event.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(SharedString::from(t.procedure.clone().unwrap_or_default())),
                    )
                    .child(
                        div()
                            .text_color(look.c(|p| p.text_muted))
                            .child(if t.overridable {
                                "override"
                            } else {
                                "no override"
                            }),
                    )
            }))
            .into_any_element()
    }

    /// Puts the text of the table in the editor, which it does only while the tab shows. Text
    /// that was typed and not applied stays, for its table.
    fn sync_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab != TableTab::Text || !self.text_stale {
            return;
        }
        self.text_stale = false;
        let Some(table) = self.text_source.clone() else {
            return;
        };
        let typed = self.text.read(cx).value().to_string();
        if self.typed.of.as_deref() == Some(table.name.as_str()) {
            if typed == self.typed.base || typed == table.df {
                self.show_text(&table.df, window, cx);
            }
            return;
        }
        if let Some(old) = self.typed.of.take() {
            if typed != self.typed.base {
                if let Some(words) = self.typed.keep(old, typed) {
                    self.session
                        .update(cx, |session, cx| session.fail(words, cx));
                }
            }
        }
        let kept = self
            .typed
            .drafts
            .remove(&table.name)
            .filter(|kept| kept.text != table.df);
        let (shown, base) = match kept {
            Some(kept) => (kept.text, kept.base),
            None => (table.df.clone(), table.df.clone()),
        };
        self.show_text(&shown, window, cx);
        self.typed.base = base;
        self.typed.of = Some(table.name.clone());
    }

    /// Replaces the text in the editor, as the base of what counts as typed.
    fn show_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.base = text.to_string();
        self.text.update(cx, |editor, cx| {
            editor.set_value(text.to_string(), window, cx)
        });
    }

    /// Whether text was typed and not applied, in the editor or for another table.
    #[must_use]
    pub fn text_unsaved(&self, cx: &App) -> bool {
        let typed =
            self.typed.of.is_some() && self.text.read(cx).value() != self.typed.base.as_str();
        typed || !self.typed.drafts.is_empty()
    }

    /// Lets go of the text typed for a table that is gone or has another name now, which Apply
    /// would make again, and says so.
    fn drop_gone_text(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let Some(summary) = session
            .summary
            .clone()
            .filter(|_| session.project.is_some())
        else {
            return;
        };
        let there = |name: &str| {
            let named = summary.tables.iter().filter(|table| table.name == name);
            named
                .into_iter()
                .any(|table| table.changed != Some(ChangeKind::Removed))
        };
        let mut gone: Vec<String> = self
            .typed
            .drafts
            .keys()
            .filter(|n| !there(n))
            .cloned()
            .collect();
        self.typed.drafts.retain(|name, _| there(name));
        let held = self.typed.of.clone().filter(|name| !there(name));
        if let Some(name) = held {
            if self.text.read(cx).value() != self.typed.base.as_str() {
                gone.push(name);
            }
            self.typed.of = None;
            self.typed.base = self.text.read(cx).value().to_string();
            self.text_stale = true;
        }
        let words = match gone.as_slice() {
            [] => return,
            [name] => format!("{name} is gone or has another name."),
            more => format!("{} tables are gone or have other names.", more.len()),
        };
        self.session.update(cx, |session, cx| {
            session.fail(
                format!("{words} The text that you typed was not applied."),
                cx,
            );
        });
    }

    /// Lets go of the text that was typed and not applied.
    pub fn forget_text(&mut self, cx: &mut Context<Self>) {
        self.typed.drafts.clear();
        self.typed.base = self.text.read(cx).value().to_string();
        self.text_stale = true;
        self.typed.of = None;
        cx.notify();
    }

    fn text_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let changed = self
            .text_source
            .as_ref()
            .is_some_and(|t| self.text.read(cx).value() != t.df.as_str());
        let newer = self.text_changed_since(cx).is_some();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().p(look.grid(2)).child(
                    Editor::new(&self.text)
                        .aria_label("Text of the table")
                        .h_full()
                        .bordered(false),
                ),
            )
            .when(changed, |this| {
                this.child(
                    div()
                        .flex_none()
                        .p(look.grid(2))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(look.grid(2))
                        .when(newer, |this| {
                            this.child(
                                div()
                                    .id("text-newer")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label("The table changed after you typed.")
                                    .flex_1()
                                    .text_xs()
                                    .text_color(look.c(|p| p.text_muted))
                                    .child("The table changed after you typed."),
                            )
                        })
                        .child(
                            Button::new("text-revert")
                                .label("Revert")
                                .ghost()
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(t) = this.text_source.clone() {
                                        this.show_text(&t.df, window, cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("text-apply")
                                .label("Apply")
                                .primary()
                                .small()
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.apply_text(window, cx)),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn overview_center(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(
                narrow || !self.back.is_empty() || !self.forward.is_empty(),
                |this| {
                    this.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(look.grid(2))
                            .px(look.grid(4))
                            .pt(look.grid(3))
                            .when(narrow, |this| {
                                this.child(
                                    icon_button("show-objects", IconName::PanelLeftOpen, "Tables")
                                        .on_click(
                                            cx.listener(|this, _, w, cx| {
                                                this.toggle_objects(w, cx)
                                            }),
                                        ),
                                )
                            })
                            .child(self.walk_buttons()),
                    )
                },
            )
            .child(div().flex_1().min_h_0().child(self.overview.clone()))
            .into_any_element()
    }

    fn center(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let session = self.session.read(cx);
        let selected = session.selected.clone();
        let table = session.table.clone();
        let look = *Look::global(cx);
        match (selected, table) {
            (None, _) => self.overview_center(narrow, cx),
            (Some(Selected::Sequence(name)), _) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(look.grid(4))
                        .pt(look.grid(3))
                        .flex()
                        .items_center()
                        .gap(look.grid(2))
                        .child(
                            div()
                                .flex_1()
                                .text_lg()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(SharedString::from(name.clone())),
                        )
                        .child(self.rename_button(
                            "sequence-rename",
                            Selected::Sequence(name.clone()),
                            cx,
                        ))
                        .child(self.remove_button(
                            "sequence-remove",
                            Selected::Sequence(name.clone()),
                            cx,
                        )),
                )
                .child(div().max_w(look.grid(120)).child(self.inspector.clone()))
                .into_any_element(),
            (Some(Selected::Table(_)), None) => quiet("Loading…", cx).into_any_element(),
            (Some(Selected::Table(_)), Some(table)) => {
                let body = match self.tab {
                    TableTab::Fields => self.grid.clone().into_any_element(),
                    TableTab::Indexes => self.indexes.clone().into_any_element(),
                    TableTab::Triggers => self.triggers(&table, cx),
                    TableTab::Text => self.text_tab(cx),
                    TableTab::History => self.history.clone().into_any_element(),
                };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.table_header(&table, narrow, cx))
                    .children(self.joins_row(cx))
                    .child(self.tabs(&table, cx))
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            }
        }
    }
}

fn panel(
    id: &'static str,
    width: u16,
    left: bool,
    floating: bool,
    cx: &App,
) -> impl IntoElement + ParentElement + use<> {
    let look = *Look::global(cx);
    div()
        .id(id)
        .test_support()
        .flex_none()
        .w(look.grid(width))
        .h_full()
        .bg(look.c(|p| p.surface))
        .border_color(look.c(|p| p.border))
        .when(left, |this| this.border_r_1())
        .when(!left, |this| this.border_l_1())
        .when(floating, |this| {
            let this = this.absolute().top_0().bottom_0().shadow_lg();
            if left { this.left_0() } else { this.right_0() }
        })
}

impl Render for SchemaScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_text(window, cx);
        let narrow_objects = self.is_narrow_objects(window, cx);
        let narrow_inspector = self.is_narrow_inspector(window, cx);
        let is_table = matches!(self.session.read(cx).selected, Some(Selected::Table(_)));
        let objects_docked = !narrow_objects && self.show_objects;
        let objects_floating = narrow_objects && self.float_objects;
        let inspector_docked = is_table && !narrow_inspector && self.show_inspector;
        let inspector_floating = is_table && narrow_inspector && self.float_inspector;
        let center = self.center(narrow_objects, cx);
        div()
            .id("schema")
            .test_support()
            .on_action(cx.listener(|this, _: &GoBack, w, cx| this.go_back(w, cx)))
            .on_action(cx.listener(|this, _: &GoForward, w, cx| this.go_forward(w, cx)))
            .on_action(cx.listener(|this, _: &GoOverview, w, cx| this.go_overview(w, cx)))
            .on_action(cx.listener(|this, _: &TogglePin, w, cx| this.toggle_pin(w, cx)))
            .on_action(cx.listener(|this, _: &CopyFind, w, cx| this.copy_find(w, cx)))
            .on_action(cx.listener(|this, _: &CopyForEach, w, cx| this.copy_for_each(w, cx)))
            .relative()
            .size_full()
            .flex()
            .when(objects_docked, |this| {
                this.child(panel("objects-panel", 64, true, false, cx).child(self.objects.clone()))
            })
            .child(div().flex_1().min_w_0().h_full().child(center))
            .when(inspector_docked, |this| {
                this.child(
                    panel("inspector-panel", 72, false, false, cx).child(self.inspector.clone()),
                )
            })
            .when(objects_floating, |this| {
                this.child(panel("objects-panel", 64, true, true, cx).child(self.objects.clone()))
            })
            .when(inspector_floating, |this| {
                this.child(
                    panel("inspector-panel", 72, false, true, cx).child(self.inspector.clone()),
                )
            })
    }
}

/// How many fields are chosen, beside the name of the table.
fn chosen_caption(chosen: usize, look: &Look) -> impl IntoElement + use<> {
    div()
        .id("fields-chosen")
        .test_support()
        .role(Role::Status)
        .aria_label(SharedString::from(format!("{chosen} fields chosen")))
        .flex_none()
        .text_sm()
        .text_color(look.c(|p| p.accent))
        .child(SharedString::from(format!("{chosen} chosen")))
}

fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "table",
        ObjectKind::Sequence => "sequence",
        ObjectKind::Field => "field",
        ObjectKind::Index => "index",
    }
}

fn more_menu(narrow: bool, pinned: bool) -> impl IntoElement {
    icon_button("table-more", IconName::Ellipsis, "More").dropdown_menu(move |menu, _, _| {
        let menu = if narrow {
            menu.menu("Add index", Box::new(AddIndex))
                .menu("Rename table", Box::new(RenameTable))
                .menu("Remove table", Box::new(RemoveTable))
                .menu("Details", Box::new(ToggleInspector))
                .separator()
        } else {
            menu
        };
        menu.menu("Copy as .df", Box::new(CopyTableDf))
            .menu("Copy as temp-table", Box::new(CopyTempTable))
            .menu("Copy as JSON", Box::new(CopyTableJson))
            .menu("Copy a FIND", Box::new(CopyFind))
            .menu("Copy a FOR EACH", Box::new(CopyForEach))
            .menu("Duplicate table", Box::new(DuplicateTable))
            .menu(
                if pinned { "Unpin table" } else { "Pin table" },
                Box::new(TogglePin),
            )
            .separator()
            .menu("Copy fields", Box::new(CopyFields))
            .menu("Paste fields", Box::new(PasteFields))
            .menu("Move fields up", Box::new(MoveUp))
            .menu("Move fields down", Box::new(MoveDown))
    })
}
