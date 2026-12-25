//! Bytes to the MCP server with no socket: as a whole HTTP request, as a JSON-RPC message, and
//! as `name NUL arguments` of a tool over the sample schema in memory. Every answer is HTTP or JSON
//! and a tool's answer stays within its bound.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use oxabl_schema_api::Command;
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};
use oxabl_schema_mcp::{ANSWER_BYTES_MAX, Endpoint, Permissions, ServerOptions, tool_names};
use serde_json::{Value, json};

const SPORTS: &str = include_str!("../../crates/image/tests/fixtures/sp2k.df");
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// Tools that would open or make another project, which grows the memory of the run.
const SKIPPED: [&str; 2] = ["create_project", "open_project"];

static ENDPOINT: LazyLock<Endpoint> = LazyLock::new(|| {
    let world = MemoryWorld::new();
    world.put("sports.df", SPORTS.as_bytes());
    let shelf = MemoryShelf::new();
    let client = Client::start(memory_parts(&world, &shelf));
    let create = Command::CreateProject {
        path: "sports.oxs".into(),
        df: Some("sports.df".into()),
    };
    if let Err(failure) = client.call(create) {
        panic!("the sample project: {failure}");
    }
    let options = ServerOptions {
        port: 7431,
        token: TOKEN.into(),
        permissions: Permissions {
            edit: true,
            database: true,
            rows: true,
            programs: true,
        },
    };
    match Endpoint::new(client, options) {
        Ok(endpoint) => endpoint,
        Err(error) => panic!("the endpoint: {error}"),
    }
});

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    match mode % 3 {
        0 => http(rest),
        1 => message(rest),
        _ => tool(rest),
    }
});

fn http(request: &[u8]) {
    let answer = ENDPOINT.answer_http(request);
    if answer.is_empty() {
        return;
    }
    assert!(answer.starts_with(b"HTTP/1.1 "), "an answer is HTTP");
    let end = answer.windows(4).position(|four| four == b"\r\n\r\n");
    assert!(end.is_some(), "an answer has a whole head");
}

fn message(body: &[u8]) {
    if let Some(answer) = ENDPOINT.answer_json(body) {
        let parsed: Result<Value, _> = serde_json::from_slice(&answer);
        let Ok(parsed) = parsed else {
            panic!("an answer is JSON");
        };
        assert_eq!(parsed["jsonrpc"], "2.0");
    }
}

fn tool(data: &[u8]) {
    let split = data
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(data.len());
    let (name, arguments) = data.split_at(split);
    let names = tool_names();
    let name = match std::str::from_utf8(name) {
        Ok(name) if names.contains(&name) => name,
        _ => names[name.len() % names.len()],
    };
    if SKIPPED.contains(&name) {
        return;
    }
    let arguments = arguments.get(1..).unwrap_or_default();
    let arguments: Value = serde_json::from_slice(arguments).unwrap_or(Value::Null);
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments } });
    let Some(answer) = ENDPOINT.answer_json(call.to_string().as_bytes()) else {
        panic!("a tool call has an answer");
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&answer) else {
        panic!("an answer is JSON");
    };
    let result = &parsed["result"];
    if result.is_null() {
        assert!(
            parsed["error"]["code"].is_i64(),
            "an answer is a result or an error"
        );
        return;
    }
    assert!(result["isError"].is_boolean());
    let structured = result["structuredContent"].to_string();
    assert!(
        structured.len() <= ANSWER_BYTES_MAX,
        "an answer is within the bound"
    );
}
