//! The dialog that adds a connection to a database, tests it and connects.
//!
//! Interface: `connect::open(session, None, window, cx)` for a new connection,
//! or with `Some(connection)` to change a saved one.

use std::cell::Cell;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable as _, Role, SharedString, Window, div};
use oxabl_schema_api::{Access, Command, Connection, ConnectionState, Failure, FailureKind, Reply};
use oxabl_schema_link::{Cancel, Suggestion, suggest};

use crate::session::{Session, failure_parts};
use crate::theme::Look;
use crate::widgets::caption;

/// The most words of a command that a person types.
const WORDS_MAX: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local,
    Container,
    Remote,
    Command,
}

const PLACES: [(Place, &str); 4] = [
    (Place::Local, "This computer"),
    (Place::Container, "Container"),
    (Place::Remote, "Server"),
    (Place::Command, "Command"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    Idle,
    Running,
    Passed(String),
    Failed(String),
}

struct Fields {
    name: Entity<InputState>,
    dlc: Entity<InputState>,
    database: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    container: Entity<InputState>,
    command: Entity<InputState>,
}

pub struct ConnectForm {
    session: Entity<Session>,
    place: Place,
    windows: bool,
    access: Access,
    fields: Fields,
    test: Test,
    /// Whether the dialog shows what the runtime printed.
    details_open: bool,
    cancel: Option<Cancel>,
    /// The name of the saved connection that this form changes.
    editing: Option<String>,
    /// The saved connection as it was, whose folders a changed command keeps.
    saved: Option<Connection>,
    /// Whether the dialog was closed, so that a late answer does not close another one.
    closed: bool,
}

fn input(window: &mut Window, cx: &mut App, placeholder: &str, value: &str) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    let value = value.to_string();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

impl ConnectForm {
    pub fn new(
        session: Entity<Session>,
        saved: Option<Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dlc = if cfg!(windows) {
            "C:\\Progress\\OpenEdge"
        } else {
            "/usr/dlc"
        };
        let name = saved.as_ref().map_or("", |c| c.name.as_str());
        let test = match (&session.read(cx).connection, &session.read(cx).last_failure) {
            (
                ConnectionState::Failed {
                    name: failed,
                    message,
                },
                _,
            )
            | (_, Some((failed, message)))
                if failed == name && !name.is_empty() =>
            {
                Test::Failed(message.clone())
            }
            _ => Test::Idle,
        };
        let command = saved.as_ref().map(|c| join(&c.command)).unwrap_or_default();
        let fields = Fields {
            name: input(window, cx, "Such as Sports, test", name),
            dlc: input(window, cx, dlc, ""),
            database: input(window, cx, "Path or name of the database", ""),
            host: input(window, cx, "Host name", ""),
            port: input(window, cx, "Port or service", ""),
            user: input(window, cx, "Optional", ""),
            password: input(window, cx, "Such as OE_PASSWORD", ""),
            container: input(window, cx, "Container name", ""),
            command: input(window, cx, "_progres -b -db … -p {program}", &command),
        };
        ConnectForm {
            session,
            place: if saved.is_some() {
                Place::Command
            } else {
                Place::Local
            },
            windows: cfg!(windows),
            access: saved.as_ref().map_or(Access::ReadOnly, |c| c.access),
            fields,
            test,
            details_open: false,
            cancel: None,
            editing: saved.as_ref().map(|c| c.name.clone()),
            saved,
            closed: false,
        }
    }

    #[must_use]
    pub fn first_focus(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.fields.name.focus_handle(cx)
    }

    fn text(field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().trim().to_string()
    }

    fn optional(field: &Entity<InputState>, cx: &App) -> Option<String> {
        Some(Self::text(field, cx)).filter(|text| !text.is_empty())
    }

    /// The connection that the form describes, or what is missing.
    fn connection(&self, cx: &App) -> Result<Connection, String> {
        let f = &self.fields;
        let name = Self::text(&f.name, cx);
        if name.is_empty() {
            return Err("Give the connection a name.".into());
        }
        let mut connection = if self.place == Place::Command {
            let text = Self::text(&f.command, cx);
            let kept = (self.saved.as_ref()).filter(|saved| text == join(&saved.command));
            let command = match kept {
                Some(saved) => saved.command.clone(),
                None => words(&text)?,
            };
            if command.is_empty() {
                return Err("Type the command that starts OpenEdge.".into());
            }
            self.typed(name.clone(), command)
        } else {
            suggest(&self.suggestion(name.clone(), cx)?)
        };
        connection.name = name;
        connection.access = self.access;
        Ok(connection)
    }

    /// A typed command keeps the folders of the saved connection. A command
    /// that sends the program over its input names it in its own folder.
    fn typed(&self, name: String, command: Vec<String>) -> Connection {
        let mut connection = Connection {
            name,
            ..Connection::default()
        };
        if let Some(saved) = &self.saved {
            connection.directory.clone_from(&saved.directory);
            connection
                .runtime_directory
                .clone_from(&saved.runtime_directory);
            if saved.command == command {
                connection
                    .scratch_command
                    .clone_from(&saved.scratch_command);
            }
        }
        let from_input = command.iter().any(|word| word.contains("{program_bytes}"));
        if from_input && connection.runtime_directory.is_none() {
            connection.runtime_directory = Some(".".to_string());
        }
        connection.command = command;
        connection
    }

    fn suggestion(&self, name: String, cx: &App) -> Result<Suggestion, String> {
        let f = &self.fields;
        let database = Self::text(&f.database, cx);
        if database.is_empty() {
            return Err("Say which database to connect.".into());
        }
        let dlc = Self::optional(&f.dlc, cx).unwrap_or_else(|| {
            if self.windows {
                "C:\\Progress\\OpenEdge"
            } else {
                "/usr/dlc"
            }
            .to_string()
        });
        let password_variable = Self::optional(&f.password, cx);
        if let Some(variable) = &password_variable {
            if !plain_variable(variable) {
                return Err("The password field takes the name of a variable, such as OE_PASSWORD, not a password.".into());
            }
        }
        let container = (self.place == Place::Container)
            .then(|| Self::optional(&f.container, cx))
            .flatten();
        if self.place == Place::Container && container.is_none() {
            return Err("Name the container.".into());
        }
        let remote = self.place == Place::Remote;
        if remote && Self::optional(&f.port, cx).is_none() {
            return Err("Give the port of the database server.".into());
        }
        Ok(Suggestion {
            name,
            dlc,
            database,
            host: remote.then(|| Self::optional(&f.host, cx)).flatten(),
            port: remote.then(|| Self::optional(&f.port, cx)).flatten(),
            user: Self::optional(&f.user, cx),
            password_variable,
            container,
            windows: self.windows && self.place == Place::Local,
        })
    }

    fn set_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if place == Place::Command && self.place != Place::Command {
            if let Ok(connection) = self.connection(cx) {
                let text = join(&connection.command);
                self.fields
                    .command
                    .update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.place = place;
        self.test = Test::Idle;
        cx.notify();
    }

    /// Saves the connection, then connects to it.
    /// Dials the connection as it stands in the form, and saves nothing.
    pub fn test(&mut self, cx: &mut Context<Self>) {
        let connection = match self.connection(cx) {
            Ok(connection) => connection,
            Err(message) => {
                self.test = Test::Failed(message);
                cx.notify();
                return;
            }
        };
        self.test = Test::Running;
        let form = cx.entity().downgrade();
        let cancel = self.session.update(cx, |session, cx| {
            session.send_cancellable(
                Command::TestConnection { connection },
                cx,
                move |_, result, cx| {
                    form.update(cx, |form, cx| form.tested(result, cx)).ok();
                },
            )
        });
        self.cancel = Some(cancel);
        cx.notify();
    }

    /// Saves the connection, connects, and closes the dialog when it worked.
    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection = match self.connection(cx) {
            Ok(connection) => connection,
            Err(message) => {
                self.test = Test::Failed(message);
                cx.notify();
                return;
            }
        };
        self.test = Test::Running;
        let name = connection.name.clone();
        let handle = window.window_handle();
        let form = cx.entity().downgrade();
        self.keep(connection, cx, move |session, cx| {
            if form.read_with(cx, |form, _| form.closed).unwrap_or(true) {
                return;
            }
            let connecting = name.clone();
            let again = form.clone();
            let cancel = session.send_cancellable(
                Command::Connect { name },
                cx,
                move |session, result, cx| {
                    session.connected(&connecting, result.as_ref().err());
                    session.load_connections(cx);
                    let close =
                        result.is_ok() && !form.read_with(cx, |f, _| f.closed).unwrap_or(true);
                    form.update(cx, |form, cx| form.tested(result, cx)).ok();
                    if close {
                        handle
                            .update(cx, |_, window, cx| window.close_dialog(cx))
                            .ok();
                    }
                },
            );
            again.update(cx, |form, _| form.cancel = Some(cancel)).ok();
        });
        cx.notify();
    }

    /// Sends the connection as a new one, or as a change of the saved one, and
    /// goes on when it was kept. A refusal shows in the form.
    fn keep(
        &mut self,
        connection: Connection,
        cx: &mut Context<Self>,
        next: impl FnOnce(&mut Session, &mut Context<Session>) + 'static,
    ) {
        let name = connection.name.clone();
        let command = match self.editing.clone() {
            Some(old) => Command::ReplaceConnection {
                name: old,
                connection,
            },
            None => Command::AddConnection { connection },
        };
        let form = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.try_send(command, cx, move |session, result, cx| {
                session.load_connections(cx);
                let kept = form.update(cx, |form, cx| {
                    let kept = result.is_ok();
                    match result {
                        Ok(_) => form.editing = Some(name),
                        Err(failure) => form.test = Test::Failed(friendly(&failure)),
                    }
                    cx.notify();
                    kept
                });
                if kept.unwrap_or(false) {
                    next(session, cx);
                }
            });
        });
    }

    fn tested(&mut self, result: Result<Reply, Failure>, cx: &mut Context<Self>) {
        self.cancel = None;
        self.details_open = false;
        self.test = match result {
            Ok(Reply::ConnectionState(ConnectionState::Connected { facts, .. }))
                if !facts.logical_name.is_empty() =>
            {
                let mut text = format!("Connected to {}", facts.logical_name);
                if !facts.openedge_version.is_empty() {
                    text.push_str(&format!(", OpenEdge {}", facts.openedge_version));
                }
                if let Some(codepage) = facts.codepage {
                    text.push_str(&format!(", {codepage}"));
                }
                Test::Passed(format!("{text}."))
            }
            Ok(_) => Test::Passed("Connected.".into()),
            Err(failure) if failure.kind == FailureKind::Cancelled => {
                Test::Failed("Stopped.".into())
            }
            Err(failure) => Test::Failed(friendly(&failure)),
        };
        cx.notify();
    }

    /// The dialog was closed: what runs for it stops, and nothing it started closes a dialog.
    fn dismissed(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.test = Test::Failed("Stopped.".into());
        cx.notify();
    }

    /// Saves the connection without connecting.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection = match self.connection(cx) {
            Ok(connection) => connection,
            Err(message) => {
                self.test = Test::Failed(message);
                cx.notify();
                return;
            }
        };
        let handle = window.window_handle();
        let form = cx.entity().downgrade();
        self.keep(connection, cx, move |_, cx| {
            if form.read_with(cx, |form, _| form.closed).unwrap_or(true) {
                return;
            }
            handle
                .update(cx, |_, window, cx| window.close_dialog(cx))
                .ok();
        });
    }
}

fn friendly(failure: &Failure) -> String {
    let text = failure.message.trim();
    match failure.kind {
        FailureKind::NotFound => format!("{text} Save it first."),
        _ if text.is_empty() => "OpenEdge did not start. Check the folder and the command.".into(),
        _ => text.to_string(),
    }
}

fn plain_variable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The words of a command line, with single or double quotes around a word that has spaces.
fn words(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    for c in text.chars() {
        match (quote, c) {
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (Some(q), c) if c == q => quote = None,
            (None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (_, c) => {
                word.push(c);
                started = true;
            }
        }
        if words.len() > WORDS_MAX {
            return Err("The command is too long.".into());
        }
    }
    if quote.is_some() {
        return Err("A quote in the command is not closed.".into());
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

/// The words as one line that `words` reads back as the same words.
fn join(words: &[String]) -> String {
    words
        .iter()
        .map(|word| quoted(word))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A word on its own, or in single quotes. A single quote inside goes in double quotes between
/// two single-quoted parts.
fn quoted(word: &str) -> String {
    let plain =
        !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'');
    if plain {
        return word.to_string();
    }
    let mut text = String::new();
    for (at, part) in word.split('\'').enumerate() {
        if at > 0 {
            text.push_str("\"'\"");
        }
        if !part.is_empty() {
            text.push('\'');
            text.push_str(part);
            text.push('\'');
        }
    }
    if word.is_empty() {
        text.push_str("''");
    }
    text
}

impl ConnectForm {
    fn field(
        &self,
        id: &'static str,
        title: &'static str,
        state: &Entity<InputState>,
        cx: &App,
    ) -> AnyElement {
        let look = *Look::global(cx);
        div()
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .min_w_0()
            .flex_1()
            .child(caption(title, cx))
            .child(Input::new(state).id(id).aria_label(title).small())
            .into_any_element()
    }

    fn places(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        div()
            .id("connect-places")
            .test_support()
            .role(Role::TabList)
            .aria_label("Where OpenEdge runs")
            .flex()
            .flex_wrap()
            .gap(look.grid(1))
            .children(PLACES.iter().map(|&(place, title)| {
                let selected = place == self.place;
                Button::new(SharedString::from(format!(
                    "connect-place-{}",
                    title.to_lowercase().replace(' ', "-")
                )))
                .label(title)
                .small()
                .when(!selected, |b| b.ghost())
                .when(selected, |b| b.outline())
                .aria_selected(selected)
                .on_click(cx.listener(move |this, _, w, cx| this.set_place(place, w, cx)))
            }))
    }

    fn where_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let f = &self.fields;
        let row = || div().flex().flex_wrap().gap(look.grid(3));
        match self.place {
            Place::Command => div()
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .child(self.field("connect-command", "Command", &f.command, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child("Words in quotes stay together. Use {program} for the program and {env:NAME} for a password."),
                )
                .into_any_element(),
            place => {
                let mut first = row();
                if place == Place::Container {
                    first = first.child(self.field("connect-container", "Container", &f.container, cx));
                }
                first = first.child(self.field("connect-dlc", "OpenEdge folder", &f.dlc, cx));
                let mut second = row().child(self.field("connect-database", "Database", &f.database, cx));
                if place == Place::Remote {
                    second = second
                        .child(self.field("connect-host", "Host", &f.host, cx))
                        .child(self.field("connect-port", "Port", &f.port, cx));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(3))
                    .child(first)
                    .child(second)
                    .child(
                        row()
                            .child(self.field("connect-user", "User", &f.user, cx))
                            .child(self.field("connect-password", "Password from variable", &f.password, cx)),
                    )
                    .when(place == Place::Local, |this| {
                        this.child(
                            Checkbox::new("connect-windows")
                                .label("OpenEdge is installed on Windows")
                                .accessibility_label("OpenEdge is installed on Windows")
                                .checked(self.windows)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.windows = *on;
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    fn access(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let choices = [
            (Access::ReadOnly, "Read-only", "connect-read-only"),
            (Access::Develop, "Develop", "connect-develop"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .child(caption("Access", cx))
            .child(
                div()
                    .id("connect-access")
                    .test_support()
                    .role(Role::RadioGroup)
                    .aria_label("Access")
                    .flex()
                    .gap(look.grid(1))
                    .children(choices.into_iter().map(|(access, title, id)| {
                        let selected = access == self.access;
                        Button::new(id)
                            .label(title)
                            .small()
                            .when(!selected, |b| b.ghost())
                            .when(selected, |b| b.outline())
                            .aria_selected(selected)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.access = access;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(look.c(|p| p.text_muted))
                    .child(match self.access {
                        Access::ReadOnly => {
                            "The app reads the schema, the data and the measurements."
                        }
                        Access::Develop => "The app may also load migrations and run scripts.",
                    }),
            )
    }

    fn preview(&self, cx: &App) -> Option<AnyElement> {
        if self.place == Place::Command {
            return None;
        }
        let look = *Look::global(cx);
        let command = self.connection(cx).ok().map(|c| join(&c.command))?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .child(caption("Command", cx))
                .child(
                    div()
                        .id("connect-preview")
                        .test_support()
                        .role(Role::Label)
                        .aria_label(SharedString::from(command.clone()))
                        .p(look.grid(2))
                        .rounded(look.grid(1))
                        .bg(look.c(|p| p.surface))
                        .border_1()
                        .border_color(look.c(|p| p.border))
                        .font_family(
                            gpui_kit::component::Theme::global(cx)
                                .mono_font_family
                                .clone(),
                        )
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(command)),
                )
                .into_any_element(),
        )
    }

    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let running = self.test == Test::Running;
        let (text, details, color): (SharedString, Option<String>, _) = match &self.test {
            Test::Idle => ("".into(), None, look.c(|p| p.text_muted)),
            Test::Running => ("Connecting…".into(), None, look.c(|p| p.text_muted)),
            Test::Passed(text) => (text.clone().into(), None, look.c(|p| p.added)),
            Test::Failed(text) => {
                let (summary, details) = failure_parts(text);
                (
                    summary.to_string().into(),
                    details.map(str::to_string),
                    look.c(|p| p.removed),
                )
            }
        };
        let open = self.details_open;
        div()
            .flex()
            .flex_col()
            .gap(look.grid(2))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(look.grid(2))
                    .child(
                        Button::new("connect-test")
                            .label(if running { "Stop" } else { "Test" })
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if running {
                                    this.stop(cx);
                                } else {
                                    this.test(cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .id("connect-status")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(text.clone())
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(color)
                            .child(text),
                    )
                    .when(details.is_some(), |this| {
                        this.child(
                            Button::new("connect-details")
                                .label(if open { "Hide details" } else { "Details" })
                                .small()
                                .ghost()
                                .aria_expanded(open)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.details_open = !this.details_open;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(
                details
                    .filter(|_| open)
                    .map(|details| self.details(details, cx)),
            )
    }

    /// What the runtime printed, as it printed it, with a button that copies it.
    fn details(&self, details: String, cx: &App) -> AnyElement {
        let look = *Look::global(cx);
        let copied = details.clone();
        div()
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .child(
                div()
                    .id("connect-output")
                    .test_support()
                    .role(Role::Log)
                    .aria_label(SharedString::from(details.clone()))
                    .max_h(look.grid(40))
                    .overflow_y_scroll()
                    .p(look.grid(2))
                    .rounded(look.grid(1))
                    .bg(look.c(|p| p.surface))
                    .border_1()
                    .border_color(look.c(|p| p.border))
                    .font_family(
                        gpui_kit::component::Theme::global(cx)
                            .mono_font_family
                            .clone(),
                    )
                    .text_xs()
                    .child(SharedString::from(details)),
            )
            .child(
                div().flex().child(
                    Button::new("connect-copy-details")
                        .label("Copy details")
                        .small()
                        .ghost()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                copied.clone(),
                            ));
                        }),
                ),
            )
            .into_any_element()
    }
}

impl Render for ConnectForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let name = self.field("connect-name", "Name", &self.fields.name, cx);
        let where_fields = self.where_fields(cx);
        let preview = self.preview(cx);
        div()
            .id("connect-form")
            .test_support()
            .role(Role::Form)
            .aria_label("Connection")
            .flex()
            .flex_col()
            .gap(look.grid(4))
            .child(name)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(1))
                    .child(caption("OpenEdge runs on", cx))
                    .child(self.places(cx)),
            )
            .child(where_fields)
            .child(self.access(cx))
            .children(preview)
            .child(self.status(cx))
    }
}

/// Opens the dialog.
pub fn open(
    session: Entity<Session>,
    saved: Option<Connection>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if saved.is_some() {
        "Change connection"
    } else {
        "Connect to a database"
    };
    let form = cx.new(|cx| ConnectForm::new(session, saved, window, cx));
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            form.read(cx).first_focus(cx).focus(window, cx);
        }
        let look = *Look::global(cx);
        let running = form.read(cx).test == Test::Running;
        let save = form.clone();
        let connect = form.clone();
        let cancel = form.clone();
        let closed = form.clone();
        dialog
            .title(title)
            .on_close(move |_, _, cx| {
                closed.update(cx, |f, cx| f.dismissed(cx));
            })
            .w(look.grid(150))
            .child(form.clone())
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(look.grid(2))
                    .child(
                        Button::new("connect-cancel")
                            .label("Cancel")
                            .ghost()
                            .on_click(move |_, window, cx| {
                                cancel.update(cx, |f, cx| f.dismissed(cx));
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("connect-save")
                            .label("Save")
                            .outline()
                            .disabled(running)
                            .on_click(move |_, window, cx| {
                                save.update(cx, |f, cx| f.save(window, cx))
                            }),
                    )
                    .child(
                        Button::new("connect-ok")
                            .label("Connect")
                            .primary()
                            .disabled(running)
                            .on_click(move |_, window, cx| {
                                connect.update(cx, |f, cx| f.connect(window, cx));
                            }),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::{join, words};

    const ALPHABET: [char; 14] = [
        'a', 'Z', '1', ' ', '\t', '\n', '"', '\'', '\\', '$', '{', '}', '-', 'é',
    ];
    const SEEDS: u64 = 4_000;

    /// A step of a xorshift generator, so that a failure repeats.
    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    fn below(state: &mut u64, bound: u64) -> usize {
        usize::try_from(next(state) % bound).unwrap_or(0)
    }

    fn command(seed: u64) -> Vec<String> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let count = below(&mut state, 9);
        (0..count)
            .map(|_| {
                let length = below(&mut state, 13);
                (0..length)
                    .map(|_| ALPHABET[below(&mut state, ALPHABET.len() as u64)])
                    .collect()
            })
            .collect()
    }

    #[test]
    fn words_read_back_what_join_wrote() {
        for seed in 0..SEEDS {
            let wanted = command(seed);
            let line = join(&wanted);
            assert_eq!(words(&line), Ok(wanted.clone()), "seed {seed}: {line}");
        }
    }

    #[test]
    fn a_script_with_both_kinds_of_quotes_stays() {
        let script = r#"sh -c 'cat > "$F" && "$DLC/bin/_progres" -b'"#.to_string();
        let wanted = vec!["docker".to_string(), "exec".to_string(), script];
        assert_eq!(words(&join(&wanted)), Ok(wanted));
    }
}
