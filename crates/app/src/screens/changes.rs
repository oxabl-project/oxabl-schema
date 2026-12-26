//! The changes of the working copy, or between any two versions.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffHunkSeparator, DiffMode, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, ElementId, Entity, FocusHandle, Focusable, Role,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, div, px,
    uniform_list,
};
use oxabl_schema_api::{
    ChangeKind, Command, FailureKind, ObjectChange, ObjectKind, ObjectName, RenameHint, Reply,
    SchemaChanges, VersionInfo, VersionRef,
};
use oxabl_schema_engine::RealWorld;

use crate::actions::{CellDown, CellFirst, CellLast, CellUp, LIST};
use crate::session::{Session, Show, failure_parts};
use crate::theme::Look;
use crate::widgets::history::HistoryPanel;
use crate::widgets::version_pick::{self, OnPick};
use crate::widgets::{
    caption, change_mark, change_word, count, icon_button, quiet, review, text_diff,
};

/// Below this width the details go under the list.
const NARROW_PX: f32 = 900.0;
/// The most suggested renames that show at once.
const SUGGESTIONS_SHOWN: usize = 3;
/// The most renames that the person may accept or dismiss.
const RENAMES_MAX: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Fields,
    Text,
    History,
}

const VIEWS: [View; 3] = [View::Fields, View::Text, View::History];

/// One line of the tree: a table or sequence, or one of its fields or indexes.
#[derive(Debug, Clone)]
struct Row {
    top: usize,
    member: Option<usize>,
    name: SharedString,
    kind: ChangeKind,
    detail: SharedString,
}

pub struct ChangesScreen {
    session: Entity<Session>,
    from: VersionRef,
    to: VersionRef,
    renames: Vec<RenameHint>,
    dismissed: Vec<RenameHint>,
    changes: Option<Rc<SchemaChanges>>,
    rows: Rc<Vec<Row>>,
    cursor: Option<usize>,
    /// The object under the cursor, so that a new comparison keeps the cursor on it.
    pinned: Option<ObjectName>,
    loading: bool,
    failure: Option<String>,
    view: View,
    diff: Entity<DiffState>,
    history: Entity<HistoryPanel>,
    diff_top: Option<usize>,
    /// Whether the diff has the colors of the dark theme.
    diff_dark: bool,
    versions: Rc<Vec<VersionInfo>>,
    revision: Option<u64>,
    /// The path of the project that the sides and answers belong to.
    project: Option<String>,
    request: u64,
    filter: Entity<InputState>,
    filter_text: String,
    notice: Option<String>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ChangesScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ChangesScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let highlighter = text_diff::highlighter(cx);
        let diff = cx.new(|cx| {
            DiffState::new(Vec::new(), cx)
                .with_mode(DiffMode::Split)
                .with_context_lines(Some(3))
                .with_syntax_highlighter(move |language, text| highlighter(language, text))
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changes"));
        let history = cx.new(|cx| HistoryPanel::new(session.clone(), window, cx));
        let filtered = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refilter(cx);
            }
        });
        let subscriptions = vec![
            filtered,
            cx.observe_in(&session, window, |this, _, window, cx| {
                this.session_changed(window, cx)
            }),
        ];
        let mut screen = ChangesScreen {
            session,
            from: VersionRef::Head,
            to: VersionRef::Draft,
            renames: Vec::new(),
            dismissed: Vec::new(),
            changes: None,
            rows: Rc::new(Vec::new()),
            cursor: None,
            pinned: None,
            loading: false,
            failure: None,
            view: View::Fields,
            history,
            diff,
            diff_top: None,
            diff_dark: cx.theme().is_dark(),
            versions: Rc::new(Vec::new()),
            revision: None,
            project: None,
            request: 0,
            filter,
            filter_text: String::new(),
            notice: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        screen.session_changed(window, cx);
        screen
    }

    /// Compares `from` with `to`, with no renames.
    pub fn compare(
        &mut self,
        from: VersionRef,
        to: VersionRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from != self.from || to != self.to {
            self.renames.clear();
            self.dismissed.clear();
            self.cursor = None;
            self.pinned = None;
        }
        self.from = from;
        self.to = to;
        self.notice = None;
        self.reload(window, cx);
    }

    #[must_use]
    pub fn sides(&self) -> (&VersionRef, &VersionRef) {
        (&self.from, &self.to)
    }

    #[must_use]
    pub fn changes(&self) -> Option<&SchemaChanges> {
        self.changes.as_deref()
    }

    /// Moves to the next or the previous change.
    pub fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let next = match self.cursor {
            None if delta < 0 => last,
            None => 0,
            Some(at) => at.saturating_add_signed(delta).min(last),
        };
        self.select(next, window, cx);
    }

    fn session_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self
            .session
            .read(cx)
            .project
            .as_ref()
            .map(|p| p.path.clone());
        let switched = project != self.project;
        if switched {
            if self.project.is_some() {
                self.forget_project();
            }
            self.project = project;
        }
        let revision = self.session.read(cx).project.as_ref().map(|p| p.revision);
        if revision == self.revision && !switched {
            return;
        }
        self.revision = revision;
        if revision.is_none() {
            self.changes = None;
            self.rows = Rc::new(Vec::new());
            self.versions = Rc::new(Vec::new());
            cx.notify();
            return;
        }
        self.reload(window, cx);
    }

    /// Lets go of the sides, renames and answers that belong to the project before.
    fn forget_project(&mut self) {
        self.from = VersionRef::Head;
        self.to = VersionRef::Draft;
        self.renames.clear();
        self.dismissed.clear();
        self.cursor = None;
        self.pinned = None;
        self.notice = None;
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).project.is_none() {
            return;
        }
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        self.loading = true;
        self.failure = None;
        let command = Command::Compare {
            from: self.from.clone(),
            to: self.to.clone(),
            renames: self.renames.clone(),
        };
        let this = cx.entity().downgrade();
        let versions = this.clone();
        self.session.update(cx, |session, cx| {
            session.send(Command::Versions, cx, move |_, reply, cx| {
                if let Reply::Versions(list) = reply {
                    versions
                        .update(cx, |screen, cx| {
                            screen.versions = Rc::new(list);
                            cx.notify();
                        })
                        .ok();
                }
            });
            session.try_send_stoppable(command, cx, move |_, reply, cx| {
                let reply = reply.map_err(|failure| match failure.kind {
                    FailureKind::Cancelled => "Stopped.".to_string(),
                    _ => failure.message,
                });
                this.update(cx, |screen, cx| screen.compared(request, reply, cx))
                    .ok();
            });
        });
        cx.notify();
    }

    fn compared(&mut self, request: u64, reply: Result<Reply, String>, cx: &mut Context<Self>) {
        if request != self.request {
            return;
        }
        self.loading = false;
        match reply {
            Ok(Reply::Changes(changes)) => {
                self.rows = Rc::new(rows(&changes, &self.filter_text));
                self.changes = Some(Rc::new(changes));
                self.cursor = match self.pinned.take() {
                    Some(object) => self.row_of(&object),
                    None => (!self.rows.is_empty()).then_some(0),
                };
                self.pinned = self.cursor.and_then(|at| self.object_at(at));
                self.diff_top = None;
                self.sync_diff(cx);
            }
            Ok(_) => {}
            Err(message) => {
                self.failure = Some(message);
                self.changes = None;
                self.rows = Rc::new(Vec::new());
            }
        }
        cx.notify();
    }

    fn select(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) {
        if at >= self.rows.len() {
            return;
        }
        self.cursor = Some(at);
        self.pinned = self.object_at(at);
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.sync_diff(cx);
        self.sync_history(cx);
        cx.notify();
    }

    /// The object that a row shows.
    fn object_at(&self, at: usize) -> Option<ObjectName> {
        let row = self.rows.get(at)?;
        let top = self.changes.as_ref()?.objects.get(row.top)?;
        let shown = row.member.and_then(|m| top.members.get(m)).unwrap_or(top);
        Some(shown.object.clone())
    }

    fn row_of(&self, object: &ObjectName) -> Option<usize> {
        (0..self.rows.len()).find(|&at| self.object_at(at).as_ref() == Some(object))
    }

    fn current(&self) -> Option<(&ObjectChange, Option<&ObjectChange>)> {
        let row = self.rows.get(self.cursor?)?;
        let top = self.changes.as_ref()?.objects.get(row.top)?;
        let member = row.member.and_then(|m| top.members.get(m));
        Some((top, member))
    }

    /// Shows the history of the object in view, as the newest version names it.
    fn sync_history(&mut self, cx: &mut Context<Self>) {
        if self.view != View::History {
            return;
        }
        let object = self
            .current()
            .and_then(|(top, member)| newest_name(top, member));
        self.history
            .update(cx, |history, cx| history.show(object, cx));
    }

    fn sync_diff(&mut self, cx: &mut Context<Self>) {
        let top = self.cursor.and_then(|at| self.rows.get(at)).map(|r| r.top);
        if top == self.diff_top {
            return;
        }
        self.diff_top = top;
        let file = self.current().and_then(|(object, _)| {
            text_diff::file(
                &object.object.name,
                object.old_df.as_deref(),
                object.new_df.as_deref(),
            )
        });
        self.diff.update(cx, |diff, cx| {
            diff.set_files(file.into_iter().collect::<Vec<_>>(), cx)
        });
    }

    fn follow_theme(&mut self, cx: &mut Context<Self>) {
        let dark = cx.theme().is_dark();
        if dark == self.diff_dark {
            return;
        }
        self.diff_dark = dark;
        let highlighter = text_diff::highlighter(cx);
        self.diff.update(cx, |diff, cx| {
            diff.set_syntax_highlighter(move |language, text| highlighter(language, text), cx);
        });
    }

    fn swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        std::mem::swap(&mut self.from, &mut self.to);
        self.renames.clear();
        self.dismissed.clear();
        self.reload(window, cx);
    }

    fn accept(&mut self, hint: RenameHint, window: &mut Window, cx: &mut Context<Self>) {
        if self.renames.len() < RENAMES_MAX && !self.renames.contains(&hint) {
            self.renames.push(hint);
        }
        self.reload(window, cx);
    }

    fn dismiss_hint(&mut self, hint: RenameHint, cx: &mut Context<Self>) {
        if self.dismissed.len() < RENAMES_MAX {
            self.dismissed.push(hint);
        }
        cx.notify();
    }

    fn forget(&mut self, hint: &RenameHint, window: &mut Window, cx: &mut Context<Self>) {
        self.renames.retain(|r| r != hint);
        self.reload(window, cx);
    }

    fn suggestions(&self) -> Vec<RenameHint> {
        let Some(changes) = &self.changes else {
            return Vec::new();
        };
        (changes.likely_renames.iter())
            .filter(|hint| !self.dismissed.contains(hint))
            .cloned()
            .collect()
    }

    /// Gives the object in view back its state in the newest version.
    pub fn discard_current(&mut self, cx: &mut Context<Self>) {
        let Some(object) = self.cursor.and_then(|at| self.object_at(at)) else {
            return;
        };
        self.discard(object, cx);
    }

    /// Gives `object` back its state in the newest version, when it is still the one in view.
    fn discard(&mut self, object: ObjectName, cx: &mut Context<Self>) {
        if self.to != VersionRef::Draft || self.from != VersionRef::Head {
            return;
        }
        if self.cursor.and_then(|at| self.object_at(at)).as_ref() != Some(&object) {
            return;
        }
        let command = Command::DiscardChange {
            object,
            renames: self.renames.clone(),
        };
        self.session.update(cx, |session, cx| {
            session.send(command, cx, |session, _, cx| session.refresh(cx));
        });
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter_text = self.filter.read(cx).value().trim().to_lowercase();
        if let Some(changes) = self.changes.clone() {
            self.rows = Rc::new(rows(&changes, &self.filter_text));
            self.cursor = (!self.rows.is_empty()).then_some(0);
            self.pinned = self.cursor.and_then(|at| self.object_at(at));
            self.diff_top = None;
            self.sync_diff(cx);
        }
        cx.notify();
    }

    /// Copies the changes as Markdown for a review.
    pub fn copy_review(&mut self, cx: &mut Context<Self>) {
        let Some(changes) = &self.changes else {
            return;
        };
        let from = version_pick::label(&self.from);
        let to = version_pick::label(&self.to);
        cx.write_to_clipboard(ClipboardItem::new_string(review::markdown(
            changes, &from, &to,
        )));
        self.notice = Some("Copied the changes as Markdown.".to_string());
        cx.notify();
    }

    fn save_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::current_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&directory, Some("changes.md"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            this.update(cx, |screen, cx| screen.save_review_to(path, cx))
                .ok();
        })
        .detach();
    }

    /// Writes the changes as Markdown at `path` and as one HTML page beside it.
    pub fn save_review_to(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(changes) = self.changes.clone() else {
            return;
        };
        let from = version_pick::label(&self.from);
        let to = version_pick::label(&self.to);
        let markdown = review::markdown(&changes, &from, &to);
        let page = review::html(&changes, &from, &to);
        let html_path = path.with_extension("html");
        let write = cx.background_spawn(async move {
            let world = RealWorld::new();
            oxabl_schema_engine::World::write(&world, &path, markdown.as_bytes())
                .and_then(|()| {
                    oxabl_schema_engine::World::write(&world, &html_path, page.as_bytes())
                })
                .map(|()| (path, html_path))
                .map_err(|error| format!("Could not save the review: {error}."))
        });
        cx.spawn(async move |this, cx| {
            let written = write.await;
            this.update(cx, |screen, cx| {
                screen.notice = Some(match written {
                    Ok((md, html)) => format!("Saved {} and {}.", md.display(), html.display()),
                    Err(message) => message,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Copies the `.df` delta that makes `to` from `from`, in an order that loads.
    pub fn copy_delta(&mut self, cx: &mut Context<Self>) {
        let command = Command::PlanMigration {
            from: self.from.clone(),
            to: self.to.clone(),
            renames: self.renames.clone(),
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send(command, cx, move |_, reply, cx| {
                if let Reply::Migration(migration) = reply {
                    cx.write_to_clipboard(ClipboardItem::new_string(migration.up.clone()));
                    this.update(cx, |screen, cx| {
                        screen.notice = Some("Copied the .df delta.".to_string());
                        cx.notify();
                    })
                    .ok();
                }
            });
        });
    }

    fn plan(&mut self, cx: &mut Context<Self>) {
        let show = Show::Plan {
            from: self.from.clone(),
            to: self.to.clone(),
            renames: self.renames.clone(),
        };
        self.session
            .update(cx, |session, cx| session.show(show, cx));
    }
}

/// The rows of the tree. With a filter, a table whose name matches shows
/// with all its members, and any other only with the members that match.
fn rows(changes: &SchemaChanges, filter: &str) -> Vec<Row> {
    let total: usize = changes.objects.iter().map(|o| 1 + o.members.len()).sum();
    let mut out = Vec::with_capacity(total);
    let matches = |change: &ObjectChange| {
        filter.is_empty()
            || change.object.name.to_lowercase().contains(filter)
            || (change.old_name.as_deref()).is_some_and(|old| old.to_lowercase().contains(filter))
    };
    for (top, object) in changes.objects.iter().enumerate() {
        let whole = matches(object);
        if !whole && !object.members.iter().any(matches) {
            continue;
        }
        let fields = object
            .members
            .iter()
            .filter(|m| m.object.kind == ObjectKind::Field);
        let indexes = object.members.len() - fields.clone().count();
        let fields = fields.count();
        let mut detail = Vec::new();
        if fields > 0 {
            detail.push(plural(fields, "field", "fields"));
        }
        if indexes > 0 {
            detail.push(plural(indexes, "index", "indexes"));
        }
        out.push(Row {
            top,
            member: None,
            name: shown_name(object).into(),
            kind: object.kind.unwrap_or(ChangeKind::Changed),
            detail: detail.join(" · ").into(),
        });
        for (at, member) in object.members.iter().enumerate() {
            if !whole && !matches(member) {
                continue;
            }
            out.push(Row {
                top,
                member: Some(at),
                name: shown_name(member).into(),
                kind: member.kind.unwrap_or(ChangeKind::Changed),
                detail: kind_word(member.object.kind).into(),
            });
        }
    }
    out
}

/// The name of the object in view as the old side has it, or `None` for an
/// object that is new.
fn newest_name(top: &ObjectChange, member: Option<&ObjectChange>) -> Option<ObjectName> {
    let old = |change: &ObjectChange| {
        (change.kind != Some(ChangeKind::Added)).then(|| {
            change
                .old_name
                .clone()
                .unwrap_or_else(|| change.object.name.clone())
        })
    };
    let table = old(top)?;
    match member {
        None => Some(ObjectName {
            name: table,
            ..top.object.clone()
        }),
        Some(member) => Some(ObjectName {
            kind: member.object.kind,
            table: Some(table),
            name: old(member)?,
        }),
    }
}

/// Why the comparison failed, in one sentence, and a button that runs it again.
fn failed(message: &str, cx: &mut Context<ChangesScreen>) -> impl IntoElement + use<> {
    let look = *Look::global(cx);
    let (summary, _) = failure_parts(message);
    div()
        .id("changes-failed")
        .test_support()
        .role(Role::Alert)
        .aria_label(SharedString::from(summary.to_string()))
        .p(look.grid(4))
        .flex()
        .flex_col()
        .items_start()
        .gap(look.grid(2))
        .text_sm()
        .text_color(look.c(|p| p.text_muted))
        .child(SharedString::from(summary.to_string()))
        .child(
            Button::new("changes-retry")
                .small()
                .outline()
                .label("Retry")
                .accessibility_label("Compare again")
                .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
        )
}

/// A rename as words with an arrow drawn between the names, since the arrow
/// of the text font is too small to read.
fn rename_words(lead: &str, old: &str, new: &str, look: &Look) -> impl IntoElement + use<> {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(look.grid(1))
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .child(SharedString::from(lead.to_string())),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(old.to_string())),
        )
        .child(gpui_kit::component::Icon::new(IconName::ArrowRight).size(look.grid(3)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(new.to_string())),
        )
}

fn shown_name(object: &ObjectChange) -> String {
    match &object.old_name {
        Some(old) => format!("{old} → {}", object.object.name),
        None => object.object.name.clone(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", count(n as u64))
    }
}

fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Sequence => "sequence",
        ObjectKind::Table => "table",
        ObjectKind::Field => "field",
        ObjectKind::Index => "index",
    }
}

impl ChangesScreen {
    fn pick_handlers(&self, cx: &mut Context<Self>) -> (OnPick, OnPick) {
        let this = cx.entity().downgrade();
        let pick_from: OnPick = {
            let this = this.clone();
            Rc::new(move |side, window, cx| {
                this.update(cx, |s, cx| s.compare(side, s.to.clone(), window, cx))
                    .ok();
            })
        };
        let pick_to: OnPick = Rc::new(move |side, window, cx| {
            this.update(cx, |s, cx| s.compare(s.from.clone(), side, window, cx))
                .ok();
        });
        (pick_from, pick_to)
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let (pick_from, pick_to) = self.pick_handlers(cx);
        div()
            .id("changes-header")
            .test_support()
            .role(Role::Toolbar)
            .aria_label("Compare")
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(2))
            .px(look.grid(4))
            .py(look.grid(3))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(caption("From", cx))
            .child(version_pick::picker(
                "changes-from",
                "From",
                &self.from,
                &self.versions,
                pick_from,
            ))
            .child(
                icon_button(
                    "changes-swap",
                    gpui_kit::assets::IconName::ArrowLeftRight,
                    "Swap",
                )
                .on_click(cx.listener(|this, _, w, cx| this.swap(w, cx))),
            )
            .child(caption("To", cx))
            .child(version_pick::picker(
                "changes-to",
                "To",
                &self.to,
                &self.versions,
                pick_to,
            ))
            .child(div().flex_1())
            .child(self.totals(cx))
            .child(self.export_buttons(cx))
            .child(
                Button::new("changes-plan")
                    .ghost()
                    .small()
                    .label("Plan migration")
                    .disabled(self.rows.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.plan(cx))),
            )
    }

    fn export_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .child(
                icon_button(
                    "changes-review",
                    IconName::Copy,
                    "Copy for review, as Markdown",
                )
                .disabled(self.changes.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.copy_review(cx))),
            )
            .child(
                icon_button(
                    "changes-save-review",
                    Icons::Download,
                    "Save for review, as Markdown and HTML",
                )
                .disabled(self.changes.is_none())
                .on_click(cx.listener(|this, _, w, cx| this.save_review(w, cx))),
            )
            .child(
                icon_button("changes-delta", Icons::FileCode, "Copy the .df delta")
                    .disabled(self.rows.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.copy_delta(cx))),
            )
    }

    fn totals(&self, cx: &App) -> impl IntoElement {
        let look = *Look::global(cx);
        let text = match &self.changes {
            _ if self.loading => "Comparing…".to_string(),
            None => String::new(),
            Some(changes) => {
                let of = |kind| {
                    (changes.objects.iter())
                        .filter(|o| o.kind.unwrap_or(ChangeKind::Changed) == kind)
                        .count()
                };
                let parts = [
                    (of(ChangeKind::Added), "added"),
                    (of(ChangeKind::Changed), "changed"),
                    (of(ChangeKind::Renamed), "renamed"),
                    (of(ChangeKind::Removed), "removed"),
                ];
                let words: Vec<String> = (parts.iter())
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, word)| format!("{} {word}", count(*n as u64)))
                    .collect();
                words.join(" · ")
            }
        };
        div()
            .id("changes-totals")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .text_xs()
            .text_color(look.c(|p| p.text_muted))
            .child(SharedString::from(text))
    }
}

impl ChangesScreen {
    fn renames_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = *Look::global(cx);
        let suggestions = self.suggestions();
        if suggestions.is_empty() && self.renames.is_empty() {
            return None;
        }
        let more = suggestions.len().saturating_sub(SUGGESTIONS_SHOWN);
        let bar = div()
            .id("renames")
            .test_support()
            .role(Role::Group)
            .aria_label("Renames")
            .flex_none()
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .p(look.grid(2))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .bg(look.c(|p| p.surface))
            .children(
                suggestions
                    .into_iter()
                    .take(SUGGESTIONS_SHOWN)
                    .enumerate()
                    .map(|(at, hint)| self.suggestion(at, hint, cx)),
            )
            .when(more > 0, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(format!("{more} more after these."))),
                )
            })
            .children(
                self.renames
                    .iter()
                    .enumerate()
                    .map(|(at, hint)| self.accepted(at, hint, cx)),
            );
        Some(bar.into_any_element())
    }

    fn suggestion(&self, at: usize, hint: RenameHint, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let question = match hint.object.kind {
            ObjectKind::Table => "Same table?",
            ObjectKind::Sequence => "Same sequence?",
            ObjectKind::Field => "Same field?",
            ObjectKind::Index => "Same index?",
        };
        let text = format!("{question} {} → {}", hint.object.name, hint.new_name);
        let yes = hint.clone();
        div()
            .flex()
            .items_center()
            .gap(look.grid(2))
            .text_sm()
            .child(rename_words(
                question,
                &hint.object.name,
                &hint.new_name,
                &look,
            ))
            .child(
                Button::new(ElementId::NamedInteger("rename-yes".into(), at as u64))
                    .small()
                    .primary()
                    .label("Yes, renamed")
                    .accessibility_label(SharedString::from(format!("{text} Yes")))
                    .on_click(cx.listener(move |this, _, w, cx| this.accept(yes.clone(), w, cx))),
            )
            .child(
                Button::new(ElementId::NamedInteger("rename-no".into(), at as u64))
                    .small()
                    .ghost()
                    .label("No")
                    .accessibility_label(SharedString::from(format!("{text} No")))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.dismiss_hint(hint.clone(), cx)),
                    ),
            )
            .into_any_element()
    }

    fn accepted(&self, at: usize, hint: &RenameHint, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let text = format!("Renamed: {} → {}", hint.object.name, hint.new_name);
        let hint = hint.clone();
        div()
            .flex()
            .items_center()
            .gap(look.grid(2))
            .text_sm()
            .text_color(look.c(|p| p.text_muted))
            .child(rename_words(
                "Renamed:",
                &hint.object.name,
                &hint.new_name,
                &look,
            ))
            .child(
                Button::new(ElementId::NamedInteger("rename-undo".into(), at as u64))
                    .small()
                    .ghost()
                    .label("Not a rename")
                    .accessibility_label(SharedString::from(format!("{text}. Not a rename")))
                    .on_click(cx.listener(move |this, _, w, cx| this.forget(&hint, w, cx))),
            )
            .into_any_element()
    }
}

fn tree_row(
    row: &Row,
    index: usize,
    selected: bool,
    focused: bool,
    cx: &App,
) -> impl IntoElement + StatefulInteractiveElement + use<> {
    let look = *Look::global(cx);
    let indent = if row.member.is_some() { 6 } else { 1 };
    let label = format!("{}, {}", row.name, change_word(row.kind));
    div()
        .id(ElementId::NamedInteger("change".into(), index as u64))
        .test_support()
        .role(Role::TreeItem)
        .aria_label(SharedString::from(label))
        .aria_selected(selected)
        .w_full()
        .h(look.grid(7))
        .min_w_0()
        .overflow_hidden()
        .pl(look.grid(indent))
        .pr(look.grid(2))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .rounded(look.grid(1))
        .text_sm()
        .cursor_pointer()
        .when(selected, |this| this.bg(look.c(|p| p.selection)))
        .when(selected && focused, |this| {
            this.border_1().border_color(look.c(|p| p.accent))
        })
        .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
        .child(change_mark(row.kind, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(row.member.is_none(), |this| {
                    this.font_weight(gpui_kit::FontWeight::MEDIUM)
                })
                .child(row.name.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .child(row.detail.clone()),
        )
}

impl ChangesScreen {
    fn tree(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let rows = self.rows.clone();
        let cursor = self.cursor;
        let focused = self.focus.contains_focused(window, cx);
        let this = cx.entity().downgrade();
        let list = uniform_list("changes-list", rows.len(), move |range, _, cx| {
            range
                .map(|index| {
                    let this = this.clone();
                    tree_row(&rows[index], index, cursor == Some(index), focused, cx).on_click(
                        move |_, window, cx| {
                            this.update(cx, |screen, cx| {
                                screen.select(index, window, cx);
                                window.focus(&screen.focus, cx);
                            })
                            .ok();
                        },
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .p(look.grid(1));
        let empty = match (&self.failure, &self.changes) {
            (Some(_), _) => None,
            (None, Some(_)) if self.rows.is_empty() && !self.filter_text.is_empty() => {
                Some("Nothing matches.".to_string())
            }
            (None, Some(_)) if self.rows.is_empty() => Some("No changes.".to_string()),
            (None, None) if self.loading => Some("Comparing…".to_string()),
            _ => None,
        };
        div()
            .id("changes-tree")
            .test_support()
            .key_context(LIST)
            .track_focus(&self.focus)
            .role(Role::Tree)
            .aria_label("Changed objects")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &CellUp, w, cx| this.step(-1, w, cx)))
            .on_action(cx.listener(|this, _: &CellDown, w, cx| this.step(1, w, cx)))
            .on_action(cx.listener(|this, _: &CellFirst, w, cx| this.select(0, w, cx)))
            .on_action(cx.listener(|this, _: &CellLast, w, cx| {
                let last = this.rows.len().saturating_sub(1);
                this.select(last, w, cx);
            }))
            .child(
                div().flex_none().p(look.grid(2)).child(
                    Input::new(&self.filter)
                        .id("changes-filter")
                        .aria_label("Filter changes")
                        .small()
                        .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                ),
            )
            .children(empty.map(|text| quiet(text, cx)))
            .children(self.failure.as_deref().map(|message| failed(message, cx)))
            .child(list)
            .into_any_element()
    }
}

impl ChangesScreen {
    fn details(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let Some((top, member)) = self.current() else {
            return quiet("Pick a change.", cx).into_any_element();
        };
        let shown = member.unwrap_or(top);
        let title = format!("{} {}", kind_word(shown.object.kind), shown_name(shown));
        let title_text = title.clone();
        let can_discard = self.to == VersionRef::Draft && self.from == VersionRef::Head;
        let tab = VIEWS.iter().position(|v| *v == self.view).unwrap_or(0);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(look.grid(4))
                    .pt(look.grid(3))
                    .flex()
                    .items_center()
                    .gap(look.grid(2))
                    .child(change_mark(shown.kind.unwrap_or(ChangeKind::Changed), cx))
                    .child(
                        div()
                            .id("change-title")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(SharedString::from(title.clone()))
                            .flex_1()
                            .min_w_0()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(SharedString::from(title)),
                    )
                    .when(can_discard, |this| {
                        this.child(self.discard_button(shown.object.clone(), &title_text, cx))
                    }),
            )
            .child(
                div().flex_none().px(look.grid(3)).pt(look.grid(2)).child(
                    TabBar::new("change-tabs")
                        .underline()
                        .small()
                        .selected_index(tab)
                        .child(Tab::new().label("Fields").aria_label("Fields"))
                        .child(Tab::new().label("Text").aria_label("Text"))
                        .child(Tab::new().label("History").aria_label("History"))
                        .on_click(cx.listener(|this, at: &usize, _, cx| {
                            this.view = VIEWS[(*at).min(VIEWS.len() - 1)];
                            this.sync_history(cx);
                            cx.notify();
                        })),
                ),
            )
            .child(div().flex_1().min_h_0().child(match self.view {
                View::Fields => attribute_view(top, member, cx),
                View::Text => self.text_view(cx),
                View::History => self.history.clone().into_any_element(),
            }))
            .into_any_element()
    }

    fn discard_button(
        &self,
        object: ObjectName,
        title: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        Button::new("change-discard")
            .ghost()
            .small()
            .icon(IconName::Undo2)
            .label("Discard")
            .accessibility_label(SharedString::from(format!("Discard {title}")))
            .tooltip("Put back the old one in the working copy")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.discard(object.clone(), cx);
            }))
    }

    fn text_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let split = self.diff.read(cx).mode() == DiffMode::Split;
        let has_file = !self.diff.read(cx).files().is_empty();
        if !has_file {
            return quiet("No text.", cx).into_any_element();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(look.grid(4))
                    .py(look.grid(1))
                    .flex()
                    .justify_end()
                    .child(
                        Button::new("diff-mode")
                            .ghost()
                            .small()
                            .label(if split { "Unified" } else { "Side by side" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mode = if split {
                                    DiffMode::Unified
                                } else {
                                    DiffMode::Split
                                };
                                this.diff.update(cx, |diff, cx| diff.set_mode(mode, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("change-text")
                    .test_support()
                    .role(Role::Document)
                    .aria_label("Text before and after")
                    .flex_1()
                    .min_h_0()
                    .child(
                        Diff::new(&self.diff)
                            .size_full()
                            .header_visible(false)
                            .hunk_separator(DiffHunkSeparator::Simple),
                    ),
            )
            .into_any_element()
    }
}

fn attribute_view(top: &ObjectChange, member: Option<&ObjectChange>, cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let groups: Vec<&ObjectChange> = match member {
        Some(member) => vec![member],
        None => std::iter::once(top).chain(top.members.iter()).collect(),
    };
    let lines: usize = groups.iter().map(|g| g.attributes.len() + 1).sum();
    let mut list = div()
        .id("change-fields")
        .test_support()
        .role(Role::Table)
        .aria_label("Attributes before and after")
        .size_full()
        .overflow_y_scroll()
        .p(look.grid(4))
        .flex()
        .flex_col()
        .gap(look.grid(1));
    list = list.child(attribute_header(cx));
    let mut at = 0;
    for group in groups {
        list = list.child(group_line(group, cx));
        let only_members = group.kind.is_none() && !group.members.is_empty();
        if group.attributes.is_empty() && !only_members {
            let text = match group.kind {
                Some(ChangeKind::Added) => "New. See Text for its definition.",
                Some(ChangeKind::Removed) => "Removed. See Text for what it was.",
                Some(ChangeKind::Renamed) => "Only the name changed.",
                _ => "No attribute changed.",
            };
            list = list.child(
                div()
                    .pl(look.grid(6))
                    .text_xs()
                    .text_color(look.c(|p| p.text_muted))
                    .child(text),
            );
        }
        for change in &group.attributes {
            list = list.child(attribute_line(at, change, cx));
            at += 1;
        }
    }
    assert!(at < lines.max(1));
    list.into_any_element()
}

fn attribute_header(cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .gap(look.grid(3))
        .pb(look.grid(1))
        .border_b_1()
        .border_color(look.c(|p| p.border))
        .text_xs()
        .text_color(look.c(|p| p.text_muted))
        .child(
            div()
                .w(look.grid(36))
                .flex_none()
                .pl(look.grid(6))
                .child("Attribute"),
        )
        .child(div().flex_1().min_w_0().child("Before"))
        .child(div().flex_1().min_w_0().child("After"))
}

fn group_line(group: &ObjectChange, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .pt(look.grid(2))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_sm()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .child(change_mark(group.kind.unwrap_or(ChangeKind::Changed), cx))
        .child(SharedString::from(format!(
            "{} {}",
            kind_word(group.object.kind),
            shown_name(group)
        )))
}

fn attribute_line(
    at: usize,
    change: &oxabl_schema_api::AttributeChange,
    cx: &App,
) -> impl IntoElement {
    let look = *Look::global(cx);
    let old = change.old.as_deref().map(plain);
    let new = change.new.as_deref().map(plain);
    let said = |value: &Option<String>| value.clone().unwrap_or_else(|| "none".to_string());
    let label = format!("{}: {} → {}", change.keyword, said(&old), said(&new));
    div()
        .id(ElementId::NamedInteger("attribute".into(), at as u64))
        .test_support()
        .role(Role::Row)
        .aria_label(SharedString::from(label))
        .flex()
        .items_center()
        .gap(look.grid(3))
        .text_sm()
        .child(
            div()
                .w(look.grid(36))
                .flex_none()
                .pl(look.grid(6))
                .flex()
                .gap(look.grid(1))
                .child(SharedString::from(change.keyword.clone()))
                .when(change.physical, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(look.c(|p| p.text_muted))
                            .child("storage"),
                    )
                }),
        )
        .child(attribute_value(old, look.c(|p| p.removed), cx))
        .child(attribute_value(new, look.c(|p| p.added), cx))
}

/// An attribute value as a person reads it: without the quotes of the `.df`
/// text, and `none` in a quiet color when there is none.
fn attribute_value(value: Option<String>, color: gpui_kit::Hsla, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let mono = gpui_kit::component::ActiveTheme::theme(cx)
        .mono_font_family
        .clone();
    let cell = div().flex_1().min_w_0().px(look.grid(1)).truncate();
    match value {
        Some(text) => cell
            .font_family(mono)
            .text_color(color)
            .child(SharedString::from(text)),
        None => cell
            .italic()
            .text_color(look.c(|p| p.text_muted))
            .child("none"),
    }
}

/// A `.df` value without its quotes, so that `"A ""B"""` reads `A "B"`.
fn plain(value: &str) -> String {
    let inner = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    match inner {
        Some(inner) => inner.replace("\"\"", "\""),
        None => value.to_string(),
    }
}

impl Render for ChangesScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let scale = f32::from(look.scale) / 100.0;
        let narrow = window.viewport_size().width < px(NARROW_PX * scale);
        self.follow_theme(cx);
        let tree = self.tree(window, cx);
        let details = self.details(cx);
        let renames = self.renames_bar(cx);
        div()
            .id("changes")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .children(renames)
            .children(self.notice.clone().map(|text| {
                div()
                    .id("changes-notice")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(text.clone()))
                    .px(look.grid(4))
                    .py(look.grid(1))
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(text))
            }))
            .children(
                self.changes
                    .as_ref()
                    .and_then(|c| {
                        let notes: Vec<&str> = [c.not_kept.as_deref(), c.not_stored.as_deref()]
                            .into_iter()
                            .flatten()
                            .collect();
                        (!notes.is_empty()).then(|| notes.join(" "))
                    })
                    .map(|text| {
                        div()
                            .id("changes-not-kept")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(SharedString::from(text.clone()))
                            .px(look.grid(4))
                            .py(look.grid(1))
                            .text_sm()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(text))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(look.grid(80))
                    .flex()
                    .when(narrow, |this| this.flex_col())
                    .child(
                        div()
                            .when(!narrow, |this| this.flex_none())
                            .when(narrow, |this| this.flex_1().min_h_0().w_full().border_b_1())
                            .when(!narrow, |this| this.w(look.grid(80)).h_full().border_r_1())
                            .border_color(look.c(|p| p.border))
                            .bg(look.c(|p| p.surface))
                            .child(tree),
                    )
                    .child(div().flex_1().min_w_0().min_h_0().child(details)),
            )
    }
}
