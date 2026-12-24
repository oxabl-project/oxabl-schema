//! The bridge from the engine's [`Client`] to the window.
//!
//! Every command runs off the window's thread; its reply comes back as an
//! update of the [`Session`] entity.

use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, EventEmitter, Task};
use oxabl_schema_api::{
    Command, ConnectionState, Edit, Event, Failure, FailureKind, ObjectKind, ObjectName, Project,
    Reply, SchemaSummary, SearchMatch, TableView, VersionId, VersionRef,
};
use oxabl_schema_engine::Client;

/// How often the session looks for changes that another client made.
const EVENT_POLL: Duration = Duration::from_millis(250);
/// The most events that one poll reads.
const EVENTS_PER_POLL: usize = 64;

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

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Failed(Failure),
    Opened,
    Closed,
    Changed,
    Committed(VersionId),
}

pub struct Session {
    client: Client,
    pub project: Option<Project>,
    pub summary: Option<Rc<SchemaSummary>>,
    pub table: Option<Rc<TableView>>,
    pub selected: Option<Selected>,
    pub connection: ConnectionState,
    /// The address of the MCP server, when it runs.
    pub mcp_url: Option<String>,
    busy: u32,
    events: Option<Receiver<Event>>,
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
        Session {
            client,
            project: None,
            summary: None,
            table: None,
            selected: None,
            connection: ConnectionState::Disconnected,
            mcp_url: None,
            busy: 0,
            events,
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

    /// Sends a command. `done` runs with the reply; a failure becomes an event.
    pub fn send<F>(&mut self, command: Command, cx: &mut Context<Self>, done: F)
    where
        F: FnOnce(&mut Session, Reply, &mut Context<Session>) + 'static,
    {
        let pending = self.client.send(command);
        self.busy = self.busy.saturating_add(1);
        let reply = cx.background_spawn(async move { pending.wait() });
        cx.spawn(async move |this, cx| {
            let result = reply.await;
            this.update(cx, |this, cx| {
                this.busy = this.busy.saturating_sub(1);
                match result {
                    Ok(reply) => done(this, reply, cx),
                    Err(failure) => cx.emit(SessionEvent::Failed(failure)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn open(&mut self, path: String, cx: &mut Context<Self>) {
        self.send(Command::OpenProject { path }, cx, |this, _, cx| {
            this.opened(cx);
        });
    }

    /// Makes a project beside `df`, or at `path` when there is no file to import.
    pub fn create(&mut self, path: String, df: Option<String>, cx: &mut Context<Self>) {
        self.send(Command::CreateProject { path, df }, cx, |this, _, cx| {
            this.opened(cx);
        });
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.send(Command::CloseProject, cx, |this, _, cx| {
            this.project = None;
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
                cx.emit(SessionEvent::Changed);
            }
        });
        let version = VersionRef::Draft;
        self.send(Command::Summary { version }, cx, |this, reply, cx| {
            if let Reply::Summary(summary) = reply {
                this.summary = Some(Rc::new(summary));
                this.keep_selection();
                cx.emit(SessionEvent::Changed);
            }
        });
        self.load_table(cx);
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

    /// Applies the edits and selects `then` when they succeed.
    pub fn edit_and_select(&mut self, edits: Vec<Edit>, then: Selected, cx: &mut Context<Self>) {
        self.send(Command::Edit { edits }, cx, move |this, _, cx| {
            this.selected = Some(then);
            this.table = None;
            this.refresh(cx);
        });
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.project.as_ref().is_some_and(|p| p.can_undo) {
            self.send(Command::Undo, cx, |this, _, cx| this.refresh(cx));
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.project.as_ref().is_some_and(|p| p.can_redo) {
            self.send(Command::Redo, cx, |this, _, cx| this.refresh(cx));
        }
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
        self.send(Command::Find { text, limit }, cx, |_, reply, cx| {
            if let Reply::Matches(matches) = reply {
                done(matches, cx);
            }
        });
    }

    pub fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Failed(Failure::new(
            FailureKind::Invalid,
            message,
        )));
    }

    fn poll_events(&mut self, cx: &mut Context<Self>) {
        let Some(events) = &self.events else {
            return;
        };
        let mut project = false;
        let mut connection = false;
        for _ in 0..EVENTS_PER_POLL {
            match events.try_recv() {
                Ok(Event::ProjectChanged { revision }) => {
                    let known = self.project.as_ref().map(|p| p.revision);
                    project |= known != Some(revision);
                }
                Ok(Event::ConnectionChanged) => connection = true,
                Ok(Event::Measured) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.events = None;
                    break;
                }
            }
        }
        if project && self.busy == 0 {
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
                    this.connection = state;
                    cx.emit(SessionEvent::Changed);
                }
            });
        }
    }
}
