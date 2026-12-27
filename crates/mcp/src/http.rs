use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The most bytes of a request line and its headers.
pub const HEAD_BYTES_MAX: usize = 16 * 1024;
pub const HEADERS_MAX: usize = 64;
pub const BODY_BYTES_MAX: usize = 4 * 1024 * 1024;
/// The longest time from the first byte of a request to its last.
pub const REQUEST_TIME: Duration = Duration::from_secs(10);
/// The longest time that a connection waits before it sent the token.
pub const GUEST_TIME: Duration = Duration::from_secs(5);
/// The longest time that a kept connection waits for its next request.
pub const IDLE_TIME: Duration = Duration::from_secs(30);
pub const WRITE_TIME: Duration = Duration::from_secs(10);
/// How often a waiting thread looks at the stop flag.
pub const POLL: Duration = Duration::from_millis(100);

const READ_CHUNK_BYTES: usize = 16 * 1024;
const LINGER_TIME: Duration = Duration::from_millis(500);
const LINGER_BYTES_MAX: usize = 1024 * 1024;

pub struct Head {
    pub method: String,
    pub path: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub content_length: usize,
    pub keep_alive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// The client closed, the server stops, or the socket failed: no answer.
    Closed,
    TimedOut,
    HeadTooLarge,
    BodyTooLarge,
    LengthRequired,
    Malformed,
}

pub struct Response {
    pub status: u16,
    pub content_type: Option<&'static str>,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// One client connection and the bytes it sent ahead.
pub struct Connection {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Head {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        assert!(name.bytes().all(|byte| !byte.is_ascii_uppercase()));
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[must_use]
    pub fn header_count(&self, name: &str) -> usize {
        self.headers.iter().filter(|(key, _)| key == name).count()
    }
}

impl ReadError {
    /// The status that answers the error, or `None` to close without one.
    #[must_use]
    pub fn status(self) -> Option<u16> {
        match self {
            ReadError::Closed => None,
            ReadError::TimedOut => Some(408),
            ReadError::HeadTooLarge => Some(431),
            ReadError::BodyTooLarge => Some(413),
            ReadError::LengthRequired => Some(411),
            ReadError::Malformed => Some(400),
        }
    }
}

impl Response {
    #[must_use]
    pub fn json(status: u16, body: Vec<u8>) -> Response {
        Response {
            status,
            content_type: Some("application/json"),
            headers: Vec::new(),
            body,
        }
    }

    #[must_use]
    pub fn text(status: u16, text: &str) -> Response {
        Response {
            status,
            content_type: Some("text/plain; charset=utf-8"),
            headers: Vec::new(),
            body: text.as_bytes().to_vec(),
        }
    }

    #[must_use]
    pub fn empty(status: u16) -> Response {
        Response {
            status,
            content_type: None,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

impl Connection {
    /// # Errors
    ///
    /// The error of the socket.
    pub fn new(stream: TcpStream) -> std::io::Result<Connection> {
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(WRITE_TIME))?;
        Ok(Connection {
            stream,
            buffer: Vec::with_capacity(READ_CHUNK_BYTES),
        })
    }

    /// Waits up to `wait` for the next request and reads its line and headers.
    ///
    /// # Errors
    ///
    /// [`ReadError`] when the request is not there, too slow or not valid.
    pub fn read_head(&mut self, wait: Duration, stop: &AtomicBool) -> Result<Head, ReadError> {
        let idle = Instant::now() + wait;
        if self.buffer.is_empty() {
            self.fill(idle, stop).map_err(|_| ReadError::Closed)?;
        }
        let deadline = Instant::now() + REQUEST_TIME;
        loop {
            if let Some(end) = find_head_end(&self.buffer) {
                let head = parse_head(&self.buffer[..end])?;
                self.buffer.drain(..end + 4);
                return Ok(head);
            }
            if self.buffer.len() > HEAD_BYTES_MAX {
                return Err(ReadError::HeadTooLarge);
            }
            self.fill(deadline, stop)?;
        }
    }

    /// Reads the body that `head` announces.
    ///
    /// # Errors
    ///
    /// [`ReadError`] when the body is too slow or the client goes away.
    pub fn read_body(&mut self, head: &Head, stop: &AtomicBool) -> Result<Vec<u8>, ReadError> {
        assert!(head.content_length <= BODY_BYTES_MAX);
        let deadline = Instant::now() + REQUEST_TIME;
        while self.buffer.len() < head.content_length {
            self.fill(deadline, stop)?;
        }
        let body: Vec<u8> = self.buffer.drain(..head.content_length).collect();
        assert_eq!(body.len(), head.content_length);
        Ok(body)
    }

    /// # Errors
    ///
    /// The error of the socket.
    pub fn write(&mut self, response: &Response, keep_alive: bool) -> std::io::Result<()> {
        let bytes = encode(response, keep_alive);
        self.stream.write_all(&bytes)?;
        self.stream.flush()
    }

    /// Answers and closes, with the input that is left unread.
    pub fn close_with(mut self, response: &Response) {
        if self.write(response, false).is_ok() {
            linger(&mut self.stream, LINGER_TIME);
        }
    }

    /// Closes a connection that has its answers, or that never asked. On Windows a socket that is
    /// only dropped can reset the connection, and the client loses what it did not read yet.
    pub fn close(mut self) {
        linger(&mut self.stream, LINGER_TIME);
    }

    /// # Errors
    ///
    /// The error of the socket.
    pub fn write_continue(&mut self) -> std::io::Result<()> {
        self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
    }

    /// Whether the client closed its side while the server works.
    #[must_use]
    pub fn client_gone(&self) -> bool {
        if self.stream.set_nonblocking(true).is_err() {
            return true;
        }
        let mut byte = [0_u8; 1];
        let gone = match self.stream.peek(&mut byte) {
            Ok(count) => count == 0,
            Err(error) => error.kind() != ErrorKind::WouldBlock,
        };
        self.stream.set_nonblocking(false).is_err() || gone
    }

    fn fill(&mut self, deadline: Instant, stop: &AtomicBool) -> Result<(), ReadError> {
        let mut chunk = [0_u8; READ_CHUNK_BYTES];
        loop {
            if stop.load(Ordering::Acquire) {
                return Err(ReadError::Closed);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ReadError::TimedOut);
            }
            let wait = deadline.saturating_duration_since(now).min(POLL);
            if self.stream.set_read_timeout(Some(wait)).is_err() {
                return Err(ReadError::Closed);
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(ReadError::Closed),
                Ok(count) => {
                    self.buffer.extend_from_slice(&chunk[..count]);
                    return Ok(());
                }
                Err(error) if waits(error.kind()) => {}
                Err(_) => return Err(ReadError::Closed),
            }
        }
    }
}

/// Writes a short answer on a connection that the server does not serve.
pub fn refuse(mut stream: TcpStream, status: u16) {
    if stream.set_write_timeout(Some(POLL)).is_err() {
        return;
    }
    let response = Response::text(status, reason(status));
    if stream.write_all(&encode(&response, false)).is_ok() {
        linger(&mut stream, POLL);
    }
}

/// Closes the sending side, then reads what the client still sends for a moment,
/// so that the answer is not lost to a reset.
pub fn linger(stream: &mut TcpStream, time: Duration) {
    if stream.shutdown(std::net::Shutdown::Write).is_err() {
        return;
    }
    let deadline = Instant::now() + time;
    let mut chunk = [0_u8; READ_CHUNK_BYTES];
    let mut read = 0_usize;
    while read < LINGER_BYTES_MAX {
        let now = Instant::now();
        if now >= deadline || stream.set_read_timeout(Some(deadline - now)).is_err() {
            return;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(count) => read += count,
        }
    }
}

fn waits(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

pub fn find_head_end(buffer: &[u8]) -> Option<usize> {
    let window = buffer.len().min(HEAD_BYTES_MAX + 4);
    buffer[..window]
        .windows(4)
        .position(|four| four == b"\r\n\r\n")
}

pub fn parse_head(bytes: &[u8]) -> Result<Head, ReadError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ReadError::Malformed)?;
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or(ReadError::Malformed)?;
    let mut words = first.split(' ');
    let method = words.next().ok_or(ReadError::Malformed)?;
    let target = words.next().ok_or(ReadError::Malformed)?;
    let version = words.next().ok_or(ReadError::Malformed)?;
    if words.next().is_some() || method.is_empty() || !target.starts_with('/') {
        return Err(ReadError::Malformed);
    }
    let http_11 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(ReadError::Malformed),
    };
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() == HEADERS_MAX {
            return Err(ReadError::HeadTooLarge);
        }
        headers.push(parse_header(line)?);
    }
    let path = target.split('?').next().unwrap_or(target).to_string();
    let mut head = Head {
        method: method.to_string(),
        path,
        headers,
        content_length: 0,
        keep_alive: false,
    };
    head.content_length = content_length(&head)?;
    let close = head
        .header("connection")
        .is_some_and(|value| value.eq_ignore_ascii_case("close"));
    head.keep_alive = http_11 && !close;
    Ok(head)
}

fn parse_header(line: &str) -> Result<(String, String), ReadError> {
    let (name, value) = line.split_once(':').ok_or(ReadError::Malformed)?;
    let token = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
    if !token {
        return Err(ReadError::Malformed);
    }
    let value = value.trim_matches([' ', '\t']);
    if value
        .bytes()
        .any(|byte| byte.is_ascii_control() && byte != b'\t')
    {
        return Err(ReadError::Malformed);
    }
    Ok((name.to_ascii_lowercase(), value.to_string()))
}

fn content_length(head: &Head) -> Result<usize, ReadError> {
    if head.header("transfer-encoding").is_some() {
        return Err(ReadError::LengthRequired);
    }
    if head.header_count("content-length") > 1 {
        return Err(ReadError::Malformed);
    }
    let Some(value) = head.header("content-length") else {
        if head.method == "POST" {
            return Err(ReadError::LengthRequired);
        }
        return Ok(0);
    };
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ReadError::Malformed);
    }
    let length: u64 = value.parse().map_err(|_| ReadError::BodyTooLarge)?;
    let length = usize::try_from(length).map_err(|_| ReadError::BodyTooLarge)?;
    if length > BODY_BYTES_MAX {
        return Err(ReadError::BodyTooLarge);
    }
    Ok(length)
}

pub fn encode(response: &Response, keep_alive: bool) -> Vec<u8> {
    let mut text = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n",
        response.status,
        reason(response.status),
        response.body.len()
    );
    if let Some(content_type) = response.content_type {
        text.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    for (name, value) in &response.headers {
        assert!(!value.contains(['\r', '\n']));
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str(if keep_alive {
        "Connection: keep-alive\r\n\r\n"
    } else {
        "Connection: close\r\n\r\n"
    });
    let mut bytes = text.into_bytes();
    bytes.extend_from_slice(&response.body);
    bytes
}

#[must_use]
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}
