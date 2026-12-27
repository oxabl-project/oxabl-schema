use std::collections::VecDeque;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use oxabl_schema_engine::Client;

use crate::http::{
    Connection, GUEST_TIME, HEAD_BYTES_MAX, Head, IDLE_TIME, ReadError, Response, find_head_end,
    parse_head, refuse,
};
use crate::protocol::{self, Call, Running};
use crate::scope::{Disk, RealDisk};
use crate::{CONNECTIONS_MAX, Develop, Permissions, Server, ServerOptions, token};

/// The most requests on one kept connection.
const REQUESTS_PER_CONNECTION_MAX: usize = 10_000;
const WAKE_TIME: Duration = Duration::from_secs(1);

pub struct Shared {
    pub client: Client,
    pub stop: AtomicBool,
    token: Mutex<String>,
    permissions: Mutex<Permissions>,
    folders: Mutex<Vec<PathBuf>>,
    develop: Mutex<Develop>,
    active: AtomicUsize,
    guests: Guests,
    port: u16,
    disk: Box<dyn Disk>,
    pub running: Arc<Running>,
}

/// The connections that have not sent the token yet, the oldest first. When every place is
/// taken, the oldest one goes, so a program without the token keeps nobody out.
#[derive(Default)]
struct Guests(Mutex<VecDeque<(u64, TcpStream)>>);

impl Guests {
    /// One more than the connections that are served and that wait for a thread.
    const MAX: usize = 2 * CONNECTIONS_MAX + 1;

    fn enter(&self, id: u64, stream: &TcpStream) {
        let mut list = lock(&self.0);
        if let Ok(stream) = stream.try_clone() {
            list.push_back((id, stream));
        }
        assert!(list.len() <= Guests::MAX);
    }

    fn leave(&self, id: u64) {
        lock(&self.0).retain(|(other, _)| *other != id);
    }

    /// Closes the oldest one. False when there is none.
    fn send_away(&self) -> bool {
        let oldest = lock(&self.0).pop_front();
        oldest.is_some_and(|(_, stream)| {
            stream.shutdown(Shutdown::Both).ok();
            true
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn token(&self) -> String {
        lock(&self.token).clone()
    }

    pub fn set_token(&self, token: String) {
        *lock(&self.token) = token;
    }

    pub fn permissions(&self) -> Permissions {
        *lock(&self.permissions)
    }

    pub fn set_permissions(&self, permissions: Permissions) {
        *lock(&self.permissions) = permissions;
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        lock(&self.folders).clone()
    }

    pub fn set_folders(&self, folders: Vec<PathBuf>) {
        *lock(&self.folders) = folders;
    }

    pub fn develop(&self) -> Develop {
        lock(&self.develop).clone()
    }

    pub fn set_develop(&self, develop: Develop) {
        *lock(&self.develop) = develop;
    }
}

pub fn shared(client: Client, options: ServerOptions, port: u16) -> std::io::Result<Shared> {
    if !token::is_valid(&options.token) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "The token is not valid.",
        ));
    }
    Ok(Shared {
        client,
        stop: AtomicBool::new(false),
        token: Mutex::new(options.token),
        permissions: Mutex::new(options.permissions),
        folders: Mutex::new(Vec::new()),
        develop: Mutex::new(Develop::default()),
        active: AtomicUsize::new(0),
        guests: Guests::default(),
        port,
        disk: Box::new(RealDisk),
        running: Arc::new(Running::default()),
    })
}

pub fn start(
    client: Client,
    options: ServerOptions,
    disk: Box<dyn Disk>,
) -> std::io::Result<Server> {
    if !token::is_valid(&options.token) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "The token is not valid.",
        ));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, options.port))?;
    let address = listener.local_addr()?;
    assert!(address.ip().is_loopback());
    let mut shared = shared(client, options, address.port())?;
    shared.disk = disk;
    let shared = Arc::new(shared);
    let (sender, receiver) = sync_channel::<(u64, TcpStream)>(CONNECTIONS_MAX);
    let receiver = Arc::new(Mutex::new(receiver));
    let mut threads = Vec::with_capacity(CONNECTIONS_MAX + 1);
    for index in 0..CONNECTIONS_MAX {
        let working = Arc::clone(&shared);
        let receiver = Arc::clone(&receiver);
        let thread = std::thread::Builder::new()
            .name(format!("mcp {index}"))
            .spawn(move || work(&working, &receiver));
        threads.push(thread.inspect_err(|_| stop(&shared, address))?);
    }
    let accepting = Arc::clone(&shared);
    let thread = std::thread::Builder::new()
        .name("mcp accept".into())
        .spawn(move || accept(&accepting, &listener, &sender));
    threads.push(thread.inspect_err(|_| stop(&shared, address))?);
    Ok(Server {
        address,
        shared,
        threads,
        address_file: None,
    })
}

/// Tells every thread to end, and wakes the one that waits for a connection.
pub fn stop(shared: &Shared, address: SocketAddr) {
    shared.stop.store(true, Ordering::Release);
    TcpStream::connect_timeout(&address, WAKE_TIME).ok();
}

fn accept(shared: &Shared, listener: &TcpListener, sender: &SyncSender<(u64, TcpStream)>) {
    // The loop ends when the server stops.
    for (id, stream) in (0_u64..).zip(listener.incoming()) {
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(stream) = stream else {
            continue;
        };
        let loopback = stream.peer_addr().is_ok_and(|peer| peer.ip().is_loopback());
        if !loopback {
            continue;
        }
        let before = shared.active.fetch_add(1, Ordering::AcqRel);
        if before >= CONNECTIONS_MAX && !shared.guests.send_away() {
            shared.active.fetch_sub(1, Ordering::AcqRel);
            refuse(stream, 503);
            continue;
        }
        shared.guests.enter(id, &stream);
        // The queue is full while the threads start or are slow to take a connection.
        if let Err(TrySendError::Full((_, stream)) | TrySendError::Disconnected((_, stream))) =
            sender.try_send((id, stream))
        {
            shared.guests.leave(id);
            shared.active.fetch_sub(1, Ordering::AcqRel);
            refuse(stream, 503);
        }
    }
}

fn work(shared: &Shared, receiver: &Mutex<Receiver<(u64, TcpStream)>>) {
    // The loop ends when the accepting thread drops its sender.
    loop {
        let next = lock(receiver).recv();
        let Ok((id, stream)) = next else {
            break;
        };
        if let Ok(connection) = Connection::new(stream) {
            serve(shared, connection, id);
        }
        shared.guests.leave(id);
        let before = shared.active.fetch_sub(1, Ordering::AcqRel);
        assert!(before > 0);
    }
}

fn serve(shared: &Shared, mut connection: Connection, id: u64) {
    let mut wait = GUEST_TIME;
    for _ in 0..REQUESTS_PER_CONNECTION_MAX {
        let head = match connection.read_head(wait, &shared.stop) {
            Ok(head) => head,
            Err(error) => return answer_error(connection, error),
        };
        if let Err(response) = admit(shared, &head) {
            return connection.close_with(&response);
        }
        if head.path != PROVE_PATH {
            shared.guests.leave(id);
            wait = IDLE_TIME;
        }
        if expects_continue(&head) && connection.write_continue().is_err() {
            return;
        }
        let body = match connection.read_body(&head, &shared.stop) {
            Ok(body) => body,
            Err(error) => return answer_error(connection, error),
        };
        let call = Call {
            client: &shared.client,
            permissions: shared.permissions(),
            folders: shared.folders(),
            develop: shared.develop(),
            stop: &shared.stop,
            gone: &|| connection.client_gone(),
            head: &head,
            disk: shared.disk.as_ref(),
            running: &shared.running,
        };
        let answered = if head.path == PROVE_PATH {
            Some(prove(shared, &body))
        } else {
            protocol::handle(&call, &body)
        };
        let Some(response) = answered else {
            return connection.close();
        };
        if !head.keep_alive {
            return connection.close_with(&response);
        }
        if connection.write(&response, true).is_err() {
            return;
        }
    }
    connection.close();
}

/// Answers one whole request that is held in memory, as the server answers it on a socket.
pub fn answer_bytes(shared: &Shared, bytes: &[u8]) -> Vec<u8> {
    let response = match answer_whole(shared, bytes) {
        Ok(Some(response)) => response,
        Ok(None) => return Vec::new(),
        Err(error) => {
            let status = error.status().unwrap_or(400);
            Response::text(status, crate::http::reason(status))
        }
    };
    crate::http::encode(&response, false)
}

fn answer_whole(shared: &Shared, bytes: &[u8]) -> Result<Option<Response>, ReadError> {
    let window = &bytes[..bytes.len().min(HEAD_BYTES_MAX + 4)];
    let Some(end) = find_head_end(window) else {
        let too_large = bytes.len() > HEAD_BYTES_MAX;
        return Err(if too_large {
            ReadError::HeadTooLarge
        } else {
            ReadError::TimedOut
        });
    };
    let head = parse_head(&bytes[..end])?;
    if let Err(response) = admit(shared, &head) {
        return Ok(Some(response));
    }
    let body = &bytes[end + 4..];
    if body.len() < head.content_length {
        return Err(ReadError::TimedOut);
    }
    let call = Call {
        client: &shared.client,
        permissions: shared.permissions(),
        folders: shared.folders(),
        develop: shared.develop(),
        stop: &shared.stop,
        gone: &|| false,
        head: &head,
        disk: shared.disk.as_ref(),
        running: &shared.running,
    };
    let body = &body[..head.content_length];
    if head.path == PROVE_PATH {
        return Ok(Some(prove(shared, body)));
    }
    Ok(protocol::handle(&call, body))
}

/// Answers one JSON-RPC message with no HTTP around it, as a client of the earlier
/// protocol versions sends it.
pub fn answer_message(shared: &Shared, body: &[u8]) -> Option<Vec<u8>> {
    let head = Head {
        method: "POST".into(),
        path: "/mcp".into(),
        headers: Vec::new(),
        content_length: body.len(),
        keep_alive: false,
    };
    let call = Call {
        client: &shared.client,
        permissions: shared.permissions(),
        folders: shared.folders(),
        develop: shared.develop(),
        stop: &shared.stop,
        gone: &|| false,
        head: &head,
        disk: shared.disk.as_ref(),
        running: &shared.running,
    };
    protocol::handle(&call, body)
        .map(|response| response.body)
        .filter(|body| !body.is_empty())
}

fn answer_error(connection: Connection, error: ReadError) {
    if let Some(status) = error.status() {
        let response = Response::text(status, crate::http::reason(status));
        connection.close_with(&response);
    } else {
        connection.close();
    }
}

fn expects_continue(head: &Head) -> bool {
    head.header("expect")
        .is_some_and(|value| value.eq_ignore_ascii_case("100-continue"))
}

/// Checks the address, the origin, the path, the token and the method.
fn admit(shared: &Shared, head: &Head) -> Result<(), Response> {
    if head.header_count("host") != 1 || !is_local_host(head.header("host"), shared.port) {
        return Err(Response::text(
            403,
            "The Host header must name this computer.",
        ));
    }
    if let Some(origin) = head.header("origin") {
        if !is_local_origin(origin, shared.port) {
            return Err(Response::text(403, "Requests from web pages are refused."));
        }
    }
    if head.path == PROVE_PATH {
        return admit_proof(head);
    }
    let path_token = match head.path.as_str() {
        "/mcp" => None,
        path => match path.strip_prefix("/mcp/") {
            Some(token) => Some(token),
            None => return Err(Response::text(404, "The MCP endpoint is /mcp.")),
        },
    };
    let bearer = head
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);
    let given = path_token.or(bearer).unwrap_or("");
    if !token::same(given, &shared.token()) {
        let mut response = Response::text(401, "The token is missing or wrong.");
        response
            .headers
            .push(("WWW-Authenticate", "Bearer realm=\"oxabl-schema\"".into()));
        return Err(response);
    }
    if head.method != "POST" {
        let mut response = Response::text(405, "Send MCP messages with POST.");
        response.headers.push(("Allow", "POST".into()));
        return Err(response);
    }
    let json = head
        .header("content-type")
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("application/json"));
    if !json {
        return Err(Response::text(415, "Send JSON."));
    }
    Ok(())
}

/// The path where a client checks that the server holds the token, before it sends it.
pub const PROVE_PATH: &str = "/prove";

fn admit_proof(head: &Head) -> Result<(), Response> {
    if head.method != "POST" {
        let mut response = Response::text(405, "Send the challenge with POST.");
        response.headers.push(("Allow", "POST".into()));
        return Err(response);
    }
    Ok(())
}

/// Answers a challenge: the body is a nonce, the answer is the proof that this server holds
/// the token.
fn prove(shared: &Shared, body: &[u8]) -> Response {
    let nonce = std::str::from_utf8(body).unwrap_or_default().trim();
    match token::proof(&shared.token(), shared.port, nonce) {
        Some(proof) => Response::text(200, &proof),
        None => Response::text(400, "Send a nonce of 64 hexadecimal characters."),
    }
}

fn is_local_host(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    let (name, given_port) = split_port(host);
    let port_ok = given_port.is_none_or(|given| given == port.to_string());
    port_ok && is_loopback_name(name)
}

fn is_local_origin(origin: &str, port: u16) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    let (name, given_port) = split_port(rest);
    given_port.is_some_and(|given| given == port.to_string()) && is_loopback_name(name)
}

fn split_port(host: &str) -> (&str, Option<&str>) {
    if let Some(rest) = host.strip_prefix('[') {
        let Some((name, after)) = rest.split_once(']') else {
            return (host, None);
        };
        return (name, after.strip_prefix(':'));
    }
    match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    }
}

fn is_loopback_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "::1"
}
