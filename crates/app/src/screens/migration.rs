//! The migration of a pair of versions, or the one saved with a version:
//! its steps as a checklist, its risks, its scripts, and a test run.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::mpsc::TryRecvError;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, ElementId, Entity, Focusable as _, PathPromptOptions,
    Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window, div, px,
};
use oxabl_schema_api::{ASK_RUN_SCRIPTS, ASK_SCRIPT_RAN};
use oxabl_schema_api::{
    Access, AppliedMigration, Command, ConnectionState, Failure, FailureKind, Migration,
    MigrationScript, RenameHint, Reply, Risk, RiskLevel, ScriptPhase, SectionKind, Simulation,
    StepAction, VersionId, VersionInfo, VersionRef,
};
use oxabl_schema_link::Cancel;

use crate::actions::{CellDown, CellEdit, CellFirst, CellLast, CellToggle, CellUp, LIST};
use crate::session::{Running, Session, Show};
use crate::theme::Look;
use crate::widgets::format::now_ms;
use crate::widgets::run_panel::{self, RunKind};
use crate::widgets::step_detail;
use crate::widgets::version_pick::{self, OnPick};
use crate::widgets::{caption, df_highlight, quiet};

/// Below this width the editor goes under the steps.
const NARROW_PX: f32 = 900.0;
/// The most steps that the checklist remembers as done.
const DONE_MAX: usize = 1_000;
/// The most losses that the question of Apply lists.
const LOSSES_MAX: usize = 8;

/// What the screen shows the migration of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Pair {
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
    },
    /// The migration that leads to a version from the one before.
    Version(VersionId),
}

/// One step of the checklist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A script, by its place in the scripts of the migration.
    Script(usize),
    /// A load of a section, by its place in the sections.
    Section(usize),
    /// An index build, an area move or a step for the person, by its place in
    /// the steps of the migration.
    Other(usize),
}

enum Run {
    Idle,
    Running {
        kind: RunKind,
        cancel: Cancel,
    },
    Done {
        kind: RunKind,
        simulation: Simulation,
    },
    Failed {
        kind: RunKind,
        message: String,
        question: Option<Question>,
        /// The connection of the run, which the refusal is about.
        connection: Option<String>,
    },
}

/// What a refused run waits for a person to say.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Question {
    /// Whether the scripts that the app did not write may run: the
    /// consent that the engine gave with the list of them.
    RunScripts(Option<String>),
    /// Whether a script that started before the app stopped ran, in the
    /// database whose name the person typed.
    ScriptRan(String),
    /// Whether the stopped apply of this connection ends with the database
    /// as it is.
    End(String),
}

/// How often a run looks for its answer and shows the time of its step again.
const TICK: std::time::Duration = std::time::Duration::from_millis(500);

pub struct MigrationScreen {
    session: Entity<Session>,
    target: Option<Target>,
    migration: Option<Rc<Migration>>,
    scripts: Vec<MigrationScript>,
    steps: Vec<Step>,
    /// The name of each step, as the engine names it in a run.
    names: Vec<String>,
    cursor: Option<usize>,
    done: BTreeSet<usize>,
    dirty: bool,
    loading: bool,
    failure: Option<String>,
    notice: Option<String>,
    run: Run,
    editor: Entity<EditorState>,
    editor_for: Option<Step>,
    versions: Rc<Vec<VersionInfo>>,
    /// What the scripts in view belong to.
    shown: Option<Target>,
    /// How many times the person changed a script.
    edits: u64,
    /// The path and the revision of the project that the screen shows.
    revision: Option<(String, u64)>,
    /// The path of the project that the edited scripts belong to.
    edits_of: Option<String>,
    request: u64,
    records: Vec<AppliedMigration>,
    /// The scroll of the steps, so that the end of a run comes into view.
    steps_scroll: ScrollHandle,
    focus: gpui_kit::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl MigrationScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(df_highlight::ABL)
                .line_number(true);
            state.set_highlighter_factory(df_highlight::factory(), cx);
            state
        });
        let subscriptions = vec![
            cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.edited(cx);
                }
            }),
            cx.observe(&session, |this, _, cx| this.session_changed(cx)),
        ];
        let mut screen = MigrationScreen {
            session,
            target: None,
            migration: None,
            scripts: Vec::new(),
            steps: Vec::new(),
            names: Vec::new(),
            cursor: None,
            done: BTreeSet::new(),
            dirty: false,
            loading: false,
            failure: None,
            notice: None,
            run: Run::Idle,
            editor,
            editor_for: None,
            versions: Rc::new(Vec::new()),
            revision: None,
            edits_of: None,
            request: 0,
            shown: None,
            edits: 0,
            records: Vec::new(),
            steps_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        screen.session_changed(cx);
        screen
    }

    /// Plans the migration from `from` to `to`.
    pub fn plan(
        &mut self,
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
        cx: &mut Context<Self>,
    ) {
        self.set_target(Target::Pair { from, to, renames }, cx);
    }

    /// Shows the migration that leads to `version`.
    pub fn open_version(&mut self, version: VersionId, cx: &mut Context<Self>) {
        self.set_target(Target::Version(version), cx);
    }

    /// Whether edited scripts are not saved yet.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.dirty
    }

    /// Whether the edited scripts have a version to be saved with.
    #[must_use]
    pub fn saveable(&self) -> bool {
        self.version().is_some()
    }

    /// Whether showing `show` replaces edited scripts that are not saved.
    #[must_use]
    pub fn would_lose(&self, show: &Show) -> bool {
        let target = match show {
            Show::Plan { from, to, renames } => Target::Pair {
                from: from.clone(),
                to: to.clone(),
                renames: renames.clone(),
            },
            Show::Migration(version) => Target::Version(*version),
            Show::Compare { .. } => return false,
        };
        self.dirty && self.target.as_ref() != Some(&target)
    }

    /// Lets go of the edited scripts that are not saved.
    pub fn forget_edits(&mut self, cx: &mut Context<Self>) {
        self.dirty = false;
        cx.notify();
    }

    /// Whether a simulation that this screen started runs now.
    #[must_use]
    pub fn simulating(&self) -> bool {
        matches!(
            self.run,
            Run::Running {
                kind: RunKind::Simulate,
                ..
            }
        )
    }

    #[must_use]
    pub fn migration(&self) -> Option<&Migration> {
        self.migration.as_deref()
    }

    #[must_use]
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// Opens a step in the editor.
    pub fn open_step(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.steps.get(at).copied() else {
            return;
        };
        self.cursor = Some(at);
        self.editor_for = None;
        let (language, text) = match step {
            Step::Script(i) => (df_highlight::ABL, self.scripts[i].abl.clone()),
            Step::Section(i) => {
                let section = self.migration.as_ref().and_then(|m| m.sections.get(i));
                (
                    df_highlight::LANGUAGE,
                    section.map(|s| s.df.clone()).unwrap_or_default(),
                )
            }
            Step::Other(_) => {
                self.editor_for = Some(step);
                cx.notify();
                return;
            }
        };
        self.editor.update(cx, |editor, cx| {
            editor.set_highlighter(language, cx);
            editor.set_value(text, window, cx);
        });
        self.editor_for = Some(step);
        cx.notify();
    }

    fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.target.as_ref() != Some(&target) {
            self.done.clear();
            self.cursor = None;
            self.run = Run::Idle;
            self.notice = None;
        }
        self.target = Some(target);
        self.reload(cx);
    }

    fn session_changed(&mut self, cx: &mut Context<Self>) {
        self.forget_other_connection(cx);
        let project = self.session.read(cx).project.clone();
        let revision = project.as_ref().map(|p| (p.path.clone(), p.revision));
        if revision == self.revision {
            return;
        }
        let path = project.as_ref().map(|p| p.path.clone());
        let other = self.revision.as_ref().map(|(path, _)| path) != path.as_ref();
        self.revision = revision;
        let Some(project) = project else {
            self.target = None;
            self.dirty = false;
            self.migration = None;
            self.steps.clear();
            cx.notify();
            return;
        };
        if other && self.target.is_some() {
            if self.dirty {
                self.notice = Some(EDITS_LEFT.to_string());
            }
            self.target = None;
            self.shown = None;
            self.dirty = false;
        }
        if self.target.is_none() {
            let from = project.head.map_or(VersionRef::Empty, |_| VersionRef::Head);
            self.target = Some(Target::Pair {
                from,
                to: VersionRef::Draft,
                renames: Vec::new(),
            });
        }
        if !self.dirty {
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        self.loading = true;
        self.failure = None;
        let command = match target {
            Target::Pair { from, to, renames } => Command::PlanMigration { from, to, renames },
            Target::Version(version) => Command::Migration { version },
        };
        let this = cx.entity().downgrade();
        let versions = this.clone();
        self.session.update(cx, |session, cx| {
            session.try_send(Command::Versions, cx, move |_, reply, cx| {
                if let Ok(Reply::Versions(list)) = reply {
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
                    FailureKind::Cancelled => Failure::new(FailureKind::Cancelled, "Stopped."),
                    _ => failure,
                });
                this.update(cx, |screen, cx| screen.planned(request, reply, cx))
                    .ok();
            });
        });
        self.load_records(cx);
        cx.notify();
    }

    /// Reads where each database stands.
    fn load_records(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.try_send(Command::Applied, cx, move |_, reply, cx| {
                if let Ok(Reply::Applied(records)) = reply {
                    this.update(cx, |screen, cx| {
                        screen.records = records;
                        cx.notify();
                    })
                    .ok();
                }
            });
        });
    }

    fn planned(&mut self, request: u64, reply: Result<Reply, Failure>, cx: &mut Context<Self>) {
        if request != self.request {
            return;
        }
        self.loading = false;
        // The person typed after the request: the text stays until it is saved or let go.
        if self.dirty && self.shown == self.target {
            cx.notify();
            return;
        }
        self.shown = self.target.clone();
        match reply {
            Ok(Reply::Migration(migration)) if self.migration.as_deref() == Some(&*migration) => {}
            Ok(Reply::Migration(migration)) => {
                self.scripts = migration.scripts.clone();
                self.steps = steps(&migration);
                self.names = names(&migration, &self.steps);
                self.migration = Some(Rc::from(migration));
                self.dirty = false;
                self.editor_for = None;
                self.cursor = self.cursor.filter(|at| *at < self.steps.len());
            }
            Ok(_) => {}
            Err(failure) => {
                self.failure = Some(failure.message);
                self.migration = None;
                self.steps.clear();
                self.names.clear();
            }
        }
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(Step::Script(i)) = self.editor_for else {
            return;
        };
        let text = self.editor.read(cx).value().to_string();
        let Some(script) = self.scripts.get_mut(i) else {
            return;
        };
        if script.abl == text {
            return;
        }
        script.abl = text;
        script.generated = false;
        if !self.dirty {
            self.edits_of = self.revision.as_ref().map(|(path, _)| path.clone());
        }
        self.dirty = true;
        self.edits = self.edits.wrapping_add(1);
        cx.notify();
    }

    /// The version that the migration leads to, when it is a saved one.
    fn version(&self) -> Option<VersionId> {
        match self.target.as_ref()? {
            Target::Version(id) => Some(*id),
            Target::Pair {
                to: VersionRef::Version(id),
                ..
            } => Some(*id),
            Target::Pair { .. } => None,
        }
    }

    /// Whether Simulate and Apply run exactly the migration on screen.
    fn is_saved_migration(&self) -> bool {
        match self.target.as_ref() {
            Some(Target::Version(_)) => true,
            Some(Target::Pair {
                from,
                to: VersionRef::Version(id),
                ..
            }) => {
                let parent = (self.versions.iter())
                    .find(|v| v.id == *id)
                    .map(|v| v.parent.map_or(VersionRef::Empty, VersionRef::Version));
                parent.as_ref() == Some(from)
            }
            _ => false,
        }
    }

    fn renames(&self) -> Vec<RenameHint> {
        self.migration
            .as_ref()
            .map(|m| m.renames.clone())
            .unwrap_or_default()
    }

    /// Whether the person answered renames that the version does not keep yet.
    fn new_renames(&self) -> bool {
        let answered =
            matches!(&self.target, Some(Target::Pair { renames, .. }) if !renames.is_empty());
        answered && self.is_saved_migration()
    }

    /// The digest of the plan on screen.
    fn digest(&self) -> Option<String> {
        self.migration.as_ref().map(|m| m.digest.clone())
    }

    /// Keeps the edited scripts and the renames with the version.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.save_then(cx, |_| {});
    }

    /// Keeps the edited scripts with the version, and runs `then` when that worked.
    pub fn save_then(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut App) + 'static) {
        let Some(version) = self.version() else {
            return;
        };
        let open = self.session.read(cx).project.as_ref().map(|p| &p.path);
        if self.dirty && open != self.edits_of.as_ref() {
            self.failure = Some(EDITS_ELSEWHERE.to_string());
            cx.notify();
            return;
        }
        let scripts: Vec<MigrationScript> = (self.scripts.iter())
            .filter(|s| !s.generated)
            .cloned()
            .collect();
        let command = Command::SaveMigration {
            version,
            scripts: Some(scripts),
            renames: Some(self.renames()),
        };
        let this = cx.entity().downgrade();
        let saved = self.edits;
        self.session.update(cx, |session, cx| {
            session.send(command, cx, move |_, _, cx| {
                this.update(cx, |screen, cx| {
                    screen.dirty &= screen.edits != saved;
                    screen.renames_kept(version);
                    screen.notice = Some(format!("Saved with version {}.", version.0));
                    cx.notify();
                })
                .ok();
                cx.defer(then);
            });
        });
    }

    /// The version keeps the renames now, so the plan takes them from it.
    fn renames_kept(&mut self, version: VersionId) {
        if self.version() != Some(version) || !self.new_renames() {
            return;
        }
        if let Some(Target::Pair { renames, .. }) = &mut self.target {
            renames.clear();
        }
        self.shown = self.target.clone();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Export here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |screen, cx| {
                screen.export_to(path.to_string_lossy().into_owned(), cx);
            })
            .ok();
        })
        .detach();
    }

    /// Writes the files of the migration to a directory.
    pub fn export_to(&mut self, directory: String, cx: &mut Context<Self>) {
        let command = match (self.target.clone(), self.version()) {
            (Some(Target::Version(version)), _) => Command::ExportMigration {
                version,
                directory: directory.clone(),
            },
            (Some(Target::Pair { from, to, renames }), _) => Command::ExportPlan {
                from,
                to,
                renames,
                directory: directory.clone(),
            },
            (None, _) => return,
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send(command, cx, move |_, reply, cx| {
                let files = match reply {
                    Reply::Files(files) => files.len(),
                    _ => 0,
                };
                this.update(cx, |screen, cx| {
                    screen.notice = Some(format!("Wrote {files} files to {directory}."));
                    cx.notify();
                })
                .ok();
            });
        });
    }

    /// Runs the migration in a database that the app makes and removes.
    pub fn simulate(&mut self, cx: &mut Context<Self>) {
        let plan = self.digest();
        self.with_renames(cx, move |screen, cx| screen.simulate_with(None, plan, cx));
    }

    /// Keeps new renames with the version, then does `run`.
    fn with_renames(
        &mut self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if !self.new_renames() {
            run(self, cx);
            return;
        }
        let this = cx.entity().downgrade();
        self.save_then(cx, move |cx| {
            this.update(cx, run).ok();
        });
    }

    /// Simulates, and lets the scripts that the app did not write run when
    /// the person said so: `consent` names the ones they were shown.
    fn simulate_with(
        &mut self,
        consent: Option<Option<String>>,
        plan: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(version) = self.version() {
            let command = Command::SimulateMigration {
                version,
                run_scripts: consent.is_some(),
                scripts: consent.flatten(),
                plan,
            };
            self.start_run(RunKind::Simulate, command, cx);
        }
    }

    fn apply(&mut self, confirm: String, plan: Option<String>, cx: &mut Context<Self>) {
        self.with_renames(cx, move |screen, cx| {
            screen.apply_with(confirm, None, plan, cx);
        });
    }

    fn apply_with(
        &mut self,
        confirm: String,
        script_ran: Option<bool>,
        plan: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(version) = self.version() {
            let command = Command::ApplyMigration {
                version,
                confirm,
                script_ran,
                plan,
            };
            self.start_run(RunKind::Apply, command, cx);
        }
    }

    /// Applies again with what the person says of the script that started,
    /// to the database whose name they typed.
    fn answer_script(&mut self, ran: bool, cx: &mut Context<Self>) {
        let Run::Failed {
            question: Some(Question::ScriptRan(typed)),
            ..
        } = &self.run
        else {
            return;
        };
        let typed = typed.clone();
        if self.develop_connection(cx).as_ref() != Some(&typed) {
            self.run = Run::Failed {
                kind: RunKind::Apply,
                message: format!("{typed} is not connected now. Connect to {typed} to answer."),
                question: None,
                connection: Some(typed),
            };
            cx.notify();
            return;
        }
        self.apply_with(typed, Some(ran), self.digest(), cx);
    }

    /// Whether the connected database stopped in the version on screen.
    fn stopped_here(&self, cx: &App) -> bool {
        let (Some(name), Some(version)) = (self.develop_connection(cx), self.version()) else {
            return false;
        };
        (self.records.iter()).any(|r| r.connection == name && !r.done && r.to == version)
    }

    /// Asks the engine what differs before a stopped apply ends.
    fn ask_end(&mut self, cx: &mut Context<Self>) {
        let (Some(name), Some(version)) = (self.develop_connection(cx), self.version()) else {
            return;
        };
        self.end_with(version, name, String::new(), cx);
    }

    /// Ends the stopped apply of `version` in `name` when `confirm` is the
    /// name, or shows what differs.
    fn end_with(
        &mut self,
        version: VersionId,
        name: String,
        confirm: String,
        cx: &mut Context<Self>,
    ) {
        let command = Command::EndApply { version, confirm };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.try_send(command, cx, move |_, reply, cx| {
                this.update(cx, |screen, cx| screen.ended_apply(name, reply, cx))
                    .ok();
            });
        });
    }

    fn ended_apply(&mut self, name: String, reply: Result<Reply, Failure>, cx: &mut Context<Self>) {
        match reply {
            Ok(_) => {
                self.run = Run::Idle;
                self.notice = Some(format!(
                    "The apply in {name} ended. The database stays as it is."
                ));
            }
            Err(failure) => {
                let ask = failure.kind == FailureKind::Refused && failure.message.contains("Type ");
                self.run = Run::Failed {
                    kind: RunKind::Apply,
                    message: failure.message,
                    question: ask.then(|| Question::End(name.clone())),
                    connection: Some(name),
                };
            }
        }
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |screen, cx| screen.load_records(cx)).ok();
        });
        cx.notify();
    }

    fn end_dialog(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = self.version() else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
        let first = Cell::new(true);
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let look = *Look::global(cx);
            let input_ok = input.clone();
            let this = this.clone();
            let name = name.clone();
            dialog
                .title("End the apply")
                .w(look.grid(120))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(look.grid(2))
                        .child(div().text_sm().child(SharedString::from(format!(
                            "The app records {name} at version {} as it is now, and runs nothing. Type its name to go on.",
                            version.0
                        ))))
                        .child(
                            Input::new(&input)
                                .id("end-confirm")
                                .aria_label("Connection name"),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                        .child(
                            DialogAction::new()
                                .child(Button::new("end-ok").label("End it").danger()),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    let typed = input_ok.read(cx).value().trim().to_string();
                    if typed != name {
                        return false;
                    }
                    let name = name.clone();
                    this.update(cx, |screen, cx| screen.end_with(version, name, typed, cx))
                        .ok();
                    true
                })
        });
    }

    /// Drops a refusal about another connection than the one now.
    fn forget_other_connection(&mut self, cx: &mut Context<Self>) {
        let Run::Failed {
            connection: Some(of),
            ..
        } = &self.run
        else {
            return;
        };
        let now = match &self.session.read(cx).connection {
            ConnectionState::Connected { name, .. } | ConnectionState::Connecting { name } => {
                Some(name)
            }
            _ => None,
        };
        if now.is_some_and(|now| now != of) {
            self.run = Run::Idle;
            cx.notify();
        }
    }

    /// Stops the run between two steps or inside the one that runs.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Run::Running { cancel, .. } = &self.run {
            cancel.cancel();
        }
        cx.notify();
    }

    /// Whether an apply changes a database now.
    #[must_use]
    pub fn applying(&self) -> bool {
        matches!(
            self.run,
            Run::Running {
                kind: RunKind::Apply,
                ..
            }
        )
    }

    /// Stops a simulation at once, and an apply when the person says so.
    fn ask_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.applying() {
            self.stop(cx);
            return;
        }
        let this = cx.entity().downgrade();
        ask_during_apply(window, cx, "Stop the apply?", "Stop", move |cx| {
            this.update(cx, |screen, cx| screen.stop(cx)).ok();
        });
    }

    fn start_run(&mut self, kind: RunKind, command: Command, cx: &mut Context<Self>) {
        if matches!(self.run, Run::Running { .. }) {
            return;
        }
        let connection = match &command {
            Command::ApplyMigration { confirm, .. } => Some(confirm.clone()),
            _ => self.connected_name(cx),
        };
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let cancel = self.session.update(cx, |session, _| {
            session.running = Running::default();
            session.client().send_with(command, move |answer| {
                sender.send(answer).ok();
            })
        });
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let reply = loop {
                match receiver.try_recv() {
                    Ok(answer) => break answer,
                    Err(TryRecvError::Empty) => cx.background_executor().timer(TICK).await,
                    Err(TryRecvError::Disconnected) => {
                        break Err(Failure::new(FailureKind::Cancelled, "The app is closing."));
                    }
                }
                this.update(cx, |_, cx| cx.notify()).ok();
            };
            session.update(cx, |session, cx| session.refresh(cx));
            this.update(cx, |screen, cx| screen.ran((kind, connection), reply, cx))
                .ok();
        })
        .detach();
        self.run = Run::Running { kind, cancel };
        cx.notify();
    }

    fn ran(
        &mut self,
        (kind, connection): (RunKind, Option<String>),
        reply: Result<Reply, Failure>,
        cx: &mut Context<Self>,
    ) {
        self.run = match reply {
            Ok(Reply::Simulation(simulation)) => Run::Done { kind, simulation },
            Ok(_) => Run::Idle,
            Err(failure) => Run::Failed {
                kind,
                question: question_of(kind, &failure, connection.as_deref()),
                message: failure.message,
                connection,
            },
        };
        self.steps_scroll.scroll_to_bottom();
        self.open_waiting_step();
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |screen, cx| screen.load_records(cx)).ok();
        });
        cx.notify();
    }

    /// Opens the step that a run stopped at for the person.
    fn open_waiting_step(&mut self) {
        let Run::Done { simulation, .. } = &self.run else {
            return;
        };
        let waiting = (simulation.steps.iter()).find(|s| !s.passed && s.todo.is_some());
        let Some(name) = waiting.map(|s| s.name.clone()) else {
            return;
        };
        let Some(at) = self.names.iter().position(|n| *n == name) else {
            return;
        };
        if let Some(step @ Step::Other(_)) = self.steps.get(at).copied() {
            self.cursor = Some(at);
            self.editor_for = Some(step);
        }
    }

    /// The name of the connected database.
    fn connected_name(&self, cx: &App) -> Option<String> {
        match &self.session.read(cx).connection {
            ConnectionState::Connected { name, .. } => Some(name.clone()),
            _ => None,
        }
    }

    /// The connection that Apply would load the migration into.
    fn develop_connection(&self, cx: &App) -> Option<String> {
        match &self.session.read(cx).connection {
            ConnectionState::Connected {
                name,
                access: Access::Develop,
                ..
            } => Some(name.clone()),
            _ => None,
        }
    }

    fn apply_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.develop_connection(cx) else {
            return;
        };
        let (plan, losses) = (self.digest(), self.losses());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
        let first = Cell::new(true);
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let look = *Look::global(cx);
            let input_ok = input.clone();
            let this = this.clone();
            let name = name.clone();
            let plan = plan.clone();
            dialog
                .title("Apply the migration")
                .w(look.grid(120))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(look.grid(2))
                        .child(div().text_sm().child(SharedString::from(format!(
                            "This changes the database of {name}. Type its name to go on."
                        ))))
                        .children(losses_list(&losses, cx))
                        .child(
                            Input::new(&input)
                                .id("apply-confirm")
                                .aria_label("Connection name"),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                        .child(
                            DialogAction::new()
                                .child(Button::new("apply-ok").label("Apply").danger()),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    let typed = input_ok.read(cx).value().trim().to_string();
                    if typed != name {
                        return false;
                    }
                    let plan = plan.clone();
                    this.update(cx, |screen, cx| screen.apply(typed, plan, cx))
                        .ok();
                    true
                })
        });
    }

    /// What the plan on screen may lose, as "Price: Dropped".
    fn losses(&self) -> Vec<SharedString> {
        let risks = self.migration.iter().flat_map(|m| &m.risks);
        risks
            .filter(|risk| risk.level == RiskLevel::DataLoss)
            .map(|risk| {
                let object = &risk.object;
                let table = object.table.as_ref().map(|table| format!("{table}."));
                let table = table.unwrap_or_default();
                format!("{table}{}: {}", object.name, risk.title).into()
            })
            .collect()
    }

    /// A prompt for an MCP client about this migration.
    #[must_use]
    pub fn assistant_prompt(&self) -> String {
        let (from, to) = match &self.target {
            Some(Target::Version(id)) => {
                let parent = (self.versions.iter())
                    .find(|v| v.id == *id)
                    .and_then(|v| v.parent)
                    .map_or_else(|| "empty".to_string(), |p| p.0.to_string());
                (parent, id.0.to_string())
            }
            Some(Target::Pair { from, to, .. }) => (side_text(from), side_text(to)),
            None => ("head".to_string(), "draft".to_string()),
        };
        let renames = self.renames();
        let renames = if renames.is_empty() {
            String::new()
        } else {
            let list: Vec<String> = (renames.iter())
                .map(|r| format!("{} → {}", r.object.name, r.new_name))
                .collect();
            format!(" Treat these as renames: {}.", list.join(", "))
        };
        format!(
            "In the open oxabl-schema project, call plan_migration with from \"{from}\" and to \"{to}\".{renames} \
             Explain each risk and blocker in plain words, most serious first. Check every script: \
             the steps of the plan run in the order of its steps list: before scripts on the old schema, \
             during scripts after the pre-deploy section, after scripts last. Each must be safe to run twice. \
             Suggest fixes, and save scripts with save_migration only when I agree."
        )
    }

    fn copy_prompt(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.assistant_prompt()));
        self.notice = Some("Copied a prompt. Paste it into your assistant.".to_string());
        cx.notify();
    }

    fn step_by(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.is_empty() {
            return;
        }
        let last = self.steps.len() - 1;
        let next = self
            .cursor
            .map_or(0, |at| at.saturating_add_signed(delta).min(last));
        self.open_step(next, window, cx);
    }

    /// Moves the keyboard into the editor of the step in view.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_for.is_none()
            && let Some(at) = self.cursor
        {
            self.open_step(at, window, cx);
        }
        self.editor.focus_handle(cx).focus(window, cx);
    }

    fn toggle_done(&mut self, at: usize, cx: &mut Context<Self>) {
        if !self.done.remove(&at) && self.done.len() < DONE_MAX {
            self.done.insert(at);
        }
        cx.notify();
    }
}

/// The data that an apply may lose, for its question.
fn losses_list(losses: &[SharedString], cx: &App) -> Option<AnyElement> {
    let look = *Look::global(cx);
    if losses.is_empty() {
        return None;
    }
    let mut lines: Vec<SharedString> = losses.iter().take(LOSSES_MAX).cloned().collect();
    if losses.len() > LOSSES_MAX {
        lines.push(format!("and {} more", losses.len() - LOSSES_MAX).into());
    }
    let label = format!("Data loss: {}", lines.join(", "));
    let list = div()
        .id("apply-losses")
        .test_support()
        .role(Role::Alert)
        .aria_label(label)
        .flex()
        .flex_col()
        .items_start()
        .gap(look.grid(1))
        .text_sm()
        .child(risk_mark(RiskLevel::DataLoss, cx))
        .children(lines.into_iter().map(|line| div().child(line)));
    Some(list.into_any_element())
}

fn side_text(side: &VersionRef) -> String {
    match side {
        VersionRef::Draft => "draft".to_string(),
        VersionRef::Head => "head".to_string(),
        VersionRef::Empty => "empty".to_string(),
        VersionRef::Version(id) => id.0.to_string(),
        VersionRef::Tag(tag) => format!("tag:{tag}"),
        VersionRef::Database => "database".to_string(),
        VersionRef::File(path) => format!("file:{path}"),
    }
}

/// The steps in the order that the engine runs them.
fn steps(migration: &Migration) -> Vec<Step> {
    if migration.steps.is_empty() {
        return phased(migration);
    }
    (migration.steps.iter().enumerate())
        .map(|(at, step)| match &step.action {
            StepAction::Script { name } => (migration.scripts.iter())
                .position(|s| &s.name == name)
                .map_or(Step::Other(at), Step::Script),
            StepAction::Load { section } => (migration.sections.iter())
                .position(|s| s.kind == *section)
                .map_or(Step::Other(at), Step::Section),
            _ => Step::Other(at),
        })
        .collect()
}

/// The name of each step: the engine's, or a title for an older reply.
fn names(migration: &Migration, steps: &[Step]) -> Vec<String> {
    if migration.steps.len() == steps.len() {
        return migration.steps.iter().map(|s| s.name.clone()).collect();
    }
    (steps.iter())
        .map(|step| match step {
            Step::Script(i) => (migration.scripts.get(*i))
                .map(|s| format!("Run {}", s.name))
                .unwrap_or_default(),
            Step::Section(i) => (migration.sections.get(*i))
                .map(|s| section_title(s.kind).to_string())
                .unwrap_or_default(),
            Step::Other(_) => String::new(),
        })
        .collect()
}

/// The steps of a migration that an older app saved without its list.
fn phased(migration: &Migration) -> Vec<Step> {
    let scripts = |phase| {
        (migration.scripts.iter().enumerate())
            .filter(move |(_, s)| s.phase == phase)
            .map(|(i, _)| Step::Script(i))
    };
    scripts(ScriptPhase::Before)
        .chain((0..migration.sections.len()).map(Step::Section))
        .chain(scripts(ScriptPhase::During))
        .chain(scripts(ScriptPhase::After))
        .collect()
}

/// A tooltip that shows a whole text that its row may cut.
fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn section_title(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::PreDeploy => "Before deploy",
        SectionKind::Trigger => "Triggers",
        SectionKind::PostDeploy => "After deploy",
        SectionKind::Offline => "Offline",
    }
}

/// A mark of a risk level: an icon and a word, so it reads without color.
pub fn risk_mark(level: RiskLevel, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let (icon, word, color) = match level {
        RiskLevel::Safe => (IconName::CircleCheck, "Safe", look.c(|p| p.added)),
        RiskLevel::Caution => (IconName::TriangleAlert, "Caution", look.c(|p| p.changed)),
        RiskLevel::DataLoss => (IconName::CircleX, "Data loss", look.c(|p| p.removed)),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(look.grid(1))
        .px(look.grid(1))
        .rounded(look.grid(1))
        .border_1()
        .border_color(color)
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(color)
        .child(gpui_kit::component::Icon::new(icon).size(look.grid(3)))
        .child(word)
}

fn tag(text: &'static str, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex_none()
        .px(look.grid(1))
        .rounded(look.grid(1))
        .bg(look.c(|p| p.hover))
        .text_xs()
        .text_color(look.c(|p| p.text_muted))
        .child(text)
}

impl MigrationScreen {
    /// The two sides of the migration on screen, and its renames.
    fn sides(&self) -> (VersionRef, VersionRef, Vec<RenameHint>) {
        match &self.target {
            Some(Target::Pair { from, to, renames }) => (from.clone(), to.clone(), renames.clone()),
            Some(Target::Version(id)) => {
                let parent = (self.versions.iter())
                    .find(|v| v.id == *id)
                    .and_then(|v| v.parent)
                    .map_or(VersionRef::Empty, VersionRef::Version);
                (parent, VersionRef::Version(*id), Vec::new())
            }
            None => (VersionRef::Head, VersionRef::Draft, Vec::new()),
        }
    }

    fn pick_handlers(&self, cx: &mut Context<Self>) -> (OnPick, OnPick) {
        let (from, to, renames) = self.sides();
        let this = cx.entity().downgrade();
        let pick_from: OnPick = {
            let (this, renames) = (this.clone(), renames.clone());
            Rc::new(move |side, window, cx| {
                let target = Target::Pair {
                    from: side,
                    to: to.clone(),
                    renames: renames.clone(),
                };
                pick(&this, target, window, cx);
            })
        };
        let pick_to: OnPick = Rc::new(move |side, window, cx| {
            let target = Target::Pair {
                from: from.clone(),
                to: side,
                renames: renames.clone(),
            };
            pick(&this, target, window, cx);
        });
        (pick_from, pick_to)
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let (from, to, _) = self.sides();
        let (pick_from, pick_to) = self.pick_handlers(cx);
        div()
            .id("migration-header")
            .test_support()
            .role(Role::Toolbar)
            .aria_label("Migration")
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
                "migration-from",
                "From",
                &from,
                &self.versions,
                pick_from,
            ))
            .child(caption("To", cx))
            .child(version_pick::picker(
                "migration-to",
                "To",
                &to,
                &self.versions,
                pick_to,
            ))
            .child(div().flex_1())
            .child(self.actions(cx))
    }

    fn keep_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let ready = self.migration.is_some() && !self.loading;
        let saved = self.version().is_some();
        div()
            .flex()
            .items_center()
            .gap(look.grid(1))
            .child(
                Button::new("migration-ask")
                    .ghost()
                    .small()
                    .icon(IconName::Bot)
                    .label("Ask your assistant")
                    .tooltip("Copy a prompt for your MCP client")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_prompt(cx))),
            )
            .child(
                Button::new("migration-save")
                    .ghost()
                    .small()
                    .label("Save")
                    .tooltip(if saved {
                        "Keep the scripts and renames with the version"
                    } else {
                        "Commit first, then pick the version"
                    })
                    .disabled(!ready || !saved || !(self.dirty || self.new_renames()))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
    }

    fn actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let ready = self.migration.is_some() && !self.loading;
        let runs = ready
            && self.is_saved_migration()
            && !self.dirty
            && !matches!(self.run, Run::Running { .. });
        let develop = self.develop_connection(cx).is_some();
        let blocked = self
            .migration
            .as_ref()
            .is_some_and(|m| !m.blockers.is_empty());
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(1))
            .child(self.keep_actions(cx))
            .child(
                Button::new("migration-export")
                    .ghost()
                    .small()
                    .icon(Icons::Download)
                    .label("Export")
                    .tooltip(if self.dirty {
                        "Save first"
                    } else {
                        "Write the files to a folder"
                    })
                    .disabled(!ready || self.dirty)
                    .on_click(cx.listener(|this, _, w, cx| this.export(w, cx))),
            )
            .child(
                Button::new("migration-simulate")
                    .ghost()
                    .small()
                    .icon(IconName::Play)
                    .label("Simulate")
                    .tooltip("Run it in a scratch database")
                    .disabled(!runs || blocked)
                    .on_click(cx.listener(|this, _, _, cx| this.simulate(cx))),
            )
            .child(
                Button::new("migration-apply")
                    .small()
                    .danger()
                    .label("Apply")
                    .tooltip(if develop {
                        "Load it into the connected database"
                    } else {
                        "Connect to a database for development first"
                    })
                    .disabled(!runs || blocked || !develop)
                    .on_click(cx.listener(|this, _, w, cx| this.apply_dialog(w, cx))),
            )
    }
}

impl MigrationScreen {
    fn blockers(&self, cx: &App) -> Option<AnyElement> {
        let look = *Look::global(cx);
        let migration = self.migration.as_ref()?;
        if migration.blockers.is_empty() {
            return None;
        }
        let list = div()
            .id("migration-blockers")
            .test_support()
            .role(Role::Alert)
            .aria_label("Blockers")
            .flex_none()
            .m(look.grid(3))
            .p(look.grid(3))
            .rounded(look.grid(1))
            .border_1()
            .border_color(look.c(|p| p.removed))
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(look.grid(2))
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(look.c(|p| p.removed))
                    .child(gpui_kit::component::Icon::new(IconName::CircleX).size(look.grid(4)))
                    .child("A .df file cannot make these changes"),
            )
            .children(
                migration
                    .blockers
                    .iter()
                    .map(|text| div().text_sm().child(SharedString::from(text.clone()))),
            );
        Some(list.into_any_element())
    }

    fn risks(&self, cx: &App) -> Option<AnyElement> {
        let look = *Look::global(cx);
        let migration = self.migration.as_ref()?;
        if migration.risks.is_empty() {
            return None;
        }
        let mut risks: Vec<&Risk> = migration.risks.iter().collect();
        risks.sort_by_key(|risk| std::cmp::Reverse(risk.level));
        let list = div()
            .id("migration-risks")
            .test_support()
            .role(Role::List)
            .aria_label("Risks")
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .child(caption("Risks", cx))
            .children(
                risks
                    .into_iter()
                    .enumerate()
                    .map(|(at, risk)| risk_row(at, risk, cx)),
            );
        Some(list.into_any_element())
    }
}

fn risk_row(at: usize, risk: &Risk, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let level = match risk.level {
        RiskLevel::Safe => "safe",
        RiskLevel::Caution => "caution",
        RiskLevel::DataLoss => "data loss",
    };
    let label = format!(
        "{} {}: {}, {level}, {}{}",
        risk.code,
        risk.object.name,
        risk.title,
        if risk.online { "online" } else { "offline" },
        if risk.recompile { ", recompile" } else { "" }
    );
    div()
        .id(ElementId::NamedInteger("risk".into(), at as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(label))
        .tooltip(tip(format!("{}: {}", risk.object.name, risk.title)))
        .py(look.grid(1))
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .text_sm()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(look.grid(2))
                .child(risk_mark(risk.level, cx))
                .child(tag(if risk.online { "Online" } else { "Offline" }, cx))
                .when(risk.recompile, |this| this.child(tag("Recompile", cx)))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(look.c(|p| p.text_faint))
                        .child(SharedString::from(risk.code.clone())),
                ),
        )
        .child(SharedString::from(format!(
            "{}: {}",
            risk.object.name, risk.title
        )))
}

impl MigrationScreen {
    /// The title of a step and its tags.
    fn step_words(&self, at: usize, step: Step) -> (String, Vec<&'static str>) {
        let name = self.names.get(at).cloned().unwrap_or_default();
        match step {
            Step::Script(i) => {
                let script = &self.scripts[i];
                let state = if script.generated {
                    "Generated"
                } else {
                    "Edited"
                };
                (name, vec!["Online", state])
            }
            Step::Section(i) => {
                let kind = (self.migration.as_ref())
                    .and_then(|m| m.sections.get(i))
                    .map_or(SectionKind::Offline, |s| s.kind);
                let when = if kind == SectionKind::Offline {
                    "Offline"
                } else {
                    "Online"
                };
                (name, vec![when])
            }
            Step::Other(at) => {
                let step = self.migration.as_ref().and_then(|m| m.steps.get(at));
                let tag = match step.map(|s| &s.action) {
                    Some(StepAction::ActivateIndex { .. }) => "Index build",
                    Some(StepAction::Move { .. }) => "Area move",
                    Some(StepAction::ForPerson { .. }) => "For you",
                    _ => "Step",
                };
                (name, vec![tag])
            }
        }
    }

    fn step_row(&self, at: usize, step: Step, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let (title, tags) = self.step_words(at, step);
        let done = self.done.contains(&at);
        let selected = self.cursor == Some(at);
        let label = format!("Step {}: {title}, {}", at + 1, tags.join(", "));
        div()
            .id(ElementId::NamedInteger("step".into(), at as u64))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(label))
            .aria_selected(selected)
            .tooltip(tip(title.clone()))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .px(look.grid(2))
            .h(look.grid(8))
            .rounded(look.grid(1))
            .cursor_pointer()
            .when(selected, |this| this.bg(look.c(|p| p.selection)))
            .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.open_step(at, w, cx);
                w.focus(&this.focus, cx);
            }))
            .child(
                Checkbox::new(ElementId::NamedInteger("step-done".into(), at as u64))
                    .checked(done)
                    .accessibility_label(SharedString::from(format!("Step {} done", at + 1)))
                    .on_click(cx.listener(move |this, _: &bool, _, cx| this.toggle_done(at, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .w(look.grid(5))
                    .text_xs()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(format!("{}", at + 1))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .when(done, |this| {
                        this.text_color(look.c(|p| p.text_muted)).line_through()
                    })
                    .child(SharedString::from(title.clone())),
            )
            .children(tags.into_iter().map(|t| tag(t, cx)))
            .into_any_element()
    }

    fn checklist(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        if let Some(failure) = &self.failure {
            return quiet(failure.clone(), cx).into_any_element();
        }
        if self.migration.is_none() {
            let text = if self.loading {
                "Planning…"
            } else {
                "Pick what to migrate from and to."
            };
            return quiet(text, cx).into_any_element();
        }
        let rows: Vec<AnyElement> = (self.steps.iter().copied().enumerate())
            .map(|(at, step)| self.step_row(at, step, cx))
            .collect();
        let empty = rows.is_empty();
        div()
            .id("migration-steps-panel")
            .test_support()
            .track_scroll(&self.steps_scroll)
            .size_full()
            .overflow_y_scroll()
            .p(look.grid(3))
            .flex()
            .flex_col()
            .gap(look.grid(3))
            .children(self.risks(cx))
            .child(
                div()
                    .id("migration-steps")
                    .test_support()
                    .key_context(LIST)
                    .track_focus(&self.focus)
                    .role(Role::List)
                    .aria_label("Steps")
                    .on_action(cx.listener(|this, _: &CellUp, w, cx| this.step_by(-1, w, cx)))
                    .on_action(cx.listener(|this, _: &CellDown, w, cx| this.step_by(1, w, cx)))
                    .on_action(cx.listener(|this, _: &CellFirst, w, cx| this.open_step(0, w, cx)))
                    .on_action(cx.listener(|this, _: &CellLast, w, cx| {
                        let last = this.steps.len().saturating_sub(1);
                        this.open_step(last, w, cx);
                    }))
                    .on_action(cx.listener(|this, _: &CellToggle, _, cx| {
                        if let Some(at) = this.cursor {
                            this.toggle_done(at, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &CellEdit, w, cx| this.focus_editor(w, cx)))
                    .flex()
                    .flex_col()
                    .gap(look.grid(1))
                    .child(caption("Steps", cx))
                    .when(empty, |this| {
                        this.child(quiet("Nothing to do. The two schemas are the same.", cx))
                    })
                    .children(rows),
            )
            .children(self.run_view(cx))
            .children(run_panel::databases(&self.records, now_ms(), cx))
            .into_any_element()
    }

    fn run_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = *Look::global(cx);
        let body = match &self.run {
            Run::Idle => return None,
            Run::Running { kind, .. } => {
                let running = self.session.read(cx).running.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(2))
                    .child(run_panel::running(*kind, &running, cx))
                    .child(
                        div().flex().child(
                            Button::new("run-stop")
                                .small()
                                .outline()
                                .label("Stop")
                                .tooltip("Stop the run, in the middle of its step")
                                .on_click(cx.listener(|this, _, w, cx| this.ask_stop(w, cx))),
                        ),
                    )
                    .into_any_element()
            }
            Run::Done { kind, simulation } => div()
                .flex()
                .flex_col()
                .gap(look.grid(2))
                .child(run_panel::ended(*kind, simulation, self.did_it(cx), cx))
                .children(self.end_button(cx))
                .into_any_element(),
            Run::Failed {
                kind,
                message,
                question,
                ..
            } => div()
                .flex()
                .flex_col()
                .gap(look.grid(2))
                .child(run_panel::refused(*kind, message, cx))
                .children(question.clone().map(|q| answers(q, cx)))
                .children(self.end_button(cx).filter(|_| question.is_none()))
                .into_any_element(),
        };
        let title = match &self.run {
            Run::Running { kind, .. } | Run::Done { kind, .. } | Run::Failed { kind, .. } => *kind,
            Run::Idle => RunKind::Simulate,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .child(caption(
                    match title {
                        RunKind::Simulate => "Test run",
                        RunKind::Apply => "Apply",
                    },
                    cx,
                ))
                .child(body)
                .into_any_element(),
        )
    }

    /// "End it" for a stopped apply that cannot go on.
    fn end_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.stopped_here(cx) {
            return None;
        }
        let button = Button::new("apply-end")
            .small()
            .outline()
            .label("End it as it is")
            .tooltip("Show what differs, then record the database as it is")
            .on_click(cx.listener(|this, _, _, cx| this.ask_end(cx)));
        Some(div().flex().child(button).into_any_element())
    }

    /// What "I did it" does: Apply again, so that the app checks the step and
    /// goes on. `None` when Apply cannot run now.
    fn did_it(&self, cx: &mut Context<Self>) -> Option<step_detail::OnDone> {
        let ready = self.develop_connection(cx).is_some() && self.is_saved_migration();
        let this = cx.entity().downgrade();
        let on_done: step_detail::OnDone = Rc::new(move |window, cx| {
            this.update(cx, |screen, cx| screen.apply_dialog(window, cx))
                .ok();
        });
        ready.then_some(on_done)
    }

    /// The detail of an index build, an area move or a step for the person.
    fn other_view(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(step) = self.migration.as_ref().and_then(|m| m.steps.get(at)) else {
            return quiet("Pick a step to read it.", cx).into_any_element();
        };
        let waiting = match &self.run {
            Run::Done { simulation, .. } => (simulation.steps.iter())
                .find(|s| !s.passed && s.name == step.name)
                .and_then(|s| s.todo.clone()),
            _ => None,
        };
        let on_done = self.did_it(cx);
        step_detail::view(step, waiting, on_done, cx)
    }

    fn editor_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let Some(step) = self.editor_for else {
            return quiet("Pick a step to read it.", cx).into_any_element();
        };
        let title = (self.cursor.and_then(|at| self.names.get(at)))
            .cloned()
            .unwrap_or_default();
        let readonly = match step {
            Step::Other(at) => return self.other_view(at, cx),
            Step::Script(_) => false,
            Step::Section(_) => true,
        };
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
                    .child(
                        div()
                            .id("step-title")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(SharedString::from(title.clone()))
                            .flex_1()
                            .min_w_0()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(SharedString::from(title)),
                    )
                    .when(readonly, |this| this.child(tag("Read only", cx))),
            )
            .child(
                div().flex_1().min_h_0().p(look.grid(2)).child(
                    Editor::new(&self.editor)
                        .aria_label(if readonly {
                            "Text of the section"
                        } else {
                            "Text of the script"
                        })
                        .readonly(readonly)
                        .h_full()
                        .bordered(false),
                ),
            )
            .into_any_element()
    }
}

impl Render for MigrationScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let scale = f32::from(look.scale) / 100.0;
        let narrow = window.viewport_size().width < px(NARROW_PX * scale);
        let checklist = self.checklist(cx);
        let editor = self.editor_view(cx);
        div()
            .id("migration")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .children(self.notice.clone().map(|text| {
                div()
                    .id("migration-notice")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(text.clone()))
                    .px(look.grid(4))
                    .py(look.grid(2))
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(text))
            }))
            .children(self.blockers(cx))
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
                            .when(!narrow, |this| this.w(look.grid(110)).h_full().border_r_1())
                            .border_color(look.c(|p| p.border))
                            .bg(look.c(|p| p.surface))
                            .child(checklist),
                    )
                    .child(div().flex_1().min_w_0().min_h_0().child(editor)),
            )
    }
}

/// What a stop in the middle of an apply leaves.
pub const STOP_LEAVES: &str = "OpenEdge stops in the middle of the step. A load may stay in part in the database, and a database that proutil was working on is repaired when it opens next. Apply again to go on.";

/// Asks before something ends an apply; `then` runs when the person agrees.
pub fn ask_during_apply<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    title: &'static str,
    action: &'static str,
    then: impl Fn(&mut App) + 'static,
) {
    let then = std::rc::Rc::new(then);
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let then = then.clone();
        dialog
            .title(title)
            .w(look.grid(120))
            .child(
                div()
                    .id("apply-stop-text")
                    .test_support()
                    .aria_label(STOP_LEAVES)
                    .text_sm()
                    .child(STOP_LEAVES),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|b| b.label("Keep running").ghost()))
                    .child(
                        DialogAction::new().child(Button::new("apply-stop").label(action).danger()),
                    ),
            )
            .on_ok(move |_, _, cx| {
                then(cx);
                true
            })
    });
}

/// Shows the migration to `target` on the screen, after the question when that loses edited
/// scripts.
fn pick(screen: &WeakEntity<MigrationScreen>, target: Target, window: &mut Window, cx: &mut App) {
    let Some(screen) = screen.upgrade() else {
        return;
    };
    let shown = screen.read(cx);
    if !shown.dirty || shown.target.as_ref() == Some(&target) {
        screen.update(cx, |s, cx| s.set_target(target, cx));
        return;
    }
    let words = ("Leave the scripts not saved?", "Stay", "Leave");
    let to = screen.clone();
    ask_scripts_unsaved(window, cx, screen, words, move |_, cx| {
        let target = target.clone();
        to.update(cx, |s, cx| s.set_target(target, cx));
    });
}

/// Asks before edited scripts that are not saved are lost. **Save** keeps them
/// with the version first, **Leave** lets them go; `then` runs after either.
/// The words are the title, the way to stay, and the way to leave.
pub fn ask_scripts_unsaved(
    window: &mut Window,
    cx: &mut App,
    screen: Entity<MigrationScreen>,
    words: (&'static str, &'static str, &'static str),
    then: impl Fn(&mut Window, &mut App) + 'static,
) {
    let (title, keep, leave) = words;
    let then = Rc::new(then);
    let handle = window.window_handle();
    let saveable = screen.read(cx).saveable();
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (after_save, after_leave) = (then.clone(), then.clone());
        let (to_save, to_forget) = (screen.clone(), screen.clone());
        let save = Button::new("scripts-save")
            .label("Save")
            .primary()
            .on_click(move |_, window, cx| {
                let then = after_save.clone();
                to_save.update(cx, |screen, cx| {
                    screen.save_then(cx, move |cx| {
                        handle.update(cx, |_, window, cx| then(window, cx)).ok();
                    });
                });
                window.close_dialog(cx);
            });
        dialog
            .title(title)
            .w(look.grid(120))
            .child(
                div()
                    .id("scripts-unsaved-text")
                    .test_support()
                    .aria_label(SCRIPTS_UNSAVED)
                    .text_sm()
                    .child(SCRIPTS_UNSAVED),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(move |b| b.label(keep).ghost()))
                    .children(saveable.then_some(save))
                    .child(
                        DialogAction::new()
                            .child(Button::new("scripts-leave").label(leave).danger()),
                    ),
            )
            .on_ok(move |_, window, cx| {
                to_forget.update(cx, |screen, cx| screen.forget_edits(cx));
                after_leave(window, cx);
                true
            })
    });
}

/// What the screen says when another project opened over edited scripts.
const EDITS_LEFT: &str = "Another project opened. The scripts that you edited were not saved.";

/// Why the screen does not save edited scripts into the project that is open now.
const EDITS_ELSEWHERE: &str = "These scripts belong to another project. They were not saved.";

/// What the question about edited scripts says.
const SCRIPTS_UNSAVED: &str =
    "The scripts that you edited are not saved. Save them with the version, or lose them.";

/// The question that a refusal asks a person, if it asks one. `typed` is
/// the name that the person typed to apply.
fn question_of(kind: RunKind, failure: &Failure, typed: Option<&str>) -> Option<Question> {
    if failure.kind != FailureKind::Refused {
        return None;
    }
    match (kind, typed) {
        (RunKind::Simulate, _) if failure.message.starts_with(ASK_RUN_SCRIPTS) => {
            Some(Question::RunScripts(failure.consent.clone()))
        }
        (RunKind::Apply, Some(typed)) if failure.message.contains(ASK_SCRIPT_RAN) => {
            Some(Question::ScriptRan(typed.to_string()))
        }
        _ => None,
    }
}

/// The buttons that answer a question of a refused run.
fn answers(question: Question, cx: &mut Context<MigrationScreen>) -> AnyElement {
    let look = *Look::global(cx);
    let row = div().flex().gap(look.grid(2));
    match question {
        Question::RunScripts(consent) => row
            .child(
                Button::new("run-scripts")
                    .small()
                    .danger()
                    .label("Run the scripts")
                    .tooltip("They run as programs on this computer")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let plan = this.digest();
                        this.simulate_with(Some(consent.clone()), plan, cx);
                    })),
            )
            .into_any_element(),
        Question::End(name) => row
            .child(
                Button::new("end-type")
                    .small()
                    .danger()
                    .label("End it")
                    .tooltip("Type the name of the connection to end it")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.end_dialog(name.clone(), window, cx);
                    })),
            )
            .into_any_element(),
        Question::ScriptRan(_) => row
            .child(
                Button::new("run-it-ran")
                    .small()
                    .outline()
                    .label("It ran")
                    .tooltip("Go on after the script")
                    .on_click(cx.listener(|this, _, _, cx| this.answer_script(true, cx))),
            )
            .child(
                Button::new("run-again")
                    .small()
                    .outline()
                    .label("Run it again")
                    .tooltip("Run the script once more, then go on")
                    .on_click(cx.listener(|this, _, _, cx| this.answer_script(false, cx))),
            )
            .into_any_element(),
    }
}
