//! The bridge from the engine's [`Client`] to the window.
//!
//! Every command runs off the window's thread; its reply comes back as an
//! update of the [`Session`] entity.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use oxabl_schema_api::{
    Command, Connection, ConnectionState, Edit, Event, Failure, FailureKind, ImportMode,
    ObjectKind, ObjectName, Project, RenameHint, Reply, SchemaSummary, SearchMatch, SimulationStep,
    TableView, VersionId, VersionRef,
};
use oxabl_schema_engine::Client;
use oxabl_schema_link::Cancel;

use crate::mcp::Mcp;

/// How often the session looks for changes that another client made.
const EVENT_POLL: Duration = Duration::from_millis(250);
/// The most tables that the palette offers as recent.
pub const RECENT_TABLES_MAX: usize = 8;
/// After this long, a command shows that it works and can be stopped.
pub const SLOW: Duration = Duration::from_millis(300);

/// When the session tells the screens that a command answered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Notify {
    Always,
    /// Only when the wait was long enough to show.
    WhenSlow,
}

/// The most commands that `stop` reaches at once.
const RUNNING_MAX: usize = 64;
/// How often a command that runs is asked for its reply. Waiting on a timer
/// holds no thread, so a slow command blocks nothing.
const REPLY_POLL: Duration = Duration::from_millis(10);
/// The most events that one poll reads.
const EVENTS_PER_POLL: usize = 64;
/// The most ended steps of a run that the session keeps.
const RUN_STEPS_MAX: usize = 1_000;

/// The steps of a simulation or an apply, as the engine tells them while it runs.
#[derive(Debug, Clone, Default)]
pub struct Running {
    /// The step that runs now, its version, and when it started.
    pub current: Option<(String, Option<VersionId>, Instant)>,
    pub ended: Vec<SimulationStep>,
}

/// The table or sequence in view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selected {
    Table(String),
    Sequence(String),
}

impl Selected {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Selected::Table(name) | Selected::Sequence(name) => name,
        }
    }

    #[must_use]
    pub fn object(&self) -> ObjectName {
        match self {
            Selected::Table(name) => ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: name.clone(),
            },
            Selected::Sequence(name) => ObjectName {
                kind: ObjectKind::Sequence,
                table: None,
                name: name.clone(),
            },
        }
    }
}

/// A place that a screen asks the shell to open.
#[derive(Debug, Clone, PartialEq)]
pub enum Show {
    /// The Changes screen with this pair.
    Compare { from: VersionRef, to: VersionRef },
    /// The Migration screen with the plan of this pair.
    Plan {
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
    },
    /// The Migration screen with the migration that leads to this version.
    Migration(VersionId),
}

/// The plain sentence of a failure, and what the runtime printed, if anything.
#[must_use]
pub fn failure_parts(message: &str) -> (&str, Option<&str>) {
    match message.split_once("\n\n") {
        Some((summary, details)) if !details.trim().is_empty() => (summary.trim(), Some(details)),
        Some((summary, _)) => (summary.trim(), None),
        None => (message.trim(), None),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Failed(Failure),
    /// A step after the connect failed, such as reading the schema; the
    /// command may work when it runs again.
    FailedRetry(Failure, Command),
    Opened,
    Closed,
    Changed,
    Committed(VersionId),
    /// A new project from `df` would replace the project file at `path`.
    Exists {
        path: String,
        df: String,
    },
    /// An import of `path` would remove objects, which `message` names.
    Removes {
        path: String,
        message: String,
    },
    Show(Show),
    /// Text for a screen reader, such as the result of a search.
    Announce(String),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Done = Box<dyn FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>)>;

/// What runs when the answer to a command comes.
struct Waiting {
    notify: Notify,
    done: Done,
}

/// The answers that came, in the order in which the engine gave them.
type Answers = Arc<Mutex<VecDeque<(u64, Result<Reply, Failure>)>>>;

pub struct Session {
    client: Client,
    answers: Answers,
    waiting: HashMap<u64, Waiting>,
    next_answer: u64,
    pub project: Option<Project>,
    pub summary: Option<Rc<SchemaSummary>>,
    pub table: Option<Rc<TableView>>,
    pub selected: Option<Selected>,
    pub connection: ConnectionState,
    /// The connection that worked last, so that a failure of it reads as lost.
    pub last_connected: Option<String>,
    /// The name and the failure of the last connect that failed, also when
    /// the connection before it stayed.
    pub last_failure: Option<(String, String)>,
    /// The address of the MCP server, when it runs.
    pub mcp_url: Option<String>,
    /// The MCP server of the window.
    pub mcp: Entity<Mcp>,
    /// The tables that the person opened last, newest first.
    pub recent_tables: Vec<String>,
    /// The saved connections, as the engine read them last.
    pub connections: Vec<Connection>,
    /// The steps of the simulation or apply that runs or ran last.
    pub running: Running,
    busy: u32,
    busy_since: Option<Instant>,
    /// The commands that run, with what stops each.
    in_flight: Vec<(u64, Cancel)>,
    next_request: u64,
    /// Counts the summaries asked for.
    summaries_asked: u64,
    /// A summary asked for before this one does not know the object now selected.
    selected_since: u64,
    /// Whether the person stopped the commands that run now.
    stopped: bool,
    events: Option<Receiver<Event>>,
    /// The newest revision that the engine told of and that the window has not looked at yet.
    heard: Option<u64>,
    /// The repair that the window told of last, with the project that it was made in.
    repair_told: Option<(String, String)>,
    _poll: Option<Task<()>>,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn new(client: Client, cx: &mut Context<Self>) -> Session {
        let events = Some(client.events());
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVENT_POLL).await;
                let alive = this.update(cx, |this, cx| this.poll_events(cx)).is_ok();
                if !alive {
                    break;
                }
            }
        });
        let mcp = cx.new(|_| Mcp::new(client.clone()));
        cx.observe(&mcp, |this: &mut Session, mcp, cx| {
            this.mcp_url = mcp.read(cx).url.clone();
            cx.notify();
        })
        .detach();
        Session {
            client,
            answers: Answers::default(),
            waiting: HashMap::new(),
            next_answer: 0,
            project: None,
            summary: None,
            table: None,
            selected: None,
            connection: ConnectionState::Disconnected,
            last_connected: None,
            last_failure: None,
            mcp_url: None,
            mcp,
            connections: Vec::new(),
            recent_tables: Vec::new(),
            running: Running::default(),
            busy: 0,
            busy_since: None,
            in_flight: Vec::new(),
            next_request: 0,
            summaries_asked: 0,
            selected_since: 0,
            stopped: false,
            events,
            heard: None,
            repair_told: None,
            _poll: Some(poll),
        }
    }

    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy > 0
    }

    fn busy_start(&mut self, cx: &mut Context<Self>) {
        if self.busy == 0 {
            self.busy_since = Some(Instant::now());
            self.stopped = false;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SLOW).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
        self.busy = self.busy.saturating_add(1);
    }

    fn busy_end(&mut self) {
        self.busy = self.busy.saturating_sub(1);
        if self.busy == 0 {
            self.busy_since = None;
        }
    }

    /// Whether the connection failed after it worked.
    #[must_use]
    pub fn is_lost(&self) -> bool {
        matches!(&self.connection, ConnectionState::Failed { name, .. }
            if self.last_connected.as_deref() == Some(name.as_str()))
    }

    fn set_connection(&mut self, state: ConnectionState) {
        if let ConnectionState::Connected { name, .. } = &state {
            self.last_connected = Some(name.clone());
        }
        self.connection = state;
    }

    /// Connects to the saved connection `name`. A failure becomes an event.
    pub fn connect(&mut self, name: String, cx: &mut Context<Self>) {
        let command = Command::Connect { name: name.clone() };
        self.send_cancellable(command, cx, move |this, result, cx| {
            this.connected(&name, result.as_ref().err());
            this.load_connections(cx);
            match result {
                Err(failure) if failure.kind != FailureKind::Cancelled => {
                    cx.emit(SessionEvent::Failed(failure));
                }
                _ => {}
            }
        });
    }

    /// Keeps the failure of a connect to `name`, or forgets it when it worked.
    pub fn connected(&mut self, name: &str, failure: Option<&Failure>) {
        match failure {
            Some(failure) if failure.kind != FailureKind::Cancelled => {
                self.last_failure = Some((name.to_string(), failure.message.clone()));
            }
            Some(_) => {}
            None => self.last_failure = None,
        }
    }

    /// Connects again to the connection that failed.
    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let ConnectionState::Failed { name, .. } = &self.connection {
            let name = name.clone();
            self.connect(name, cx);
        }
    }

    /// Sends a command that may fail for a while, such as a read of the
    /// database. A failure becomes an event that offers to run it again.
    pub fn send_retry<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Reply, &mut Context<Session>) + 'static,
    {
        let again = command.clone();
        self.try_send_stoppable(command, cx, move |this, result, cx| match result {
            Ok(reply) => done(this, reply, cx),
            Err(failure) if failure.kind == FailureKind::Cancelled => {}
            Err(failure) if failure.kind == FailureKind::Database => {
                cx.emit(SessionEvent::FailedRetry(failure, again));
            }
            Err(failure) => cx.emit(SessionEvent::Failed(failure)),
        });
    }

    /// Sends a command. `done` runs with the reply; a failure becomes an event.
    pub fn send<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Reply, &mut Context<Session>) + 'static,
    {
        self.send_as(command, Notify::Always, cx, done);
    }

    /// Sends a command whose answer changes nothing that the session holds, such as a search.
    /// The screens hear of it only when the wait was long enough to show.
    fn send_read<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Reply, &mut Context<Session>) + 'static,
    {
        self.send_as(command, Notify::WhenSlow, cx, done);
    }

    fn send_as<F>(&mut self, command: Command, notify: Notify, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Reply, &mut Context<Session>) + 'static,
    {
        self.send_stoppable(command, notify, cx, move |this, result, cx| match result {
            Ok(reply) => done(this, reply, cx),
            Err(failure) if failure.kind == FailureKind::Cancelled && this.stopped => {}
            Err(failure) => cx.emit(SessionEvent::Failed(failure)),
        });
    }

    /// Sends a command that Stop ends, as far as it can stop. `done` gets the reply or the failure.
    fn send_stoppable<F>(
        &mut self,
        command: Command,
        notify: Notify,
        cx: &mut Context<Self>,
        done: F,
    ) where
        F: FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>) + 'static,
    {
        self.next_request = self.next_request.wrapping_add(1);
        let id = self.next_request;
        let cancel = self.send_with(command, notify, cx, move |this, result, cx| {
            this.in_flight.retain(|(running, _)| *running != id);
            done(this, result, cx);
        });
        if self.in_flight.len() < RUNNING_MAX {
            self.in_flight.push((id, cancel));
        }
    }

    /// As [`Session::try_send`], for a read that Stop ends: a comparison, a plan, an import.
    pub fn try_send_stoppable<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>) + 'static,
    {
        self.send_stoppable(command, Notify::Always, cx, done);
    }

    /// Stops every command that runs, as far as each can stop.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.stopped = true;
        for (_, cancel) in self.in_flight.drain(..) {
            cancel.cancel();
        }
        self.announce("Stopped.", cx);
        cx.notify();
    }

    /// How long the session has been waiting for an answer, if it waits.
    #[must_use]
    pub fn busy_for(&self) -> Option<Duration> {
        self.busy_since.map(|since| since.elapsed())
    }

    /// Sends a command that the person can stop. `done` gets the reply or the failure.
    pub fn send_cancellable<F>(
        &mut self,
        command: Command,
        cx: &mut Context<Self>,
        done: F,
    ) -> Cancel
    where
        F: FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>) + 'static,
    {
        self.send_with(command, Notify::Always, cx, done)
    }

    fn send_with<F>(
        &mut self,
        command: Command,
        notify: Notify,
        cx: &mut Context<Self>,
        done: F,
    ) -> Cancel
    where
        F: FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>) + 'static,
    {
        self.next_answer = self.next_answer.wrapping_add(1);
        let id = self.next_answer;
        let done = Box::new(done);
        let before = self.waiting.insert(id, Waiting { notify, done });
        assert!(before.is_none());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let answers = Arc::clone(&self.answers);
        let cancel = self.client.send_with(command, move |answer| {
            lock(&answers).push_back((id, answer));
            sender.send(()).ok();
        });
        self.busy_start(cx);
        let timer = cx.background_executor().clone();
        // An apply can run for hours, so only the answer or the end of the engine ends the wait.
        let came = cx.background_spawn(async move {
            while receiver.try_recv() == Err(TryRecvError::Empty) {
                timer.timer(REPLY_POLL).await;
            }
        });
        cx.spawn(async move |this, cx| {
            came.await;
            this.update(cx, |this, cx| {
                this.deliver(cx);
                let closing = Failure::new(FailureKind::Cancelled, "The app is closing.");
                this.finish(id, Err(closing), cx);
            })
            .ok();
        })
        .detach();
        cancel
    }

    /// Hands out every answer that came. Each command looks for its answer on its own, so only
    /// this order keeps an older answer from replacing a newer one.
    fn deliver(&mut self, cx: &mut Context<Self>) {
        loop {
            let next = lock(&self.answers).pop_front();
            let Some((id, answer)) = next else {
                break;
            };
            self.finish(id, answer, cx);
        }
    }

    /// Does nothing when the command has its answer already.
    fn finish(&mut self, id: u64, answer: Result<Reply, Failure>, cx: &mut Context<Self>) {
        let Some(Waiting { notify, done }) = self.waiting.remove(&id) else {
            return;
        };
        let shown = self.busy_for().is_some_and(|waited| waited >= SLOW);
        self.busy_end();
        done(self, answer, cx);
        if notify == Notify::Always || shown {
            cx.notify();
        }
    }

    /// Reads the saved connections and the state of the connection.
    pub fn load_connections(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Connections, cx, |this, reply, cx| {
            if let Reply::Connections(connections) = reply {
                this.connections = connections;
                cx.emit(SessionEvent::Changed);
            }
        });
        self.send(Command::ConnectionState, cx, |this, reply, cx| {
            if let Reply::ConnectionState(state) = reply {
                this.set_connection(state);
                cx.emit(SessionEvent::Changed);
            }
        });
    }

    pub fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Disconnect, cx, |this, _, cx| {
            this.load_connections(cx)
        });
    }

    pub fn remove_connection(&mut self, name: String, cx: &mut Context<Self>) {
        self.send(Command::RemoveConnection { name }, cx, |this, _, cx| {
            this.load_connections(cx);
        });
    }

    /// Sends a command. `done` gets the reply or the failure; no event is sent.
    pub fn try_send<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Result<Reply, Failure>, &mut Context<Session>) + 'static,
    {
        self.send_with(command, Notify::Always, cx, done);
    }

    pub fn open(&mut self, path: String, cx: &mut Context<Self>) {
        self.send(Command::OpenProject { path }, cx, |this, _, cx| {
            this.opened(cx);
        });
    }

    /// Makes a project beside `df`, or at `path` when there is no file to import.
    pub fn create(&mut self, path: String, df: Option<String>, cx: &mut Context<Self>) {
        let command = Command::CreateProject {
            path: path.clone(),
            df: df.clone(),
        };
        self.try_send(command, cx, move |this, result, cx| match (result, df) {
            (Ok(_), _) => this.opened(cx),
            (Err(failure), Some(df)) if failure.kind == FailureKind::Exists => {
                cx.emit(SessionEvent::Exists { path, df });
            }
            (Err(failure), _) => cx.emit(SessionEvent::Failed(failure)),
        });
    }

    /// Puts the `.df` file at `path` in the working copy. A file that would remove objects
    /// becomes an event that asks what to do.
    pub fn import_df(&mut self, path: String, mode: ImportMode, cx: &mut Context<Self>) {
        let command = Command::ImportDf {
            path: path.clone(),
            mode,
        };
        self.try_send(command, cx, move |this, result, cx| match result {
            Ok(_) => this.refresh(cx),
            Err(failure) if failure.kind == FailureKind::Removes => {
                cx.emit(SessionEvent::Removes {
                    path,
                    message: failure.message,
                });
            }
            Err(failure) => cx.emit(SessionEvent::Failed(failure)),
        });
    }

    /// Opens the project at `path` and puts the schema of `df` in its working copy.
    pub fn open_with(&mut self, path: String, df: String, cx: &mut Context<Self>) {
        self.send(Command::OpenProject { path }, cx, |this, _, cx| {
            this.opened(cx);
            this.import_df(df, ImportMode::Ask, cx);
        });
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.send(Command::CloseProject, cx, |this, _, cx| {
            this.project = None;
            this.repair_told = None;
            this.summary = None;
            this.table = None;
            this.selected = None;
            cx.emit(SessionEvent::Closed);
        });
    }

    fn opened(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.table = None;
        self.summary = None;
        self.refresh(cx);
        cx.emit(SessionEvent::Opened);
    }

    /// Reads the project, the summary and the table in view again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Project, cx, |this, reply, cx| {
            if let Reply::Project(project) = reply {
                this.project = project;
                this.tell_repair(cx);
                cx.emit(SessionEvent::Changed);
            }
        });
        let version = VersionRef::Draft;
        self.summaries_asked = self.summaries_asked.wrapping_add(1);
        let asked = self.summaries_asked;
        self.send(Command::Summary { version }, cx, move |this, reply, cx| {
            if let Reply::Summary(summary) = reply {
                this.summary = Some(Rc::new(summary));
                if asked >= this.selected_since {
                    this.keep_selection();
                }
                cx.emit(SessionEvent::Changed);
            }
        });
        self.load_table(cx);
    }

    /// Says once what the open of the project repaired, whoever opened it.
    fn tell_repair(&mut self, cx: &mut Context<Self>) {
        let repair = self
            .project
            .as_ref()
            .and_then(|project| Some((project.path.clone(), project.repaired.clone()?)));
        if repair == self.repair_told {
            return;
        }
        self.repair_told.clone_from(&repair);
        if let Some((_, text)) = repair {
            cx.emit(SessionEvent::Failed(Failure::new(
                FailureKind::Storage,
                text,
            )));
        }
    }

    fn keep_selection(&mut self) {
        let Some(summary) = &self.summary else {
            return;
        };
        let present = match &self.selected {
            None => true,
            Some(Selected::Table(name)) => summary.tables.iter().any(|t| &t.name == name),
            Some(Selected::Sequence(name)) => summary.sequences.iter().any(|s| &s.name == name),
        };
        if !present {
            self.selected = None;
            self.table = None;
        }
    }

    pub fn select(&mut self, selected: Option<Selected>, cx: &mut Context<Self>) {
        if self.selected == selected {
            return;
        }
        if let Some(Selected::Table(name)) = &selected {
            self.recent_tables.retain(|t| t != name);
            self.recent_tables.insert(0, name.clone());
            self.recent_tables.truncate(RECENT_TABLES_MAX);
        }
        self.selected = selected;
        self.table = None;
        self.load_table(cx);
        cx.emit(SessionEvent::Changed);
        cx.notify();
    }

    fn load_table(&mut self, cx: &mut Context<Self>) {
        let Some(Selected::Table(name)) = self.selected.clone() else {
            return;
        };
        let command = Command::Table {
            version: VersionRef::Draft,
            name: name.clone(),
        };
        self.send(command, cx, move |this, reply, cx| {
            let current = matches!(&this.selected, Some(Selected::Table(n)) if *n == name);
            if let (true, Reply::Table(view)) = (current, reply) {
                this.table = Some(Rc::from(view));
                cx.emit(SessionEvent::Changed);
            }
        });
    }

    /// Applies the edits as one step of undo, then reads the result.
    pub fn edit(&mut self, edits: Vec<Edit>, cx: &mut Context<Self>) {
        if edits.is_empty() {
            return;
        }
        self.send(Command::Edit { edits }, cx, |this, _, cx| this.refresh(cx));
    }

    /// Applies the edits, and runs `done` once the engine took them, before the screens read the
    /// new schema.
    pub fn edit_then(
        &mut self,
        edits: Vec<Edit>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut App) + 'static,
    ) {
        self.send(Command::Edit { edits }, cx, move |this, _, cx| {
            done(cx);
            this.refresh(cx);
        });
    }

    /// Applies the edits, and says `done` once the engine took them.
    pub fn edit_announced(&mut self, edits: Vec<Edit>, done: String, cx: &mut Context<Self>) {
        if edits.is_empty() {
            self.announce(done, cx);
            return;
        }
        self.send(Command::Edit { edits }, cx, move |this, _, cx| {
            this.announce(done, cx);
            this.refresh(cx);
        });
    }

    /// Applies the edits and selects `then` when they succeed.
    pub fn edit_and_select(&mut self, edits: Vec<Edit>, then: Selected, cx: &mut Context<Self>) {
        self.send(Command::Edit { edits }, cx, move |this, _, cx| {
            this.selected = Some(then);
            this.selected_since = this.summaries_asked.wrapping_add(1);
            this.table = None;
            this.refresh(cx);
        });
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.step(Command::Undo, "Undone.", "Nothing to undo.", cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.step(Command::Redo, "Redone.", "Nothing to redo.", cx);
    }

    /// Asks the engine, which knows of an edit before the window does.
    fn step(
        &mut self,
        command: Command,
        done: &'static str,
        nothing: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() {
            self.announce(nothing, cx);
            return;
        }
        self.try_send(command, cx, move |this, result, cx| match result {
            Ok(_) => {
                this.announce(done, cx);
                this.refresh(cx);
            }
            Err(failure) if failure.kind == FailureKind::Invalid => this.announce(nothing, cx),
            Err(failure) => cx.emit(SessionEvent::Failed(failure)),
        });
    }

    pub fn commit(&mut self, message: String, tag: Option<String>, cx: &mut Context<Self>) {
        self.send(Command::Commit { message, tag }, cx, |this, reply, cx| {
            if let Reply::Committed(id) = reply {
                cx.emit(SessionEvent::Committed(id));
            }
            this.refresh(cx);
        });
    }

    /// Finds objects by name, label or description.
    pub fn find<F>(&mut self, text: String, limit: u32, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(Vec<SearchMatch>, &mut Context<Session>) + 'static,
    {
        if self.project.is_none() {
            return;
        }
        self.send_read(Command::Find { text, limit }, cx, |_, reply, cx| {
            if let Reply::Matches(matches) = reply {
                done(matches, cx);
            }
        });
    }

    /// Asks the shell to open another screen at a place.
    pub fn show(&mut self, show: Show, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Show(show));
    }

    /// Tells a screen reader about a result without moving the focus.
    pub fn announce(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Announce(text.into()));
    }

    pub fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Failed(Failure::new(
            FailureKind::Invalid,
            message,
        )));
    }

    /// Looks at what the engine told since the last look, as the window does four times a second.
    pub fn poll_events(&mut self, cx: &mut Context<Self>) {
        let Some(events) = &self.events else {
            return;
        };
        let mut connection = false;
        for _ in 0..EVENTS_PER_POLL {
            match events.try_recv() {
                Ok(Event::ProjectChanged { revision }) => self.heard = Some(revision),
                Ok(Event::ConnectionChanged) => connection = true,
                Ok(Event::Measured) => {}
                Ok(Event::StepStarted { name, version }) => {
                    self.running.current = Some((name, version, Instant::now()));
                    cx.notify();
                }
                Ok(Event::StepEnded { step }) => {
                    self.running.current = None;
                    if self.running.ended.len() < RUN_STEPS_MAX {
                        self.running.ended.push(step);
                    }
                    cx.notify();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.events = None;
                    break;
                }
            }
        }
        // A change that comes while a command of the window runs waits for its answer.
        let heard = if self.busy == 0 {
            self.heard.take()
        } else {
            None
        };
        if heard.is_some() && heard != self.project.as_ref().map(|p| p.revision) {
            if self.project.is_some() {
                self.refresh(cx);
            } else {
                self.send(Command::Project, cx, |this, reply, cx| {
                    if let Reply::Project(Some(_)) = reply {
                        this.opened(cx);
                    }
                });
            }
        }
        if connection {
            self.send(Command::ConnectionState, cx, |this, reply, cx| {
                if let Reply::ConnectionState(state) = reply {
                    this.set_connection(state);
                    cx.emit(SessionEvent::Changed);
                }
            });
        }
    }
}
