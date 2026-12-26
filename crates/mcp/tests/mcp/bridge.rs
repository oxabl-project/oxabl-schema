//! The stdio bridge, against the real server and against a stand-in that records what the
//! bridge sends.

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use oxabl_schema_mcp::bridge::{self, BridgeOptions, IN_FLIGHT_MAX};
use oxabl_schema_mcp::token;
use serde_json::{Value, json};

use crate::common::{MODERN, Must, NONE, TOKEN, shop};

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        lock(&self.0).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Pipe {
    receiver: Receiver<Vec<u8>>,
    pending: Vec<u8>,
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.receiver.recv() {
                Ok(bytes) => self.pending = bytes,
                Err(_) => return Ok(0),
            }
        }
        let count = buffer.len().min(self.pending.len());
        buffer[..count].copy_from_slice(&self.pending[..count]);
        self.pending.drain(..count);
        Ok(count)
    }
}

/// A bridge that runs in a thread, fed by lines and read line by line.
struct Session {
    input: Option<SyncSender<Vec<u8>>>,
    output: Arc<Mutex<Vec<u8>>>,
    taken: usize,
    thread: Option<JoinHandle<()>>,
    done: Receiver<std::io::Result<()>>,
}

impl Session {
    fn start(url: &str) -> Session {
        let (input, receiver) = sync_channel(64);
        let output = Arc::new(Mutex::new(Vec::new()));
        let options = BridgeOptions {
            url: url.into(),
            token: TOKEN.into(),
        };
        let writer = Lines(Arc::clone(&output));
        let (finished, done) = sync_channel(1);
        let thread = std::thread::spawn(move || {
            let reader = BufReader::new(Pipe {
                receiver,
                pending: Vec::new(),
            });
            finished
                .send(bridge::run(&options, reader, Box::new(writer)))
                .ok();
        });
        Session {
            input: Some(input),
            output,
            taken: 0,
            thread: Some(thread),
            done,
        }
    }

    fn send(&self, message: &Value) {
        self.send_bytes(format!("{message}\n").as_bytes());
    }

    fn send_bytes(&self, bytes: &[u8]) {
        self.input
            .as_ref()
            .must("an open input")
            .send(bytes.to_vec())
            .must("the input is read");
    }

    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8_lossy(&lock(&self.output)).into_owned();
        text.lines().map(str::to_string).collect()
    }

    fn receive(&mut self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let lines = self.lines();
            if lines.len() > self.taken {
                self.taken += 1;
                return serde_json::from_str(&lines[self.taken - 1]).must("a JSON line");
            }
            assert!(Instant::now() < deadline, "no answer from the bridge");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn quiet_for(&self, time: Duration) -> bool {
        std::thread::sleep(time);
        self.lines().len() == self.taken
    }

    fn finish(mut self) -> (Vec<Value>, std::io::Result<()>) {
        drop(self.input.take());
        let result = self
            .done
            .recv_timeout(Duration::from_secs(10))
            .must("the bridge ends in time");
        self.thread
            .take()
            .must("the thread")
            .join()
            .must("the thread ends");
        let ended = String::from_utf8_lossy(&lock(&self.output)).into_owned();
        let lines = ended
            .lines()
            .map(|line| serde_json::from_str(line).must("a JSON line"))
            .collect();
        (lines, result)
    }
}

#[derive(Clone)]
struct Captured {
    head: String,
    body: String,
    /// Whether the server proved the token on the same connection before.
    proven: bool,
}

impl Captured {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    }
}

type Responder = Box<dyn Fn(&Captured) -> Option<(u16, String)> + Send + Sync>;

/// A server that records each request and answers as it is told.
struct Upstream {
    host: String,
    captured: Arc<Mutex<Vec<Captured>>>,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    hung_up: Arc<AtomicUsize>,
    open: Arc<AtomicBool>,
    /// Whether it answers a challenge as a server with the token does.
    honest: Arc<AtomicBool>,
    /// The challenges that it got.
    challenges: Arc<AtomicUsize>,
}

fn read_request(stream: &mut TcpStream) -> Option<Captured> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break end;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|line| {
            line.to_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().to_string())
        })
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    while bytes.len() < end + 4 + length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
        }
    }
    let body = String::from_utf8_lossy(&bytes[end + 4..end + 4 + length]).into_owned();
    Some(Captured {
        head,
        body,
        proven: false,
    })
}

fn port_of(host: &str) -> u16 {
    let port = host.rsplit(':').next().and_then(|port| port.parse().ok());
    port.must("a port")
}

/// Answers a challenge with the proof of the token, or with a wrong one.
fn answer_challenge(stream: &mut TcpStream, request: &Captured, port: u16, honest: bool) {
    let proof = token::proof(TOKEN, port, request.body.trim())
        .filter(|_| honest)
        .unwrap_or_else(|| "0".repeat(64));
    // The last characters of the proof come later, as a network can deliver them.
    let (first, rest) = proof.split_at(60);
    let text = format!("HTTP/1.1 200 OK\r\nContent-Length: 64\r\n\r\n{first}");
    stream.write_all(text.as_bytes()).ok();
    std::thread::sleep(Duration::from_millis(20));
    stream.write_all(rest.as_bytes()).ok();
}

fn gone(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0_u8; 1];
    let result = stream.peek(&mut byte);
    stream.set_nonblocking(false).ok();
    match result {
        Ok(count) => count == 0,
        Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
    }
}

/// Answers the challenges of a connection and gives the request that follows them.
fn after_challenges(
    stream: &mut TcpStream,
    port: u16,
    honest: &AtomicBool,
    challenges: &AtomicUsize,
) -> Option<Captured> {
    let mut proven = false;
    loop {
        let mut request = read_request(stream)?;
        if !request.head.starts_with("POST /prove ") {
            request.proven = proven;
            return Some(request);
        }
        challenges.fetch_add(1, Ordering::SeqCst);
        proven = honest.load(Ordering::SeqCst);
        answer_challenge(stream, &request, port, proven);
        if request.header("Connection").as_deref() == Some("close") {
            return None;
        }
    }
}

impl Upstream {
    fn start(responder: Responder, gated: bool) -> Upstream {
        let listener = TcpListener::bind("127.0.0.1:0").must("a listener");
        let host = listener.local_addr().must("an address").to_string();
        let upstream = Upstream {
            host,
            captured: Arc::new(Mutex::new(Vec::new())),
            active: Arc::new(AtomicUsize::new(0)),
            peak: Arc::new(AtomicUsize::new(0)),
            hung_up: Arc::new(AtomicUsize::new(0)),
            open: Arc::new(AtomicBool::new(!gated)),
            honest: Arc::new(AtomicBool::new(true)),
            challenges: Arc::new(AtomicUsize::new(0)),
        };
        let port = port_of(&upstream.host);
        let responder: Arc<Responder> = Arc::new(responder);
        let shared = (
            Arc::clone(&upstream.captured),
            Arc::clone(&upstream.active),
            Arc::clone(&upstream.peak),
            Arc::clone(&upstream.hung_up),
            Arc::clone(&upstream.open),
            (
                Arc::clone(&upstream.honest),
                Arc::clone(&upstream.challenges),
            ),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (captured, active, peak, hung_up, open, (honest, challenges)) = shared.clone();
                let responder = Arc::clone(&responder);
                std::thread::spawn(move || {
                    let served = after_challenges(&mut stream, port, &honest, &challenges);
                    let Some(request) = served else {
                        return;
                    };
                    lock(&captured).push(request.clone());
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    let answer = responder(&request);
                    let mut hung = false;
                    while !open.load(Ordering::SeqCst) || answer.is_none() {
                        if gone(&stream) {
                            hung = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if hung {
                        hung_up.fetch_add(1, Ordering::SeqCst);
                    } else if let Some((status, body)) = answer {
                        let text = format!(
                            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        stream.write_all(text.as_bytes()).ok();
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        upstream
    }

    fn url(&self) -> String {
        format!("http://{}/mcp", self.host)
    }

    fn requests(&self) -> Vec<Captured> {
        lock(&self.captured).clone()
    }

    fn wait_for(&self, count: usize) -> Vec<Captured> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.requests().len() < count {
            assert!(
                Instant::now() < deadline,
                "the upstream got {} requests",
                self.requests().len()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.requests()
    }
}

fn echo() -> Responder {
    Box::new(|request| {
        let message: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
        let reply = json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "protocolVersion": "2025-06-18" } });
        Some((200, reply.to_string()))
    })
}

#[test]
fn a_stdio_client_works_through_the_bridge_as_over_http() {
    let rig = shop(NONE);
    let mut session = Session::start(&rig.server.url());
    session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-11-25" } }));
    assert_eq!(session.receive()["result"]["protocolVersion"], "2025-11-25");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    session.send(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "project" } }));
    let answer = session.receive();
    assert_eq!(answer["id"], 2);
    assert_eq!(
        answer["result"]["structuredContent"]["result"]["table_count"],
        2
    );
    let modern = json!({ "jsonrpc": "2.0", "id": "three", "method": "server/discover", "params": { "_meta": {
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {} } } });
    session.send(&modern);
    let answer = session.receive();
    assert_eq!(answer["id"], "three");
    assert_eq!(answer["result"]["supportedVersions"][0], MODERN);
    assert!(
        session.quiet_for(Duration::from_millis(100)),
        "the notification has no answer"
    );
    let (_, result) = session.finish();
    assert!(result.is_ok());
}

/// Sends a message, waits for its answer, and gives back the request that the upstream got.
fn ask(session: &mut Session, upstream: &Upstream, message: &Value) -> Captured {
    let before = upstream.requests().len();
    session.send(message);
    session.receive();
    upstream.wait_for(before + 1)[before].clone()
}

fn call(id: u64, method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

#[test]
fn the_bridge_names_itself_in_the_headers_the_server_checks() {
    let upstream = Upstream::start(echo(), false);
    let mut session = Session::start(&upstream.url());
    let hello = call(1, "initialize", &json!({}));
    let first = ask(&mut session, &upstream, &hello);
    let host = upstream.host.as_str();
    assert_eq!(first.head.lines().next(), Some("POST /mcp HTTP/1.1"));
    assert_eq!(first.header("Host").as_deref(), Some(host));
    assert_eq!(
        first.header("Authorization"),
        Some(format!("Bearer {TOKEN}"))
    );
    assert_eq!(
        first.header("Content-Type").as_deref(),
        Some("application/json")
    );
    let accept = "application/json, text/event-stream";
    assert_eq!(first.header("Accept").as_deref(), Some(accept));
    assert_eq!(first.header("Connection").as_deref(), Some("close"));
    assert_eq!(
        first.header("Content-Length"),
        Some(first.body.len().to_string())
    );
    assert_eq!(first.header("Mcp-Method").as_deref(), Some("initialize"));
    assert_eq!(
        first.header("MCP-Protocol-Version"),
        None,
        "none before one is agreed"
    );
    assert_eq!(first.header("Mcp-Name"), None);
    assert_eq!(
        serde_json::from_str::<Value>(&first.body).must("the body"),
        hello
    );

    let named = call(2, "tools/call", &json!({ "name": "project" }));
    let second = ask(&mut session, &upstream, &named);
    let agreed = second.header("MCP-Protocol-Version");
    assert_eq!(
        agreed.as_deref(),
        Some("2025-06-18"),
        "the version that initialize agreed"
    );
    assert_eq!(second.header("Mcp-Method").as_deref(), Some("tools/call"));
    assert_eq!(second.header("Mcp-Name").as_deref(), Some("project"));
    session.finish().1.must("the bridge ends");
}

#[test]
fn the_name_of_a_call_a_prompt_or_a_resource_goes_in_a_header() {
    let upstream = Upstream::start(echo(), false);
    let mut session = Session::start(&upstream.url());
    let mut name = |method: &str, params: Value| {
        let request = ask(&mut session, &upstream, &call(1, method, &params));
        (request.header("Mcp-Name"), request.header("Mcp-Method"))
    };
    let some = |text: &str| Some(text.to_string());
    let read = json!({ "uri": "oxabl-schema://project" });
    assert_eq!(
        name("resources/read", read).0,
        some("oxabl-schema://project")
    );
    assert_eq!(
        name("prompts/get", json!({ "name": "review_schema" })).0,
        some("review_schema")
    );
    assert_eq!(
        name("tools/call", json!({ "name": "\u{e9}" })).0,
        some("=?base64?w6k=?=")
    );
    assert_eq!(name("tools/call", json!({ "name": 5 })).0, None);
    assert_eq!(
        name("tools/call", json!({ "name": "" })).0,
        some("=?base64??=")
    );
    assert_eq!(name("tools/call", json!({ "name": "x?=" })).0, some("x?="));
    assert_eq!(
        name("tools/call", json!({ "name": "=?base64?x" })).0,
        some("=?base64?x")
    );
    assert_eq!(
        name("tools/call", json!({ "name": " x" })).0,
        some("=?base64?IHg=?=")
    );
    assert_eq!(
        name("tools/call", json!({ "name": "=?base64?eA==?=" })).0,
        some("=?base64?PT9iYXNlNjQ/ZUE9PT89?=")
    );
    let list = name("tools/list", json!({}));
    assert_eq!(
        list,
        (None, some("tools/list")),
        "only calls, prompts and reads have a name"
    );
    let modern = json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN } });
    let request = ask(&mut session, &upstream, &call(8, "tools/list", &modern));
    assert_eq!(
        request.header("MCP-Protocol-Version").as_deref(),
        Some(MODERN)
    );
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let notification = upstream.wait_for(12)[11].clone();
    assert_eq!(
        notification.header("Mcp-Method").as_deref(),
        Some("notifications/initialized")
    );
    let no_method = json!({ "jsonrpc": "2.0", "id": 9, "params": {} });
    assert_eq!(
        ask(&mut session, &upstream, &no_method).header("Mcp-Method"),
        None
    );
    session.finish().1.must("the bridge ends");
}

#[test]
fn the_address_decides_the_path_and_the_host_of_each_request() {
    let upstream = Upstream::start(echo(), false);
    let port = upstream.host.rsplit(':').next().must("a port").to_string();
    for (url, path, host) in [
        (
            format!("http://127.0.0.1:{port}"),
            "/mcp".to_string(),
            format!("127.0.0.1:{port}"),
        ),
        (
            format!("http://localhost:{port}/mcp"),
            "/mcp".into(),
            format!("localhost:{port}"),
        ),
        (
            format!("http://127.0.0.1:{port}/mcp/{TOKEN}"),
            format!("/mcp/{TOKEN}"),
            format!("127.0.0.1:{port}"),
        ),
    ] {
        let mut session = Session::start(&url);
        session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
        assert_eq!(session.receive()["id"], 1);
        let seen = upstream.requests().last().must("a request").clone();
        assert_eq!(
            seen.head.lines().next(),
            Some(format!("POST {path} HTTP/1.1").as_str()),
            "{url}"
        );
        assert_eq!(seen.header("Host"), Some(host), "{url}");
        session.finish().1.must("the bridge ends");
    }
}

#[test]
fn an_address_that_is_not_on_this_computer_is_refused_at_the_start() {
    let run = |url: &str| {
        let options = BridgeOptions {
            url: url.into(),
            token: TOKEN.into(),
        };
        let input = std::io::Cursor::new(Vec::new());
        bridge::run(
            &options,
            input,
            Box::new(Lines(Arc::new(Mutex::new(Vec::new())))),
        )
    };
    let message = |url: &str| -> String {
        match run(url) {
            Ok(()) => panic!("{url} was taken"),
            Err(error) => {
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{url}");
                error.to_string()
            }
        }
    };
    assert_eq!(
        message("https://127.0.0.1:7431/mcp"),
        "The address must start with http://."
    );
    assert_eq!(
        message("127.0.0.1:7431/mcp"),
        "The address must start with http://."
    );
    assert_eq!(
        message("http://example.com:7431/mcp"),
        "The address must be on this computer."
    );
    assert_eq!(
        message("http://192.168.1.2:7431/mcp"),
        "The address must be on this computer."
    );
    assert_eq!(
        message("http://127.0.0.1.example.com:7431"),
        "The address must be on this computer."
    );
    assert!(run("http://127.0.0.1").is_err(), "no port");
    assert!(
        run("http://127.0.0.1:7431").is_ok(),
        "an empty input ends at once"
    );
    assert!(run("http://localhost:7431/mcp").is_ok());
    assert!(run("http://[::1]:7431/mcp").is_ok());
}

#[test]
fn an_app_that_does_not_answer_gets_an_error_that_says_what_to_do() {
    let closed = TcpListener::bind("127.0.0.1:0")
        .must("a port")
        .local_addr()
        .must("an address");
    let mut session = Session::start(&format!("http://{closed}/mcp"));
    session.send(&json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" }));
    let answer = session.receive();
    assert_eq!(answer["id"], 4);
    assert_eq!(answer["error"]["code"], -32603);
    let message = answer["error"]["message"].as_str().must("a message");
    assert!(
        message.starts_with(&format!("oxabl-schema does not answer at {closed}: ")),
        "{message}"
    );
    assert!(
        message.ends_with(". Start the app or check the port."),
        "{message}"
    );
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert!(
        session.quiet_for(Duration::from_millis(200)),
        "a notification is not answered, even with an error"
    );
    session.finish().1.must("the bridge ends");
}

#[test]
fn what_the_app_answers_that_is_not_a_message_becomes_an_error_with_a_short_text() {
    let responder: Responder = Box::new(|request| {
        let message: Value = serde_json::from_str(&request.body).must("the body");
        match message["id"].as_u64() {
            Some(1) => Some((401, "The token is missing or wrong.".into())),
            Some(2) => Some((202, String::new())),
            Some(3) => Some((200, json!({ "result": 1 }).to_string())),
            Some(4) => Some((500, "x".repeat(500))),
            Some(5) => Some((
                200,
                "{\n  \"jsonrpc\": \"2.0\",\n  \"id\": 5,\n  \"result\": {}\n}".into(),
            )),
            _ => Some((200, "[]".into())),
        }
    });
    let upstream = Upstream::start(responder, false);
    let mut session = Session::start(&upstream.url());
    for id in 1..=6 {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
        let answer = session.receive();
        assert_eq!(answer["id"], id);
        let message = answer["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        match id {
            1 => assert_eq!(message, "The token is missing or wrong."),
            2 => assert_eq!(message, "The app answered HTTP 202."),
            3 => assert_eq!(message, "{\"result\":1}"),
            4 => assert_eq!(message, "x".repeat(200)),
            5 => assert_eq!(answer, json!({ "jsonrpc": "2.0", "id": 5, "result": {} })),
            _ => assert_eq!(message, "[]"),
        }
        if id != 5 {
            assert_eq!(answer["error"]["code"], -32603);
        }
    }
    assert!(session.lines().iter().all(|line| !line.contains('\n')));
    session.finish().1.must("the bridge ends");
}

#[test]
fn a_line_that_is_not_a_message_is_answered_and_the_next_one_still_works() {
    let upstream = Upstream::start(echo(), false);
    let mut session = Session::start(&upstream.url());
    for line in [
        &b"{"[..],
        b"[]",
        b"1",
        b"\"x\"",
        b"null",
        &[0xff, 0xfe, b'{'],
    ] {
        session.send_bytes(line);
        session.send_bytes(b"\n");
        let answer = session.receive();
        assert_eq!(answer["id"], Value::Null, "{line:?}");
        assert_eq!(answer["error"]["code"], -32700);
        assert_eq!(
            answer["error"]["message"],
            "The line is not a JSON-RPC message."
        );
    }
    session.send_bytes(b"\n  \n\t\n");
    session.send_bytes(b"   {\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"ping\"}  \r\n");
    assert_eq!(
        session.receive()["id"],
        8,
        "blank lines get no answer, and spaces around a message do not matter"
    );
    assert_eq!(upstream.requests().len(), 1);
    session.finish().1.must("the bridge ends");
}

#[test]
fn a_message_of_more_than_four_mebibytes_ends_the_bridge_with_an_error() {
    let upstream = Upstream::start(echo(), false);
    let mut session = Session::start(&upstream.url());
    let big = 4 * 1024 * 1024;
    let mut line =
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{\"x\":\"".to_vec();
    line.resize(big + 10, b'a');
    session.send_bytes(&line);
    let answer = session.receive();
    assert_eq!(answer["error"]["message"], "The message is too large.");
    let (lines, result) = session.finish();
    assert_eq!(lines.len(), 1);
    assert!(result.is_ok());
    assert!(upstream.requests().is_empty());

    let mut session = Session::start(&upstream.url());
    let mut exact =
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\",\"params\":{\"x\":\"".to_vec();
    let tail = b"\"}}\n";
    exact.resize(big - tail.len(), b'a');
    exact.extend_from_slice(tail);
    assert_eq!(exact.len(), big);
    session.send_bytes(&exact);
    assert_eq!(
        session.receive()["id"],
        2,
        "a message of exactly 4 MiB goes through"
    );
    session.finish().1.must("the bridge ends");
}

#[test]
fn at_most_eight_requests_wait_for_the_app_and_every_one_is_answered() {
    assert_eq!(IN_FLIGHT_MAX, 8);
    let upstream = Upstream::start(echo(), true);
    let mut session = Session::start(&upstream.url());
    for id in 1..=12 {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
    }
    upstream.wait_for(8);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        upstream.requests().len(),
        8,
        "the ninth waits for a free place"
    );
    assert_eq!(upstream.active.load(Ordering::SeqCst), 8);
    upstream.open.store(true, Ordering::SeqCst);
    let mut ids: Vec<u64> = (0..12)
        .map(|_| session.receive()["id"].as_u64().must("an id"))
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (1..=12).collect::<Vec<u64>>());
    assert_eq!(upstream.peak.load(Ordering::SeqCst), 8);
    session.finish().1.must("the bridge ends");
}

#[test]
fn the_bridge_waits_for_the_answers_it_owes_when_the_input_ends() {
    let upstream = Upstream::start(echo(), true);
    let session = Session::start(&upstream.url());
    session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
    upstream.wait_for(1);
    let opener = Arc::clone(&upstream.open);
    let gate = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        opener.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let (lines, result) = session.finish();
    assert!(started.elapsed() >= Duration::from_millis(250));
    assert!(result.is_ok());
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["id"], 1);
    gate.join().must("the gate");
}

#[test]
fn a_cancelled_request_is_hung_up_on_and_gets_no_answer() {
    let upstream = Upstream::start(echo(), true);
    let mut session = Session::start(&upstream.url());
    session.send(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "project" } }));
    session.send(&json!({ "jsonrpc": "2.0", "id": "six", "method": "tools/call", "params": { "name": "project" } }));
    upstream.wait_for(2);
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 5 } }));
    let deadline = Instant::now() + Duration::from_secs(10);
    while upstream.hung_up.load(Ordering::SeqCst) < 1 {
        assert!(Instant::now() < deadline, "the app saw no hang-up");
        std::thread::sleep(Duration::from_millis(10));
    }
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 99 } }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": {} }));
    assert!(
        session.quiet_for(Duration::from_millis(200)),
        "no answer for a cancelled request or a cancel"
    );
    assert_eq!(
        upstream.hung_up.load(Ordering::SeqCst),
        1,
        "only request 5 was cut off"
    );
    upstream.open.store(true, Ordering::SeqCst);
    assert_eq!(session.receive()["id"], "six");
    assert!(session.quiet_for(Duration::from_millis(200)));
    session.finish().1.must("the bridge ends");
}

#[test]
fn a_cancel_right_behind_its_request_is_never_lost() {
    let upstream = Upstream::start(echo(), true);
    let mut session = Session::start(&upstream.url());
    for id in 1..=40 {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
        session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }));
    }
    session.send(&json!({ "jsonrpc": "2.0", "id": "last", "method": "ping" }));
    upstream.open.store(true, Ordering::SeqCst);
    assert_eq!(session.receive()["id"], "last");
    assert!(session.quiet_for(Duration::from_millis(200)));
    session.finish().1.must("the bridge ends");
}

#[test]
fn the_token_goes_only_to_a_server_that_proves_it_holds_it() {
    let upstream = Upstream::start(echo(), false);
    upstream.honest.store(false, Ordering::SeqCst);
    let mut session = Session::start(&upstream.url());
    session.send(&call(1, "tools/list", &json!({})));
    let answer = session.receive();
    let message = answer["error"]["message"].as_str().must("a message");
    assert!(message.contains("did not send the token"), "{message}");
    let place = format!("The program at {} is not ", upstream.host);
    assert!(message.starts_with(&place), "{message}");
    session.send(&call(2, "tools/list", &json!({})));
    session.receive();
    assert!(upstream.requests().is_empty(), "no request with the token");
    assert_eq!(upstream.challenges.load(Ordering::SeqCst), 2);
    upstream.honest.store(true, Ordering::SeqCst);
    session.send(&call(3, "tools/list", &json!({})));
    assert_eq!(session.receive()["id"], 3);
    let sent = upstream.wait_for(1);
    assert_eq!(
        sent[0].header("authorization"),
        Some(format!("Bearer {TOKEN}"))
    );
    assert!(sent[0].proven, "the proof is of another connection");
    session.finish().1.must("the bridge ends");
}

#[test]
fn a_program_that_takes_the_port_after_a_proof_does_not_get_the_token() {
    let upstream = Upstream::start(echo(), false);
    let mut session = Session::start(&upstream.url());
    session.send(&call(1, "tools/list", &json!({})));
    assert_eq!(session.receive()["id"], 1);
    upstream.wait_for(1);
    upstream.honest.store(false, Ordering::SeqCst);
    session.send(&call(2, "tools/list", &json!({})));
    let answer = session.receive();
    let message = answer["error"]["message"].as_str().must("a message");
    assert!(message.contains("did not send the token"), "{message}");
    assert_eq!(
        upstream.requests().len(),
        1,
        "the new program got a request"
    );
    session.finish().1.must("the bridge ends");
}

/// A server that proves the token on a connection and closes it.
#[test]
fn a_proof_does_not_count_for_another_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").must("a listener");
    let host = listener.local_addr().must("an address").to_string();
    let heard = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().must("the challenge");
        let request = read_request(&mut stream).must("a request");
        answer_challenge(
            &mut stream,
            &request,
            port_of(&request.header("Host").must("a host")),
            true,
        );
        drop(stream);
        listener.set_nonblocking(true).must("no wait");
        std::thread::sleep(Duration::from_millis(300));
        let next = listener.accept().ok();
        next.and_then(|(mut stream, _)| {
            stream.set_nonblocking(false).must("a wait");
            read_request(&mut stream)
        })
    });
    let mut session = Session::start(&format!("http://{host}/mcp"));
    session.send(&call(1, "tools/list", &json!({})));
    assert!(session.receive()["error"].is_object());
    let next = heard.join().must("the server");
    assert!(next.is_none(), "a second connection got the token");
    session.finish().1.must("the bridge ends");
}

/// Proves the token, then cuts the connection off in the middle of the answer. The close resets the connection because most of the request is not read.
fn cut_off_the_answer(listener: &TcpListener) {
    let port = listener.local_addr().must("an address").port();
    let (mut stream, _) = listener.accept().must("the challenge");
    let request = read_request(&mut stream).must("a request");
    answer_challenge(&mut stream, &request, port, true);
    let mut seen = [0_u8; 4096];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let count = stream.peek(&mut seen).must("the request");
        if seen[..count].ends_with(b"}") || seen[..count].ends_with(b"}\n") {
            break;
        }
        assert!(Instant::now() < deadline, "the request is not whole");
        std::thread::sleep(Duration::from_millis(5));
    }
    stream.read_exact(&mut [0_u8; 1]).must("one byte");
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{")
        .must("a part of the answer");
}

#[test]
fn an_answer_that_is_cut_off_is_an_error_and_not_an_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").must("a listener");
    let host = listener.local_addr().must("an address").to_string();
    let server = std::thread::spawn(move || cut_off_the_answer(&listener));
    let mut session = Session::start(&format!("http://{host}/mcp"));
    session.send(&call(1, "tools/list", &json!({})));
    let answer = session.receive();
    let message = answer["error"]["message"].as_str().must("a message");
    let start = format!("oxabl-schema does not answer at {host}: ");
    assert!(message.starts_with(&start), "{message}");
    assert!(!message.contains("not an HTTP answer"), "{message}");
    server.join().must("the server ends");
    session.finish().1.must("the bridge ends");
}
