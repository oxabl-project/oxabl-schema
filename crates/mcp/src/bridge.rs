//! A bridge for clients that speak MCP over standard input and output only.
//!
//! Each line of input is one message, which the bridge sends to a running
//! server over HTTP. Each answer is one line of output.

use std::collections::HashMap;
use std::io::{BufRead, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::http::BODY_BYTES_MAX;
use crate::protocol::{COMMAND_TIME_MAX, DURABLE_TOOLS};
use crate::server::PROVE_PATH;
use crate::{base64, token};

/// The most requests that wait for the server at once.
pub const IN_FLIGHT_MAX: usize = 8;
/// The most bytes of one answer of the server.
pub const ANSWER_BYTES_MAX: usize = 64 * 1024 * 1024;

const CONNECT_TIME: Duration = Duration::from_secs(3);
const HEAD_BYTES_MAX: usize = 16 * 1024;
/// How soon a request that the client took back is hung up on.
const CANCEL_TIME: Duration = Duration::from_millis(50);
const READ_CHUNK_BYTES: usize = 16 * 1024;

pub struct BridgeOptions {
    /// The address of the server, such as `http://127.0.0.1:7431/mcp`.
    pub url: String,
    pub token: String,
}

type Output = Arc<Mutex<Box<dyn Write + Send>>>;

struct Target {
    address: SocketAddr,
    host: String,
    path: String,
    token: String,
}

struct Shared {
    target: Target,
    output: Output,
    /// The version that `initialize` agreed, for clients of the older protocol.
    legacy_version: Mutex<Option<String>>,
    /// The requests that have no answer yet, and whether the client took them back.
    in_flight: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Whether the server at the address proved that it holds the token.
    proven: AtomicBool,
}

/// A place among the requests that wait for the server, given back when dropped.
struct Permit(SyncSender<()>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.try_send(()).ok();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs until the input ends, then waits for the answers that are owed.
///
/// # Errors
///
/// When the address is not a loopback HTTP address, or the input fails.
pub fn run(
    options: &BridgeOptions,
    mut input: impl BufRead,
    output: Box<dyn Write + Send>,
) -> std::io::Result<()> {
    let target = parse_url(&options.url, &options.token)?;
    let shared = Arc::new(Shared {
        target,
        output: Arc::new(Mutex::new(output)),
        legacy_version: Mutex::new(None),
        in_flight: Mutex::new(HashMap::new()),
        proven: AtomicBool::new(false),
    });
    let (free, permits) = sync_channel::<()>(IN_FLIGHT_MAX);
    for _ in 0..IN_FLIGHT_MAX {
        free.try_send(()).ok();
    }
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut input)
            .take(u64::try_from(BODY_BYTES_MAX).unwrap_or(u64::MAX))
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        if line.last() != Some(&b'\n') && line.len() >= BODY_BYTES_MAX {
            write_line(
                &shared.output,
                &error_message(&Value::Null, "The message is too large."),
            );
            break;
        }
        let Some(message) = parse_line(&shared, &line) else {
            continue;
        };
        if permits.recv().is_err() {
            break;
        }
        let worker = Arc::clone(&shared);
        let permit = Permit(free.clone());
        let body = line.clone();
        let id = message.get("id").cloned();
        let cancelled = Arc::new(AtomicBool::new(false));
        if let Some(id) = &id {
            lock(&shared.in_flight).insert(id.to_string(), Arc::clone(&cancelled));
        }
        let spawned = std::thread::Builder::new().spawn(move || {
            let _permit = permit;
            forward(&worker, &message, &body, &cancelled);
        });
        if let (Err(error), Some(id)) = (spawned, id) {
            let text = format!("The bridge could not start a thread: {error}.");
            write_line(&shared.output, &error_message(&id, &text));
        }
    }
    for _ in 0..IN_FLIGHT_MAX {
        if permits.recv().is_err() {
            break;
        }
    }
    Ok(())
}

fn parse_line(shared: &Shared, line: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(line).ok().map(str::trim);
    if text.is_some_and(str::is_empty) {
        return None;
    }
    let message: Option<Value> = text.and_then(|text| serde_json::from_str(text).ok());
    let Some(message) = message.filter(Value::is_object) else {
        let error = json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32700, "message": "The line is not a JSON-RPC message." },
        });
        write_line(&shared.output, &error);
        return None;
    };
    if message.get("method").and_then(Value::as_str) == Some("notifications/cancelled") {
        let id = message.pointer("/params/requestId").map(Value::to_string);
        if let Some(cancelled) = id.and_then(|id| lock(&shared.in_flight).remove(&id)) {
            cancelled.store(true, Ordering::Release);
        }
        return None;
    }
    Some(message)
}

fn forward(shared: &Shared, message: &Value, body: &[u8], cancelled: &AtomicBool) {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let answer = post(shared, message, body, cancelled);
    let Some(id) = id else {
        return;
    };
    lock(&shared.in_flight).remove(&id.to_string());
    if cancelled.load(Ordering::Acquire) {
        return;
    }
    let reply = match answer {
        Ok((_, body)) if !body.is_empty() => serde_json::from_slice::<Value>(&body)
            .ok()
            .filter(|reply| reply.get("jsonrpc").is_some())
            .unwrap_or_else(|| error_message(&id, &answer_text(&body))),
        Ok((status, _)) => error_message(&id, &format!("The app answered HTTP {status}.")),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            error_message(&id, &error.to_string())
        }
        Err(error) => error_message(
            &id,
            &format!(
                "oxabl-schema does not answer at {}: {error}. Start the app or check the port.",
                shared.target.host
            ),
        ),
    };
    if method == "initialize" {
        if let Some(version) = reply
            .pointer("/result/protocolVersion")
            .and_then(Value::as_str)
        {
            *lock(&shared.legacy_version) = Some(version.to_string());
        }
    }
    write_line(&shared.output, &reply);
}

fn answer_text(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    text.chars().take(200).collect()
}

fn error_message(id: &Value, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": message } })
}

fn write_line(output: &Output, message: &Value) {
    let mut line = message.to_string();
    line.push('\n');
    let mut output = lock(output);
    output
        .write_all(line.as_bytes())
        .and_then(|()| output.flush())
        .ok();
}

fn post(
    shared: &Shared,
    message: &Value,
    body: &[u8],
    cancelled: &AtomicBool,
) -> std::io::Result<(u16, Vec<u8>)> {
    let target = &shared.target;
    if !shared.proven.load(Ordering::Acquire) {
        prove(target)?;
        shared.proven.store(true, Ordering::Release);
    }
    let mut stream = TcpStream::connect_timeout(&target.address, CONNECT_TIME)
        .inspect_err(|_| shared.proven.store(false, Ordering::Release))?;
    stream.set_read_timeout(Some(CANCEL_TIME))?;
    stream.set_write_timeout(Some(CONNECT_TIME))?;
    let head = request_head(shared, message, body.len());
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let durable = message.get("method").and_then(Value::as_str) == Some("tools/call")
        && message
            .pointer("/params/name")
            .and_then(Value::as_str)
            .is_some_and(|name| DURABLE_TOOLS.contains(&name));
    read_response(&mut stream, cancelled, durable)
}

/// The most bytes of the answer to a challenge.
const PROOF_BYTES_MAX: usize = 4096;

/// Checks that the server at the address holds the token, without sending it: the server
/// hashes a fresh nonce and its port with the token as the key.
fn prove(target: &Target) -> std::io::Result<()> {
    let nonce = token::nonce()?;
    let mut stream = TcpStream::connect_timeout(&target.address, CONNECT_TIME)?;
    stream.set_read_timeout(Some(CONNECT_TIME))?;
    stream.set_write_timeout(Some(CONNECT_TIME))?;
    let request = format!(
        "POST {PROVE_PATH} HTTP/1.1\r\nHost: {}\r\nContent-Type: text/plain\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{nonce}",
        target.host,
        nonce.len()
    );
    stream.write_all(request.as_bytes())?;
    let mut answer = Vec::new();
    (&mut stream)
        .take(u64::try_from(PROOF_BYTES_MAX).unwrap_or(u64::MAX))
        .read_to_end(&mut answer)?;
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or_default();
    let expected = token::proof(&target.token, target.address.port(), &nonce);
    let proven = head.starts_with("HTTP/1.1 200 ") && expected.as_deref() == Some(body.trim());
    if proven {
        return Ok(());
    }
    Err(std::io::Error::new(
        ErrorKind::PermissionDenied,
        format!(
            "The program at {} is not the oxabl-schema of this person, so the bridge did not \
             send the token. Start the app, or give --url with the address in Settings.",
            target.host
        ),
    ))
}

fn request_head(shared: &Shared, message: &Value, length: usize) -> String {
    let target = &shared.target;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let mut head = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         Content-Length: {length}\r\nConnection: close\r\n",
        target.path, target.host, target.token
    );
    let modern = message
        .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
        .and_then(Value::as_str)
        .map(str::to_string);
    let version = modern.or_else(|| lock(&shared.legacy_version).clone());
    if let Some(version) = version.filter(|_| method != "initialize") {
        head.push_str(&format!(
            "MCP-Protocol-Version: {}\r\n",
            base64::to_header_value(&version)
        ));
    }
    if !method.is_empty() {
        head.push_str(&format!(
            "Mcp-Method: {}\r\n",
            base64::to_header_value(method)
        ));
    }
    let name = match method {
        "tools/call" | "prompts/get" => message.pointer("/params/name"),
        "resources/read" => message.pointer("/params/uri"),
        _ => None,
    };
    if let Some(name) = name.and_then(Value::as_str) {
        head.push_str(&format!("Mcp-Name: {}\r\n", base64::to_header_value(name)));
    }
    head.push_str("\r\n");
    head
}

/// Reads until the server closes, the limit, the deadline, or the client takes the request back.
/// A command that changes a database has no deadline.
fn read_all(
    stream: &mut TcpStream,
    cancelled: &AtomicBool,
    durable: bool,
) -> std::io::Result<Vec<u8>> {
    let deadline = Instant::now() + COMMAND_TIME_MAX + CONNECT_TIME;
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; READ_CHUNK_BYTES];
    while bytes.len() < ANSWER_BYTES_MAX + HEAD_BYTES_MAX {
        if cancelled.load(Ordering::Acquire) {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if !durable && Instant::now() >= deadline {
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}

fn read_response(
    stream: &mut TcpStream,
    cancelled: &AtomicBool,
    durable: bool,
) -> std::io::Result<(u16, Vec<u8>)> {
    let mut bytes = read_all(stream, cancelled, durable)?;
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not an HTTP answer");
    let end = bytes
        .windows(4)
        .position(|four| four == b"\r\n\r\n")
        .ok_or_else(invalid)?;
    let head = std::str::from_utf8(&bytes[..end]).map_err(|_| invalid())?;
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse::<u16>().ok())
        .ok_or_else(invalid)?;
    let content_length = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse::<usize>().ok())
            .flatten()
    });
    let mut body = bytes.split_off(end + 4);
    if let Some(length) = content_length {
        body.truncate(length);
    }
    Ok((status, body))
}

fn parse_url(url: &str, token: &str) -> std::io::Result<Target> {
    let invalid =
        |message: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, message.to_string());
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| invalid("The address must start with http://."))?;
    let (host, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/mcp"),
    };
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let loopback = matches!(name, "127.0.0.1" | "localhost" | "[::1]");
    if !loopback {
        return Err(invalid("The address must be on this computer."));
    }
    let mut addresses: Vec<SocketAddr> = host
        .to_socket_addrs()?
        .filter(|address| address.ip().is_loopback())
        .collect();
    addresses.sort_by_key(|address| !address.is_ipv4());
    let address = *addresses
        .first()
        .ok_or_else(|| invalid("The address has no port."))?;
    Ok(Target {
        address,
        host: host.to_string(),
        path: path.to_string(),
        token: token.to_string(),
    })
}
