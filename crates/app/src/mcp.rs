//! The MCP server that the window runs for AI assistants.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use gpui_kit::{AppContext as _, Context};
use oxabl_schema_api::{Access, Command, ConnectionState, Event, Reply};
use oxabl_schema_engine::Client;
use oxabl_schema_mcp::{DEFAULT_PORT, Develop, Permissions, Server, ServerOptions, token};

use crate::settings::{Prefs, Settings};

/// The program of the command line on this system.
pub const CLI_PROGRAM: &str = if cfg!(windows) {
    "oxabl-schema-cli"
} else {
    "oxabl-schema"
};

/// What the window shows in place of the token.
const HIDDEN: &str = "••••••••••••";

/// How often the window looks at what assistants run.
const BUSY_POLL: Duration = Duration::from_millis(500);

pub struct Mcp {
    client: Client,
    server: Option<Server>,
    /// The address of the server, when it runs.
    pub url: Option<String>,
    pub token: Option<String>,
    pub permissions: Permissions,
    /// The folders, besides the folder of the project, where an assistant may use files.
    pub folders: Vec<PathBuf>,
    /// Why the server did not start, for a person.
    pub error: Option<String>,
    pub starting: bool,
    /// Whether the person wants the server: turned off while it starts, it is dropped.
    wanted: bool,
    /// The tools of the commands that change a database and run now for assistants.
    pub busy: Vec<&'static str>,
    /// The Develop connections that the person connected in this run.
    develop: Develop,
    /// Tells the watcher of connections that the window is gone.
    alive: Arc<AtomicBool>,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

/// How long the watcher of connections waits for an event before it looks whether the window
/// is still there.
const WATCH_POLL: Duration = Duration::from_secs(1);

/// Allows an assistant each Develop connection that the person connects to, while `alive`.
fn watch_connections(client: Client, develop: Develop, alive: Arc<AtomicBool>) {
    let events = client.events();
    let allow_connected = || {
        if let Ok(Reply::ConnectionState(ConnectionState::Connected {
            name,
            access: Access::Develop,
            ..
        })) = client.call(Command::ConnectionState)
        {
            develop.allow(&name);
        }
    };
    allow_connected();
    // The loop ends when the window is gone or the engine stops.
    while alive.load(Ordering::Acquire) {
        match events.recv_timeout(WATCH_POLL) {
            Ok(Event::ConnectionChanged) => allow_connected(),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

impl Mcp {
    #[must_use]
    pub fn new(client: Client) -> Mcp {
        let develop = Develop::default();
        let alive = Arc::new(AtomicBool::new(true));
        let watcher = (client.clone(), develop.clone(), Arc::clone(&alive));
        std::thread::Builder::new()
            .name("mcp connections".into())
            .spawn(move || watch_connections(watcher.0, watcher.1, watcher.2))
            .ok();
        Mcp {
            develop,
            alive,
            client,
            server: None,
            url: None,
            token: None,
            permissions: Permissions::default(),
            folders: Vec::new(),
            error: None,
            starting: false,
            wanted: false,
            busy: Vec::new(),
        }
    }

    #[must_use]
    pub fn is_on(&self) -> bool {
        self.server.is_some()
    }

    /// Starts the server off the window's thread. A panic in it becomes an error.
    pub fn start(
        &mut self,
        permissions: Permissions,
        token_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.permissions = permissions;
        self.folders = folders_of(Prefs::get(cx));
        self.wanted = true;
        let folders = self.folders.clone();
        if self.server.is_some() || self.starting {
            return;
        }
        self.starting = true;
        self.error = None;
        let client = self.client.clone();
        let develop = self.develop.clone();
        let task = cx.background_spawn(async move {
            catch_unwind(AssertUnwindSafe(|| {
                start_server(client, (permissions, folders, develop), token_path)
            }))
            .unwrap_or_else(|_| Err("The server stopped while it started.".to_string()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.starting = false;
                match result {
                    Ok((server, _)) if !this.wanted => {
                        cx.background_spawn(async move { drop(server) }).detach();
                    }
                    Ok((server, token)) => {
                        server.set_permissions(this.permissions);
                        server.set_folders(this.folders.clone());
                        this.url = Some(server.url());
                        this.token = Some(token);
                        this.server = Some(server);
                        this.watch_busy(cx);
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Looks at what assistants run while the server runs.
    fn watch_busy(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // The loop ends when the server stops or the window closes.
            loop {
                cx.background_executor().timer(BUSY_POLL).await;
                let on = this.update(cx, |this, cx| {
                    let busy = this
                        .server
                        .as_ref()
                        .map(Server::running)
                        .unwrap_or_default();
                    if busy != this.busy {
                        this.busy = busy;
                        cx.notify();
                    }
                    this.server.is_some()
                });
                if !on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Stops the commands that change a database and run for assistants.
    pub fn stop_running(&mut self, cx: &mut Context<Self>) {
        if let Some(server) = &self.server {
            server.stop_running();
        }
        cx.notify();
    }

    /// Stops the server. It closes its connections off the window's thread. A command that
    /// changes a database runs on to its end, unless [`Mcp::stop_running`] stopped it.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.wanted = false;
        self.url = None;
        self.token = None;
        self.busy.clear();
        if let Some(server) = self.server.take() {
            cx.background_spawn(async move { drop(server) }).detach();
        }
        cx.notify();
    }

    pub fn set_permissions(&mut self, permissions: Permissions, cx: &mut Context<Self>) {
        self.permissions = permissions;
        if let Some(server) = &self.server {
            server.set_permissions(permissions);
        }
        cx.notify();
    }

    pub fn set_folders(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(server) = &self.server {
            server.set_folders(folders.clone());
        }
        self.folders = folders;
        cx.notify();
    }

    /// Makes a new token. Clients with the old one are refused from then on.
    pub fn renew_token(&mut self, token_path: Option<PathBuf>, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move {
            let path = token_path.ok_or("There is no settings folder.")?;
            token::renew(&path).map_err(|error| format!("The token was not saved: {error}"))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(token) => {
                        if let Some(server) = &this.server {
                            server.set_token(token.clone());
                        }
                        this.token = Some(token);
                        this.error = None;
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The line that adds the server to Claude Code, with the token or with dots.
    #[must_use]
    pub fn claude_line(&self, reveal: bool) -> Option<String> {
        let url = self.url.as_ref()?;
        let token = self.token.as_ref()?;
        let token = if reveal { token.as_str() } else { HIDDEN };
        Some(format!(
            "claude mcp add --transport http oxabl-schema {url} --header \"Authorization: Bearer {token}\""
        ))
    }

    /// The command that bridges a client that starts programs to this server. The bridge finds
    /// the address in the file that the server writes.
    #[must_use]
    pub fn stdio_line(&self) -> Option<String> {
        self.url.as_ref()?;
        Some(format!("{CLI_PROGRAM} mcp-stdio"))
    }
}

/// The folders of the settings that an assistant may use.
#[must_use]
pub fn folders_of(settings: &Settings) -> Vec<PathBuf> {
    settings.mcp_folders.iter().map(PathBuf::from).collect()
}

fn start_server(
    client: Client,
    (permissions, folders, develop): (Permissions, Vec<PathBuf>, Develop),
    token_path: Option<PathBuf>,
) -> Result<(Server, String), String> {
    let path = token_path.ok_or("There is no settings folder for the token.")?;
    let token = token::load_or_create(&path)
        .map_err(|error| format!("The token could not be read or made: {error}"))?;
    let options = |port| ServerOptions {
        port,
        token: token.clone(),
        permissions,
    };
    let mut server = match Server::start(client.clone(), options(DEFAULT_PORT)) {
        Ok(server) => server,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            Server::start(client, options(0))
                .map_err(|error| format!("The server did not start: {error}"))?
        }
        Err(error) => return Err(format!("The server did not start: {error}")),
    };
    server.set_folders(folders);
    server.set_develop(develop);
    let address = token::address_path(&path);
    server
        .publish_address(address)
        .map_err(|error| format!("The address of the server was not saved: {error}"))?;
    Ok((server, token))
}
