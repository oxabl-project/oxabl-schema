//! The MCP server of the app.
//!
//! [`Server`] speaks MCP over streamable HTTP on the loopback address. Each
//! tool sends a [`oxabl_schema_api::Command`] through the engine's
//! [`Client`], so an assistant can do what the window does, as far as the
//! person's [`Permissions`] allow.

mod address;
mod answer;
mod base64;
pub mod bridge;
mod catalog;
mod challenge;
mod http;
mod names;
mod path_text;
mod protocol;
mod scope;
mod server;
mod shape;
pub mod token;
mod tools;

use std::net::SocketAddr;
use std::sync::Arc;
use std::thread::JoinHandle;

use oxabl_schema_engine::Client;

pub use path_text::{Flavor, Problem, Root, TextPath, absolute as text_path};
pub use protocol::{DURABLE_TOOLS, LEGACY_VERSIONS, MODERN_VERSIONS};
pub use scope::{Disk, Kind, RealDisk, real_path};
pub use tools::{LEFT_OUT, SHARED_TOOLS, tool_names, version_ref};

/// The port of the server when the person names none.
pub const DEFAULT_PORT: u16 = 7431;

/// The most connections at once. Each has one thread of a fixed pool.
pub const CONNECTIONS_MAX: usize = 16;

/// The most folders that the person can allow besides the folder of the project.
pub const FOLDERS_MAX: usize = 64;

/// The most bytes of the answer of one tool. Some clients keep a larger answer out of the
/// model's sight.
pub const ANSWER_BYTES_MAX: usize = 40 * 1024;

pub struct ServerOptions {
    /// 0 for any free port. The server listens on the loopback address only.
    pub port: u16,
    /// The bearer token that a client must send.
    pub token: String,
    pub permissions: Permissions,
}

/// What the person lets an assistant do. Reading the schema is always allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Permissions {
    /// Change the working copy, the versions and files.
    pub edit: bool,
    /// Connect, load and run in a database.
    pub database: bool,
    /// Read the rows of a database. They leave the computer when the assistant is remote.
    pub rows: bool,
    /// Run ABL that the app did not write, which can do all that the person can do.
    pub programs: bool,
}

/// The most Develop connections that an assistant may use.
pub const DEVELOP_MAX: usize = 64;

/// The Develop connections that an assistant may connect to: those that the person connected
/// in the window, or that `serve` names. Clones share one list.
#[derive(Debug, Clone, Default)]
pub struct Develop(Arc<std::sync::Mutex<Vec<String>>>);

impl Develop {
    #[must_use]
    pub fn new(names: &[String]) -> Develop {
        let develop = Develop::default();
        for name in names {
            develop.allow(name);
        }
        develop
    }

    /// Only the first [`DEVELOP_MAX`] names count.
    pub fn allow(&self, name: &str) {
        let mut names = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if names.len() < DEVELOP_MAX && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }

    #[must_use]
    pub fn allows(&self, name: &str) -> bool {
        let names = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        names.iter().any(|known| known == name)
    }
}

/// A running server. It stops when it is dropped.
pub struct Server {
    address: SocketAddr,
    shared: Arc<server::Shared>,
    threads: Vec<JoinHandle<()>>,
    /// The file where the server wrote its address, removed when it stops.
    address_file: Option<std::path::PathBuf>,
}

/// The answers of the server without a socket, for fuzzing and for tests.
pub struct Endpoint {
    shared: server::Shared,
}

impl Endpoint {
    /// The port of `options` is the one that the `Host` header must name.
    ///
    /// # Errors
    ///
    /// When the token is not valid.
    pub fn new(client: Client, options: ServerOptions) -> std::io::Result<Endpoint> {
        let port = options.port;
        Ok(Endpoint {
            shared: server::shared(client, options, port)?,
        })
    }

    /// Answers the bytes of one whole HTTP request with the bytes of the answer.
    #[must_use]
    pub fn answer_http(&self, request: &[u8]) -> Vec<u8> {
        server::answer_bytes(&self.shared, request)
    }

    /// Answers one JSON-RPC message, as from a client that sent the right token.
    /// `None` for a notification.
    #[must_use]
    pub fn answer_json(&self, message: &[u8]) -> Option<Vec<u8>> {
        server::answer_message(&self.shared, message)
    }
}

impl Permissions {
    /// Reads a list such as `edit,database,rows`.
    ///
    /// # Errors
    ///
    /// The word that is not a switch.
    pub fn parse(text: &str) -> Result<Permissions, String> {
        let mut permissions = Permissions::default();
        for word in text
            .split(',')
            .map(str::trim)
            .filter(|word| !word.is_empty())
        {
            match word {
                "edit" => permissions.edit = true,
                "database" => permissions.database = true,
                "rows" => permissions.rows = true,
                "programs" => permissions.programs = true,
                "read" => {}
                other => {
                    return Err(format!(
                        "{other} is not a switch. Use edit, database, rows or programs."
                    ));
                }
            }
        }
        Ok(permissions)
    }
}

impl std::fmt::Display for Permissions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut words = vec!["read"];
        let switches = [
            (self.edit, "edit"),
            (self.database, "database"),
            (self.rows, "rows"),
            (self.programs, "programs"),
        ];
        words.extend(switches.iter().filter(|(on, _)| *on).map(|(_, word)| *word));
        formatter.write_str(&words.join(","))
    }
}

impl Server {
    /// # Errors
    ///
    /// The error of the socket, or an invalid token.
    pub fn start(client: Client, options: ServerOptions) -> std::io::Result<Server> {
        server::start(client, options, Box::new(RealDisk))
    }

    /// Starts a server whose checks of paths look at `disk` in place of the file system.
    ///
    /// # Errors
    ///
    /// The error of the socket, or an invalid token.
    pub fn start_with_disk(
        client: Client,
        options: ServerOptions,
        disk: Box<dyn Disk>,
    ) -> std::io::Result<Server> {
        server::start(client, options, disk)
    }

    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }

    /// The address with the token in its path, for clients that send no header.
    #[must_use]
    pub fn url_with_token(&self) -> String {
        format!("{}/{}", self.url(), self.shared.token())
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    #[must_use]
    pub fn permissions(&self) -> Permissions {
        self.shared.permissions()
    }

    /// Takes effect at the next call of a tool.
    pub fn set_permissions(&self, permissions: Permissions) {
        self.shared.set_permissions(permissions);
    }

    /// The Develop connections that an assistant may connect to. A read-only connection
    /// needs no word.
    pub fn set_develop(&self, develop: Develop) {
        self.shared.set_develop(develop);
    }

    /// The folders, besides the folder of the open project, where an assistant may read and
    /// write files.
    #[must_use]
    pub fn folders(&self) -> Vec<std::path::PathBuf> {
        self.shared.folders()
    }

    /// Takes effect at the next call of a tool. Only the first [`FOLDERS_MAX`] count.
    pub fn set_folders(&self, mut folders: Vec<std::path::PathBuf>) {
        folders.truncate(FOLDERS_MAX);
        self.shared.set_folders(folders);
    }

    /// The tools of the commands that change a database and run now for assistants. They run to
    /// their end when their client goes away or the server stops.
    #[must_use]
    pub fn running(&self) -> Vec<&'static str> {
        self.shared.running.tools()
    }

    /// Stops the commands that change a database and run now for assistants.
    pub fn stop_running(&self) {
        self.shared.running.stop_all();
    }

    /// Writes the address of the server to `path`, which only this person can read, for the
    /// bridge, or waits for that while the file names another server of this person that runs.
    /// The file is removed when the server stops.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn publish_address(&mut self, path: std::path::PathBuf) -> std::io::Result<()> {
        address::publish(&path, &self.url(), &self.shared.token())?;
        let keeper = address::keep(Arc::clone(&self.shared), path.clone(), self.url())?;
        self.threads.push(keeper);
        self.address_file = Some(path);
        Ok(())
    }

    /// Replaces the token. Clients with the old one are refused from now on.
    ///
    /// # Panics
    ///
    /// When the token is not valid.
    pub fn set_token(&self, token: String) {
        assert!(token::is_valid(&token));
        self.shared.set_token(token);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        server::stop(&self.shared, self.address);
        for thread in self.threads.drain(..) {
            thread.join().ok();
        }
        if let Some(path) = &self.address_file {
            token::remove_address(path, &self.url());
        }
    }
}
