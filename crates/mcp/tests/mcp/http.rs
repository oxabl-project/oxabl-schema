//! The HTTP side: who may ask, how large and how slow a request may be, and how many clients
//! the server serves at once.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use oxabl_schema_mcp::{CONNECTIONS_MAX, Server, ServerOptions};
use serde_json::json;

use crate::common::{Answer, Must, NONE, TOKEN, exchange, exchange_within, post_bytes, shop};

const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
const JSON: (&str, &str) = ("Content-Type", "application/json");
const SLOW: Duration = Duration::from_secs(30);

fn answer_of(host: &str, path: &str, headers: &[(&str, &str)]) -> Answer {
    exchange(host, &post_bytes(path, headers, PING))
}

#[test]
fn only_the_right_token_gets_in() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let bearer = |value: &str| {
        let headers = [("Host", host), JSON, ("Authorization", value)];
        answer_of(host, "/mcp", &headers).status
    };
    let no_header = answer_of(host, "/mcp", &[("Host", host), JSON]);
    assert_eq!(no_header.status, 401);
    assert_eq!(
        no_header.header("WWW-Authenticate").as_deref(),
        Some("Bearer realm=\"oxabl-schema\"")
    );
    assert_eq!(bearer(&format!("Bearer {TOKEN}")), 200);
    assert_eq!(
        bearer(&format!("Bearer   {TOKEN}  ")),
        200,
        "spaces around are not part of it"
    );
    assert_eq!(bearer(TOKEN), 401, "no Bearer word");
    assert_eq!(bearer(&format!("bearer {TOKEN}")), 401);
    assert_eq!(bearer("Bearer "), 401);
    assert_eq!(bearer(&format!("Bearer {}", "0".repeat(64))), 401);
    let mut last_differs = TOKEN.to_string();
    last_differs.replace_range(63.., "e");
    assert_eq!(bearer(&format!("Bearer {last_differs}")), 401);
    let mut first_differs = TOKEN.to_string();
    first_differs.replace_range(..1, "1");
    assert_eq!(bearer(&format!("Bearer {first_differs}")), 401);
    assert_eq!(bearer(&format!("Bearer {}", &TOKEN[..63])), 401, "a prefix");
    assert_eq!(bearer(&format!("Bearer {TOKEN}0")), 401, "a longer one");
}

#[test]
fn the_token_may_be_in_the_path_instead() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let headers = [("Host", host), JSON];
    let status = |path: &str| answer_of(host, path, &headers).status;
    assert_eq!(status(&format!("/mcp/{TOKEN}")), 200);
    assert_eq!(status(&format!("/mcp/{TOKEN}?x=1")), 200);
    assert_eq!(status("/mcp/wrong"), 401);
    assert_eq!(status("/mcp/"), 401);
    assert_eq!(status("/mcp"), 401);
    assert_eq!(status("/other"), 404);
    assert_eq!(status("/mcpx"), 404);
    assert_eq!(status("/"), 404);
    let url = rig.server.url_with_token();
    assert_eq!(url, format!("http://{host}/mcp/{TOKEN}"));
    assert_eq!(rig.server.url(), format!("http://{host}/mcp"));
    let both = [("Host", host), JSON, ("Authorization", "Bearer nope")];
    assert_eq!(
        answer_of(host, &format!("/mcp/{TOKEN}"), &both).status,
        200,
        "the path decides first"
    );
}

#[test]
fn a_new_token_locks_the_old_one_out() {
    let rig = shop(NONE);
    let fresh = "f".repeat(64);
    rig.server.set_token(fresh.clone());
    assert_eq!(rig.post(&[], PING).status, 401);
    let headers = [
        ("Host", rig.host.as_str()),
        JSON,
        ("Authorization", &format!("Bearer {fresh}")),
    ];
    assert_eq!(answer_of(&rig.host, "/mcp", &headers).status, 200);
}

#[test]
fn a_token_that_is_not_valid_is_not_taken() {
    let rig = shop(NONE);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rig.server.set_token("short".into());
    }));
    assert!(result.is_err());
    assert_eq!(rig.post(&[], PING).status, 200, "the old token still works");
    let client = oxabl_schema_engine::Client::start(oxabl_schema_engine::Parts::real());
    for token in ["", "short", &"g".repeat(64), &"a".repeat(65)] {
        let options = ServerOptions {
            port: 0,
            token: token.to_string(),
            permissions: NONE,
        };
        match Server::start(client.clone(), options) {
            Ok(_) => panic!("{token} was taken"),
            Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput),
        }
    }
}

#[test]
fn only_this_computer_may_name_itself() {
    let rig = shop(NONE);
    let port = rig.server.port();
    let auth = rig.bearer();
    let status = |host: Option<&str>| {
        let mut headers = vec![JSON, ("Authorization", auth.as_str())];
        if let Some(host) = host {
            headers.push(("Host", host));
        }
        answer_of(&rig.host, "/mcp", &headers).status
    };
    assert_eq!(status(Some(&rig.host)), 200);
    assert_eq!(status(Some("localhost")), 200, "no port is fine");
    assert_eq!(status(Some("127.0.0.1")), 200);
    assert_eq!(status(Some(&format!("LocalHost:{port}"))), 200);
    assert_eq!(status(Some(&format!("[::1]:{port}"))), 200);
    assert_eq!(status(Some("[::1]")), 200);
    assert_eq!(status(None), 403);
    assert_eq!(status(Some("evil.example")), 403);
    assert_eq!(status(Some("evil.example:80")), 403);
    assert_eq!(status(Some(&format!("evil.example:{port}"))), 403);
    assert_eq!(
        status(Some(&format!("localhost:{}", port.wrapping_add(1)))),
        403
    );
    assert_eq!(status(Some(&format!("localhost.evil.example:{port}"))), 403);
    assert_eq!(status(Some("[::1")), 403);
    let twice = [
        ("Host", rig.host.as_str()),
        ("Host", rig.host.as_str()),
        JSON,
        ("Authorization", auth.as_str()),
    ];
    assert_eq!(answer_of(&rig.host, "/mcp", &twice).status, 403);
}

#[test]
fn a_web_page_is_refused() {
    let rig = shop(NONE);
    let port = rig.server.port();
    let auth = rig.bearer();
    let status = |origin: Option<&str>| {
        let mut headers = vec![
            ("Host", rig.host.as_str()),
            JSON,
            ("Authorization", auth.as_str()),
        ];
        if let Some(origin) = origin {
            headers.push(("Origin", origin));
        }
        answer_of(&rig.host, "/mcp", &headers).status
    };
    assert_eq!(status(None), 200);
    assert_eq!(status(Some(&format!("http://127.0.0.1:{port}"))), 200);
    assert_eq!(status(Some(&format!("http://localhost:{port}"))), 200);
    assert_eq!(status(Some(&format!("http://[::1]:{port}"))), 200);
    assert_eq!(status(Some("http://evil.example")), 403);
    assert_eq!(status(Some(&format!("http://evil.example:{port}"))), 403);
    assert_eq!(
        status(Some("http://127.0.0.1")),
        403,
        "the port is part of it"
    );
    assert_eq!(
        status(Some(&format!("http://127.0.0.1:{}", port.wrapping_add(1)))),
        403
    );
    assert_eq!(status(Some(&format!("https://127.0.0.1:{port}"))), 403);
    assert_eq!(status(Some("null")), 403);
    assert_eq!(status(Some("")), 403);
}

#[test]
fn only_json_posts_are_served() {
    let rig = shop(NONE);
    let auth = rig.bearer();
    let with_type = |content_type: Option<&str>| {
        let mut headers = vec![
            ("Host", rig.host.as_str()),
            ("Authorization", auth.as_str()),
        ];
        if let Some(content_type) = content_type {
            headers.push(("Content-Type", content_type));
        }
        answer_of(&rig.host, "/mcp", &headers).status
    };
    assert_eq!(with_type(Some("application/json")), 200);
    assert_eq!(with_type(Some("application/json; charset=utf-8")), 200);
    assert_eq!(with_type(Some("Application/JSON")), 200);
    assert_eq!(with_type(Some("text/plain")), 415);
    assert_eq!(with_type(Some("json")), 415);
    assert_eq!(with_type(None), 415);
    let get = format!(
        "GET /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {auth}\r\n\r\n",
        rig.host
    );
    let answer = exchange(&rig.host, get.as_bytes());
    assert_eq!(answer.status, 405);
    assert_eq!(answer.header("Allow").as_deref(), Some("POST"));
    let delete = get.replace("GET", "DELETE");
    assert_eq!(exchange(&rig.host, delete.as_bytes()).status, 405);
    let unauthorised = format!("GET /mcp HTTP/1.1\r\nHost: {}\r\n\r\n", rig.host);
    assert_eq!(
        exchange(&rig.host, unauthorised.as_bytes()).status,
        401,
        "who first, then how"
    );
}

#[test]
fn answers_say_what_they_hold() {
    let rig = shop(NONE);
    let answer = rig.post(&[], PING);
    assert_eq!(answer.status, 200);
    assert_eq!(answer.head.lines().next(), Some("HTTP/1.1 200 OK"));
    assert_eq!(
        answer.header("Content-Type").as_deref(),
        Some("application/json")
    );
    assert_eq!(answer.header("Cache-Control").as_deref(), Some("no-store"));
    assert_eq!(answer.header("Connection").as_deref(), Some("close"));
    assert_eq!(
        answer.header("Content-Length"),
        Some(answer.body.len().to_string())
    );
    let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let accepted = rig.post(&[], notification);
    assert_eq!(accepted.status, 202);
    assert_eq!(accepted.head.lines().next(), Some("HTTP/1.1 202 Accepted"));
    assert_eq!(accepted.header("Content-Type"), None);
    assert!(accepted.body.is_empty());
    let auth = rig.bearer();
    let headers = [
        ("Host", rig.host.as_str()),
        ("Content-Type", "text/plain"),
        ("Authorization", &auth),
    ];
    let text = exchange(&rig.host, &post_bytes("/mcp", &headers, PING));
    assert_eq!(
        text.header("Content-Type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(text.body, b"Send JSON.");
}

#[test]
fn each_refusal_has_the_status_line_of_its_number() {
    let rig = shop(NONE);
    for (status, line) in [
        (400, "400 Bad Request"),
        (401, "401 Unauthorized"),
        (403, "403 Forbidden"),
        (404, "404 Not Found"),
        (405, "405 Method Not Allowed"),
        (411, "411 Length Required"),
        (413, "413 Content Too Large"),
        (415, "415 Unsupported Media Type"),
        (431, "431 Request Header Fields Too Large"),
    ] {
        let auth = rig.bearer();
        let full = [
            ("Host", rig.host.as_str()),
            ("Authorization", auth.as_str()),
        ];
        let wrong = match status {
            401 => post_bytes("/mcp", &[("Host", &rig.host), JSON], PING),
            405 => format!(
                "GET /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {auth}\r\n\r\n",
                rig.host
            )
            .into_bytes(),
            415 => post_bytes(
                "/mcp",
                &[full[0], full[1], ("Content-Type", "text/plain")],
                PING,
            ),
            400 => b"POST /mcp HTTP/1.1\r\nHost: x\r\nbad header\r\n\r\n".to_vec(),
            403 => post_bytes("/mcp", &[("Host", "evil.example"), JSON], PING),
            404 => post_bytes("/nowhere", &[("Host", &rig.host), JSON], PING),
            411 => b"POST /mcp HTTP/1.1\r\nHost: x\r\n\r\n".to_vec(),
            413 => b"POST /mcp HTTP/1.1\r\nHost: x\r\nContent-Length: 99999999\r\n\r\n".to_vec(),
            _ => format!("POST /mcp HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000)).into_bytes(),
        };
        let answer = exchange(&rig.host, &wrong);
        assert_eq!(answer.status, status);
        assert_eq!(
            answer.head.lines().next(),
            Some(format!("HTTP/1.1 {line}").as_str())
        );
    }
}

fn head_of_length(length: usize, host: &str) -> Vec<u8> {
    let base = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {TOKEN}\r\nContent-Length: {}\r\nConnection: close\r\nX-Pad: ",
        PING.len()
    );
    assert!(base.len() < length);
    let padding = "p".repeat(length - base.len());
    format!("{base}{padding}\r\n\r\n{PING}").into_bytes()
}

#[test]
fn a_head_may_have_16384_bytes_and_a_body_four_mebibytes() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    assert_eq!(exchange(host, &head_of_length(16_384, host)).status, 200);
    assert_eq!(exchange(host, &head_of_length(16_385, host)).status, 431);
    assert_eq!(exchange(host, &head_of_length(40_000, host)).status, 431);

    let limit = 4 * 1024 * 1024;
    let padded = |length: usize| format!("{PING}{}", " ".repeat(length - PING.len()));
    assert_eq!(rig.post(&[], &padded(limit)).status, 200);
    let over = padded(limit + 1);
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n",
        over.len()
    );
    assert_eq!(
        exchange(host, request.as_bytes()).status,
        413,
        "refused before the body"
    );
}

#[test]
fn sixty_four_headers_are_enough_and_sixty_five_too_many() {
    let rig = shop(NONE);
    let auth = rig.bearer();
    let with_headers = |count: usize| {
        let mut headers = vec![
            ("Host", rig.host.as_str()),
            JSON,
            ("Authorization", auth.as_str()),
        ];
        let names: Vec<String> = (headers.len()..count).map(|at| format!("X-{at}")).collect();
        headers.extend(names.iter().map(|name| (name.as_str(), "v")));
        answer_of(&rig.host, "/mcp", &headers).status
    };
    assert_eq!(with_headers(62), 200);
    assert_eq!(with_headers(63), 431);
}

#[test]
fn a_request_that_is_not_http_is_refused() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let status = |bytes: &[u8]| exchange(host, bytes).status;
    let head = |first: &str, extra: &str| {
        format!("{first}\r\nHost: {host}\r\nContent-Type: application/json\r\n{extra}\r\n")
            .into_bytes()
    };
    assert_eq!(status(&head("GARBAGE", "")), 400);
    assert_eq!(status(&head("POST mcp HTTP/1.1", "")), 400, "no slash");
    assert_eq!(status(&head("POST /mcp HTTP/2", "")), 400);
    assert_eq!(status(&head("POST /mcp HTTP/1.1 extra", "")), 400);
    assert_eq!(status(&head(" /mcp HTTP/1.1", "")), 400, "no method");
    assert_eq!(status(&head("POST /mcp HTTP/1.1", "no colon\r\n")), 400);
    assert_eq!(status(&head("POST /mcp HTTP/1.1", "Bad Name: x\r\n")), 400);
    assert_eq!(status(&head("POST /mcp HTTP/1.1", ": nameless\r\n")), 400);
    assert_eq!(status(&head("POST /mcp HTTP/1.1", "X: a\u{1}b\r\n")), 400);
    assert_eq!(
        status(&head(
            "POST /mcp HTTP/1.1",
            "Content-Length: 1\r\nContent-Length: 1\r\n"
        )),
        400
    );
    for value in ["abc", "", "-1", "+1", "1.5", " "] {
        let extra = format!("Content-Length: {value}\r\n");
        assert_eq!(
            status(&head("POST /mcp HTTP/1.1", &extra)),
            400,
            "{value:?}"
        );
    }
    assert_eq!(
        status(&head(
            "POST /mcp HTTP/1.1",
            "Content-Length: 99999999999999999999999999\r\n"
        )),
        413
    );
    assert_eq!(
        status(&head(
            "POST /mcp HTTP/1.1",
            "Transfer-Encoding: chunked\r\n"
        )),
        411
    );
    assert_eq!(
        status(&head("POST /mcp HTTP/1.1", "")),
        411,
        "a POST has a length"
    );
    let mut bytes = head("POST /mcp HTTP/1.1", "");
    bytes.splice(0..0, [0xff, 0xfe]);
    assert_eq!(status(&bytes), 400);
}

#[test]
fn a_slow_client_is_answered_with_408_after_ten_seconds() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let started = Instant::now();
    std::thread::scope(|scope| {
        let head = scope.spawn(|| exchange_within(host, b"POST /mcp HTTP/1.1\r\nHost: ", SLOW));
        let body = scope.spawn(|| {
            let headers = [
                ("Host", host),
                JSON,
                ("Authorization", &format!("Bearer {TOKEN}")),
            ];
            let mut bytes = post_bytes("/mcp", &headers, "");
            let announce = format!("Content-Length: {}\r\n", PING.len() + 100);
            let text = String::from_utf8_lossy(&bytes).replace("Content-Length: 0\r\n", &announce);
            bytes = text.into_bytes();
            exchange_within(host, &bytes, SLOW)
        });
        let timed_out = head.join().must("a thread");
        assert_eq!(timed_out.status, 408);
        assert_eq!(
            timed_out.head.lines().next(),
            Some("HTTP/1.1 408 Request Timeout")
        );
        assert_eq!(body.join().must("a thread").status, 408);
    });
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(20),
        "{took:?}"
    );
}

fn read_until(stream: &mut TcpStream, wanted: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    while bytes.len() < wanted {
        let count = stream.read(&mut chunk).must("an answer");
        assert!(count > 0, "the server closed after {} bytes", bytes.len());
        bytes.extend_from_slice(&chunk[..count]);
    }
    bytes
}

fn whole_answers(bytes: &[u8]) -> Vec<Answer> {
    let mut answers = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let end = rest
            .windows(4)
            .position(|four| four == b"\r\n\r\n")
            .must("a head")
            + 4;
        let length = length_of(&rest[..end]);
        answers.push(crate::common::parse_answer(&rest[..end + length]));
        rest = &rest[end + length..];
    }
    answers
}

#[test]
fn a_connection_is_kept_for_the_next_request_unless_it_says_otherwise() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{PING}",
        PING.len()
    );
    let mut stream = TcpStream::connect(host).must("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(7)))
        .must("a timeout");
    for _ in 0..3 {
        stream.write_all(request.as_bytes()).must("a request");
        let answers = whole_answers(&read_complete(&mut stream, 1));
        assert_eq!(answers[0].status, 200);
        assert_eq!(
            answers[0].header("Connection").as_deref(),
            Some("keep-alive")
        );
    }
    let two = format!("{request}{request}");
    stream
        .write_all(two.as_bytes())
        .must("two requests at once");
    let answers = whole_answers(&read_complete(&mut stream, 2));
    assert_eq!(answers.len(), 2);
    assert!(answers.iter().all(|answer| answer.status == 200));

    let closing = request.replacen("Content-Length", "Connection: close\r\nContent-Length", 1);
    stream
        .write_all(closing.as_bytes())
        .must("a closing request");
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).must("the end");
    let answers = whole_answers(&rest);
    assert_eq!(answers[0].header("Connection").as_deref(), Some("close"));

    let old = request.replace("HTTP/1.1", "HTTP/1.0");
    let answer = exchange(host, old.as_bytes());
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("Connection").as_deref(), Some("close"));
}

fn read_complete(stream: &mut TcpStream, count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        bytes.extend_from_slice(&read_until(stream, 1));
        if complete_answers(&bytes) == count {
            return bytes;
        }
    }
}

fn complete_answers(bytes: &[u8]) -> usize {
    let mut seen = 0;
    let mut rest = bytes;
    while let Some(end) = rest.windows(4).position(|four| four == b"\r\n\r\n") {
        let length = length_of(&rest[..end]);
        if rest.len() < end + 4 + length {
            break;
        }
        seen += 1;
        rest = &rest[end + 4 + length..];
    }
    seen
}

fn length_of(head: &[u8]) -> usize {
    let head = String::from_utf8_lossy(head).to_lowercase();
    let value = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "));
    value.must("a length").trim().parse().must("a number")
}

#[test]
fn a_client_that_waits_for_100_continue_gets_it() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {TOKEN}\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        PING.len()
    );
    let mut stream = TcpStream::connect(host).must("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(7)))
        .must("a timeout");
    stream.write_all(head.as_bytes()).must("the head");
    let interim = read_until(&mut stream, 25);
    assert_eq!(interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(PING.as_bytes()).must("the body");
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).must("the answer");
    let answer = crate::common::parse_answer(&rest);
    assert_eq!(answer.status, 200);
    assert_eq!(answer.json()["id"], 1);
}

#[test]
fn a_request_in_pieces_is_put_together() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    let bytes = post_bytes(
        "/mcp",
        &[
            ("Host", host),
            JSON,
            ("Authorization", &format!("Bearer {TOKEN}")),
        ],
        PING,
    );
    let mut stream = TcpStream::connect(host).must("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(7)))
        .must("a timeout");
    for piece in bytes.chunks(7) {
        stream.write_all(piece).must("a piece");
        stream.flush().must("the piece goes out");
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).must("the answer");
    assert_eq!(crate::common::parse_answer(&answer).status, 200);
}

/// Opens connections that the server keeps. A connection that the server refuses because an
/// earlier one still closes is replaced.
fn hold_idle_connections(host: &str, count: usize) -> Vec<TcpStream> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let bearer = format!("Bearer {TOKEN}");
    let authorized = [("Host", host), JSON, ("Authorization", bearer.as_str())];
    let request = post_bytes("/mcp", &authorized, PING);
    let kept = String::from_utf8_lossy(&request).replace("Connection: close\r\n", "");
    let mut held = Vec::with_capacity(count);
    while held.len() < count {
        assert!(Instant::now() < deadline, "the server kept too few");
        let mut stream = TcpStream::connect(host).must("an idle connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .must("a timeout");
        stream.write_all(kept.as_bytes()).ok();
        let mut start = [0_u8; 12];
        if stream.read_exact(&mut start).is_ok() && start == *b"HTTP/1.1 200" {
            held.push(stream);
        }
    }
    held
}

fn wait_for_service(rig: &crate::common::Rig) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while rig.post(&[], PING).status != 200 {
        assert!(Instant::now() < deadline, "the server did not recover");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn serves_sixteen_clients_and_turns_the_next_one_away() {
    assert_eq!(CONNECTIONS_MAX, 16);
    let rig = shop(NONE);
    for _ in 0..20 {
        let mut stream = TcpStream::connect(&rig.host).must("a connection");
        stream
            .write_all(b"POST /mcp HTTP/1.1\r\nHost: ")
            .must("half a request");
    }
    wait_for_service(&rig);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..10 {
                    let found = rig.ok("find", &json!({ "text": "name" }));
                    assert!(found["page"]["total"].as_u64().must("a count") >= 1);
                }
            });
        }
    });
    let idle = hold_idle_connections(&rig.host, CONNECTIONS_MAX);
    let refused = rig.post(&[], PING);
    assert_eq!(refused.status, 503);
    assert_eq!(refused.body, b"Service Unavailable");
    assert_eq!(
        refused.head.lines().next(),
        Some("HTTP/1.1 503 Service Unavailable")
    );
    drop(idle);
    wait_for_service(&rig);
}

#[test]
fn clients_without_the_token_keep_no_place_from_one_with_it() {
    let rig = shop(NONE);
    let connect = || {
        let stream = TcpStream::connect(&rig.host).must("a connection");
        let wait = Some(Duration::from_secs(9));
        stream.set_read_timeout(wait).must("a timeout");
        stream
    };
    let strangers: Vec<TcpStream> = (0..3 * CONNECTIONS_MAX).map(|_| connect()).collect();
    for _ in 0..5 {
        assert_eq!(rig.post(&[], PING).status, 200);
    }
    drop(strangers);
    let mut quiet = connect();
    let started = Instant::now();
    let mut byte = [0_u8; 1];
    assert_eq!(quiet.read(&mut byte).must("an end"), 0);
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[test]
fn a_connection_with_too_many_requests_ends_after_the_last_answer() {
    const SERVED: usize = 10_000;
    let rig = shop(NONE);
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{PING}",
        rig.host,
        PING.len()
    );
    let mut stream = TcpStream::connect(&rig.host).must("a connection");
    let wait = Some(Duration::from_secs(20));
    stream.set_read_timeout(wait).must("a timeout");
    let mut sender = stream.try_clone().must("the sending side");
    // More than the server reads ahead, so it closes with input that it did not read.
    let all = request.repeat(SERVED + 500);
    let sending = std::thread::spawn(move || sender.write_all(all.as_bytes()).is_ok());
    let mut answers = Vec::new();
    stream.read_to_end(&mut answers).must("an end, not a reset");
    let count = answers
        .windows(12)
        .filter(|bytes| bytes == b"HTTP/1.1 200")
        .count();
    assert_eq!(count, SERVED);
    assert!(sending.join().is_ok_and(|sent| sent));
}

#[test]
fn stops_at_once_when_dropped_even_with_idle_clients() {
    let rig = shop(NONE);
    let host = rig.host.clone();
    let idle = hold_idle_connections(&host, 3);
    let started = Instant::now();
    drop(rig);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(
        TcpStream::connect(&host).is_err(),
        "nobody listens any more"
    );
    drop(idle);
}

#[test]
fn listens_on_the_loopback_address_and_takes_the_port_it_is_given() {
    let rig = shop(NONE);
    assert!(rig.host.starts_with("127.0.0.1:"));
    assert_ne!(rig.server.port(), 0);
    let busy = ServerOptions {
        port: rig.server.port(),
        token: TOKEN.into(),
        permissions: NONE,
    };
    let client = oxabl_schema_engine::Client::start(oxabl_schema_engine::Parts::real());
    assert!(Server::start(client, busy).is_err(), "the port is taken");
}

#[test]
fn a_client_that_hangs_up_does_not_stop_the_server() {
    let rig = shop(NONE);
    let host = rig.host.as_str();
    for _ in 0..40 {
        let headers = [
            ("Host", host),
            JSON,
            ("Authorization", &format!("Bearer {TOKEN}")),
        ];
        let mut bytes = post_bytes("/mcp", &headers, PING);
        bytes.truncate(bytes.len() - 10);
        let mut stream = TcpStream::connect(host).must("a connection");
        stream.write_all(&bytes).must("most of a request");
    }
    wait_for_service(&rig);
}

#[test]
fn the_server_proves_that_it_holds_the_token_without_sending_it() {
    let rig = shop(NONE);
    let nonce = oxabl_schema_mcp::token::nonce().must("a nonce");
    let challenge = |host: &str, body: &str, method: &str| {
        let text = format!(
            "{method} /prove HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        exchange(&rig.host, text.as_bytes())
    };
    let answer = challenge(&rig.host, &nonce, "POST");
    assert_eq!(answer.status, 200);
    let port = rig.server.port();
    let expected = oxabl_schema_mcp::token::proof(TOKEN, port, &nonce).must("a proof");
    assert_eq!(String::from_utf8_lossy(&answer.body), expected);
    assert!(!String::from_utf8_lossy(&answer.body).contains(TOKEN));
    let other_port = oxabl_schema_mcp::token::proof(TOKEN, port + 1, &nonce);
    assert_ne!(other_port.as_deref(), Some(expected.as_str()));
    assert_eq!(challenge(&rig.host, "short", "POST").status, 400);
    assert_eq!(challenge(&rig.host, &nonce, "GET").status, 405);
    assert_eq!(challenge("evil.example", &nonce, "POST").status, 403);
}
