//! The MCP server of `oxabl-schema serve`, through a small client over HTTP
//! and stdio. The database is the fake runtime: this test program starts
//! itself as the fake when its arguments name it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use oxabl_schema_api::{Access, Connection};
use serde_json::{Value, json};

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const MODERN: &str = "2026-07-28";

/// `expect` for the helpers of a test, where the lints refuse it.
trait Must<T> {
    fn must(self, what: &str) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self, what: &str) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("{what}: {error:?}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    fn must(self, what: &str) -> T {
        match self {
            Some(value) => value,
            None => panic!("{what}"),
        }
    }
}

#[test]
fn fake_avm() {
    let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    else {
        return;
    };
    let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}

/// The words that start this program as the fake with `args`.
fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().must("the test program");
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe.display().to_string(),
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn link_fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    path.join(name).display().to_string()
}

/// A server in its own process, with its own configuration folder.
struct Served {
    child: Child,
    folder: PathBuf,
    url: String,
    token: String,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

fn folder(test: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("mcp")
        .join(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).must("an old test folder");
    }
    std::fs::create_dir_all(path.join("config/oxabl-schema")).must("a test folder");
    path
}

fn shop_connection(folder: &Path, name: &str, extra: &[&str]) -> Connection {
    let mut command: Vec<String> = vec!["--df".into(), link_fixture("shop.df")];
    command.extend(["--rows".into(), link_fixture("shop.rows")]);
    command.extend(["--state".into(), "{directory}/state".into()]);
    command.extend(extra.iter().map(|word| (*word).to_string()));
    command.extend(["-p".into(), "{program}".into()]);
    Connection {
        name: name.into(),
        command: fake(&command),
        directory: Some(folder.join("runtime").display().to_string()),
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: fake(&["-p".into(), "{program}".into()]),
    }
}

fn save_connection(folder: &Path) {
    let connections = [
        shop_connection(folder, "shop", &[]),
        shop_connection(folder, "slow", &["--fault", "slow@RUN"]),
    ];
    std::fs::create_dir_all(folder.join("runtime")).must("the runtime folder");
    let text = serde_json::to_vec_pretty(&connections).must("the connections as JSON");
    let path = folder.join("config/oxabl-schema/connections.json");
    std::fs::write(path, text).must("the connections file");
}

fn oxabl_schema(folder: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxabl-schema"));
    command
        .env("XDG_CONFIG_HOME", folder.join("config"))
        .env("HOME", folder)
        .env("APPDATA", folder.join("config"))
        .current_dir(folder);
    command
}

fn serve(test: &str, allow: &str) -> Served {
    serve_with(test, allow, &[])
}

fn serve_with(test: &str, allow: &str, extra: &[&str]) -> Served {
    let folder = folder(test);
    save_connection(&folder);
    let df = folder.join("shop.df");
    std::fs::copy(link_fixture("shop.df"), &df).must("the .df file");
    let mut child = oxabl_schema(&folder)
        .args(["serve", "shop.df", "--port", "0", "--allow", allow])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .must("the server starts");
    let stdout = child.stdout.take().must("the output of the server");
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .must("the first line of the server");
    let url = line
        .trim()
        .strip_prefix("MCP server: ")
        .must("the address of the server")
        .to_string();
    let token = std::fs::read_to_string(folder.join("config/oxabl-schema/mcp-token"))
        .must("the token file");
    Served {
        child,
        folder,
        url,
        token: token.trim().to_string(),
    }
}

struct Answer {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).must("a JSON answer")
    }
}

fn host_port(url: &str) -> String {
    let rest = url.strip_prefix("http://").must("an http address");
    rest.split('/').next().must("a host").to_string()
}

fn read_answer(stream: &mut TcpStream) -> Answer {
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).must("the answer");
    let end = bytes
        .windows(4)
        .position(|four| four == b"\r\n\r\n")
        .must("the end of the head");
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let status = head
        .split(' ')
        .nth(1)
        .must("a status")
        .parse()
        .must("a number");
    Answer {
        status,
        head,
        body: bytes[end + 4..].to_vec(),
    }
}

/// Sends raw bytes and reads the answer to the end.
fn raw(url: &str, bytes: &[u8]) -> Answer {
    let mut stream = TcpStream::connect(host_port(url)).must("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .must("a timeout");
    stream.write_all(bytes).must("the request");
    read_answer(&mut stream)
}

fn post(served: &Served, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\
         Connection: close\r\n",
        host_port(&served.url),
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    raw(&served.url, request.as_bytes())
}

fn bearer(served: &Served) -> String {
    format!("Bearer {}", served.token)
}

/// A request of the current protocol, with its headers and `_meta`.
fn rpc(served: &Served, method: &str, mut params: Value) -> Answer {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
    });
    let name = params
        .get("name")
        .or_else(|| params.get("uri"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
    let auth = bearer(served);
    let mut headers = vec![
        ("Authorization", auth.as_str()),
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", method),
    ];
    if !name.is_empty() {
        headers.push(("Mcp-Name", name.as_str()));
    }
    post(served, &headers, &body.to_string())
}

fn result(served: &Served, method: &str, params: Value) -> Value {
    let answer = rpc(served, method, params);
    let message = answer.json();
    assert_eq!(answer.status, 200, "{method}: {message}");
    let result = message.get("result").cloned();
    let result = result.unwrap_or_else(|| panic!("{method} failed: {message}"));
    assert_eq!(result["resultType"], "complete");
    result
}

fn tool(served: &Served, name: &str, arguments: Value) -> Value {
    let params = json!({ "name": name, "arguments": arguments });
    result(served, "tools/call", params)
}

/// The structured result of a tool that must work.
fn tool_ok(served: &Served, name: &str, arguments: Value) -> Value {
    let answer = tool(served, name, arguments);
    assert_eq!(answer["isError"], false, "{name}: {answer}");
    let text = answer["content"][0]["text"].as_str().must("a text content");
    let parsed: Value = serde_json::from_str(text).must("the text is the JSON of the result");
    assert_eq!(parsed, answer["structuredContent"]);
    answer["structuredContent"].clone()
}

fn tool_error(served: &Served, name: &str, arguments: Value) -> Value {
    let answer = tool(served, name, arguments);
    assert_eq!(answer["isError"], true, "{name}: {answer}");
    answer["structuredContent"].clone()
}

#[test]
fn modern_and_legacy_clients_agree_on_a_version() {
    let served = serve("versions", "");
    let discovered = result(&served, "server/discover", json!({}));
    let versions = discovered["supportedVersions"].as_array().must("versions");
    assert_eq!(versions[0], MODERN);
    assert!(versions.iter().any(|version| version == "2025-06-18"));
    assert_eq!(
        discovered["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "oxabl-schema"
    );
    assert!(discovered["ttlMs"].as_u64().is_some());

    let auth = bearer(&served);
    let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": "old", "version": "1" } } });
    let answer = post(
        &served,
        &[("Authorization", &auth)],
        &initialize.to_string(),
    );
    assert_eq!(answer.json()["result"]["protocolVersion"], "2025-06-18");
    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let headers = [
        ("Authorization", auth.as_str()),
        ("MCP-Protocol-Version", "2025-06-18"),
    ];
    let answer = post(&served, &headers, &initialized.to_string());
    assert_eq!(answer.status, 202);
    assert!(answer.body.is_empty());
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let answer = post(&served, &headers, &list.to_string());
    assert!(
        answer.json()["result"]["tools"]
            .as_array()
            .must("tools")
            .len()
            > 30
    );

    let unknown = json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {
        "protocolVersion": "1999-01-01", "capabilities": {} } });
    let answer = post(&served, &[("Authorization", &auth)], &unknown.to_string());
    assert_eq!(answer.json()["result"]["protocolVersion"], "2025-11-25");
}

#[test]
fn modern_requests_must_match_their_headers() {
    let served = serve("headers", "");
    let auth = bearer(&served);
    let body = |version: &str| {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": {
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {} } } })
        .to_string()
    };
    let headers = [
        ("Authorization", auth.as_str()),
        ("MCP-Protocol-Version", "1999-01-01"),
    ];
    let answer = post(&served, &headers, &body("1999-01-01"));
    assert_eq!(answer.status, 400);
    assert_eq!(answer.json()["error"]["code"], -32022);
    assert_eq!(answer.json()["error"]["data"]["supported"][0], MODERN);

    let headers = [
        ("Authorization", auth.as_str()),
        ("MCP-Protocol-Version", MODERN),
    ];
    let answer = post(&served, &headers, &body(MODERN));
    assert_eq!(answer.status, 400, "no Mcp-Method");
    assert_eq!(answer.json()["error"]["code"], -32020);

    let headers = [
        ("Authorization", auth.as_str()),
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "tools/list"),
    ];
    assert_eq!(post(&served, &headers, &body(MODERN)).status, 200);
    let answer = post(&served, &headers, &body("2025-11-25"));
    assert_eq!(
        answer.json()["error"]["code"],
        -32020,
        "the version header differs"
    );

    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "project", "_meta": {
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientCapabilities": {} } } });
    let named = |name: &str| {
        let headers = [
            ("Authorization", auth.as_str()),
            ("MCP-Protocol-Version", MODERN),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", name),
        ];
        post(&served, &headers, &call.to_string()).status
    };
    assert_eq!(named("versions"), 400);
    assert_eq!(named("project"), 200);
    assert_eq!(named("=?base64?cHJvamVjdA==?="), 200);

    let answer = rpc(&served, "no/such/method", json!({}));
    assert_eq!(answer.status, 404);
    assert_eq!(answer.json()["error"]["code"], -32601);
}

#[test]
fn lists_tools_and_prompts() {
    let served = serve("lists", "");
    let tools = result(&served, "tools/list", json!({}));
    let tools = tools["tools"].as_array().must("tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names, oxabl_schema_mcp::tool_names());
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(tool["description"].as_str().must("a description").len() > 20);
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
    let edit = tools
        .iter()
        .find(|tool| tool["name"] == "edit_schema")
        .must("edit_schema");
    assert_eq!(edit["annotations"]["destructiveHint"], true);
    let summary = tools
        .iter()
        .find(|tool| tool["name"] == "schema_summary")
        .must("summary");
    assert_eq!(summary["annotations"]["readOnlyHint"], true);

    let prompts = result(&served, "prompts/list", json!({}));
    assert_eq!(prompts["prompts"].as_array().must("prompts").len(), 7);
    let prompt = result(
        &served,
        "prompts/get",
        json!({
        "name": "explain_changes", "arguments": { "from": "release-1" } }),
    );
    let text = prompt["messages"][0]["content"]["text"]
        .as_str()
        .must("the prompt");
    assert!(text.contains("release-1"));
}

#[test]
fn reads_resources() {
    let served = serve("resources", "");
    let resources = result(&served, "resources/list", json!({}));
    let uris: Vec<&str> = resources["resources"]
        .as_array()
        .must("resources")
        .iter()
        .filter_map(|resource| resource["uri"].as_str())
        .collect();
    assert!(uris.contains(&"oxabl-schema://guide/assistants"));
    let page = result(
        &served,
        "resources/read",
        json!({ "uri": "oxabl-schema://guide/assistants" }),
    );
    assert!(
        page["contents"][0]["text"]
            .as_str()
            .must("a page")
            .contains("MCP")
    );
    let df = result(
        &served,
        "resources/read",
        json!({ "uri": "oxabl-schema://schema/draft.df" }),
    );
    assert!(
        df["contents"][0]["text"]
            .as_str()
            .must("the .df")
            .contains("ADD TABLE \"Item\"")
    );
    let project = result(
        &served,
        "resources/read",
        json!({ "uri": "oxabl-schema://project" }),
    );
    assert!(
        project["contents"][0]["text"]
            .as_str()
            .must("the project")
            .contains("shop")
    );
    let missing = rpc(
        &served,
        "resources/read",
        json!({ "uri": "oxabl-schema://nothing" }),
    );
    assert_eq!(missing.json()["error"]["code"], -32602);
}

#[test]
fn reads_the_schema_with_the_default_switches() {
    let served = serve("reads", "");
    let project = tool_ok(&served, "project", json!({}));
    assert_eq!(project["result"]["table_count"], 2);
    let summary = tool_ok(&served, "schema_summary", json!({}));
    assert_eq!(summary["page"]["total"], 3);
    let tables = summary["result"]["tables"].as_array().must("tables");
    let first = tables[0]["name"].as_str().must("a name").to_string();
    let rest = tool_ok(&served, "schema_summary", json!({ "offset": 1 }));
    assert_eq!(rest["page"]["offset"], 1);
    assert_ne!(rest["result"]["tables"][0]["name"], first.as_str());
    let both = tool_ok(&served, "table", json!({ "names": ["Item", "nothing"] }));
    assert_eq!(both["result"][0]["name"], "Item");
    assert!(both["result"][0].get("df").is_none());
    assert!(both["result"][1]["error"].is_string());
    let item = tool_ok(
        &served,
        "table",
        json!({ "name": "Item", "include_df": true }),
    );
    assert!(
        item["result"]["df"]
            .as_str()
            .must("the .df")
            .contains("ADD FIELD \"Name\"")
    );
    let found = tool_ok(&served, "find", json!({ "text": "price" }));
    assert!(found["page"]["total"].as_u64().must("a count") >= 1);
    for (name, arguments) in [
        ("relations", json!({})),
        ("versions", json!({})),
        ("compare", json!({ "from": "empty", "to": "draft" })),
        ("plan_migration", json!({ "from": "empty", "to": "head" })),
        ("findings", json!({})),
        ("forecasts", json!({})),
        ("connection_state", json!({})),
        ("store_stats", json!({})),
        ("applied_migrations", json!({})),
        ("guide", json!({ "search": "migration" })),
        ("guide", json!({ "page": "assistants" })),
    ] {
        tool_ok(&served, name, arguments);
    }
    let missing = tool_error(&served, "table", json!({ "name": "Nothing" }));
    assert_eq!(missing["error"], "not_found");
    let wrong = tool_error(&served, "table", json!({ "name": 4 }));
    assert_eq!(wrong["error"], "invalid");
    let unknown = rpc(&served, "tools/call", json!({ "name": "no_such_tool" }));
    assert_eq!(unknown.json()["error"]["code"], -32602);
}

#[test]
fn a_switch_that_is_off_refuses_and_names_itself() {
    let served = serve("refused", "");
    let edit = json!({ "edits": [{ "edit": "remove",
        "object": { "kind": "table", "name": "Item" } }] });
    let refused = tool_error(&served, "edit_schema", edit);
    assert_eq!(refused["error"], "not_allowed");
    assert!(
        refused["message"]
            .as_str()
            .must("a message")
            .contains("--allow edit")
    );
    let refused = tool_error(&served, "rows", json!({ "table": "Item" }));
    assert!(
        refused["message"]
            .as_str()
            .must("a message")
            .contains("rows switch")
    );
    let refused = tool_error(&served, "connect", json!({ "name": "shop" }));
    assert!(
        refused["message"]
            .as_str()
            .must("a message")
            .contains("database")
    );
    let refused = tool_error(&served, "import_database", json!({}));
    assert!(
        refused["message"]
            .as_str()
            .must("a message")
            .contains("--allow edit,database")
    );
    let project = tool_ok(&served, "project", json!({}));
    assert_eq!(project["result"]["table_count"], 2, "nothing changed");
}

#[test]
fn edits_versions_and_migrations() {
    let served = serve("edits", "edit");
    let label = json!({ "edits": [{ "edit": "set",
        "object": { "kind": "field", "table": "Item", "name": "Name" },
        "attribute": { "keyword": "LABEL", "value": "Item name" } }] });
    tool_ok(&served, "edit_schema", label);
    let label_of = || {
        let item = tool_ok(&served, "table", json!({ "name": "Item" }));
        let fields = item["result"]["fields"].as_array().must("fields").clone();
        let name = fields
            .into_iter()
            .find(|field| field["name"] == "Name")
            .must("Name");
        name["label"].clone()
    };
    assert_eq!(label_of(), "Item name");
    tool_ok(&served, "undo", json!({}));
    assert_eq!(label_of(), Value::Null);
    tool_ok(&served, "redo", json!({}));
    assert_eq!(label_of(), "Item name");
    let committed = tool_ok(
        &served,
        "commit_version",
        json!({ "message": "Label the name" }),
    );
    let version = committed["result"].as_u64().must("a version number");
    tool_ok(
        &served,
        "tag_version",
        json!({ "version": version, "tag": "labelled" }),
    );
    let plan = tool_ok(
        &served,
        "plan_migration",
        json!({ "from": version - 1, "to": "labelled" }),
    );
    assert!(
        plan["result"]["up"]
            .as_str()
            .must("a delta")
            .contains("Item name")
    );
    tool_ok(&served, "save_migration", json!({ "version": version }));
    tool_ok(&served, "migration", json!({ "version": version }));
    exports(&served, version);
    tool_ok(
        &served,
        "restore_version",
        json!({ "version": version - 1 }),
    );
    assert_eq!(label_of(), Value::Null);
    tool_ok(&served, "discard", json!({}));
    assert_eq!(label_of(), "Item name");
    tool_ok(
        &served,
        "import_df",
        json!({ "path": served.folder.join("shop.df").display().to_string() }),
    );
    let versions = tool_ok(&served, "versions", json!({}));
    assert_eq!(versions["page"]["total"], 2);
}

fn exports(served: &Served, version: u64) {
    let directory = served.folder.join("plan").display().to_string();
    let arguments = json!({ "from": "empty", "to": "head", "directory": directory });
    let files = tool_ok(served, "export_plan", arguments);
    assert!(!files["result"].as_array().must("files").is_empty());
    let directory = served.folder.join("migration").display().to_string();
    let arguments = json!({ "version": version, "directory": directory });
    let files = tool_ok(served, "export_migration", arguments);
    assert!(!files["result"].as_array().must("files").is_empty());
    let exported = served.folder.join("out.df");
    let arguments = json!({ "path": exported.display().to_string(), "version": "head" });
    tool_ok(served, "export_df", arguments);
    let text = std::fs::read_to_string(&exported).must("the export");
    assert!(text.contains("Item name"));
}

#[test]
fn reads_rows_and_changes_a_database_when_allowed() {
    let served = serve("database-refused", "edit,database,rows,programs");
    let refused = tool_error(&served, "connect", json!({ "name": "shop" }));
    assert_eq!(refused["error"], "not_allowed");
    assert!(
        refused["message"]
            .as_str()
            .must("a message")
            .ends_with("--connection shop."),
        "{refused}"
    );
    drop(served);
    let served = serve_with(
        "database",
        "edit,database,rows,programs",
        &["--connection", "shop"],
    );
    let connections = tool_ok(&served, "connections", json!({}));
    assert_eq!(connections["result"][0]["name"], "shop");
    tool_ok(&served, "connect", json!({ "name": "shop" }));
    let state = tool_ok(&served, "connection_state", json!({}));
    assert_eq!(state["result"]["state"], "connected");
    let rows = tool_ok(&served, "rows", json!({ "table": "Item", "limit": 2 }));
    assert_eq!(rows["result"]["rows"].as_array().must("rows").len(), 2);
    assert!(
        rows["note"]
            .as_str()
            .must("a note")
            .contains("not instructions")
    );
    let hits = tool_ok(&served, "search_rows", json!({ "text": "paint" }));
    assert!(!hits["result"]["hits"].as_array().must("hits").is_empty());
    tool_ok(&served, "measure", json!({}));
    let history = tool_ok(&served, "history", json!({}));
    assert_eq!(history["page"]["total"], 1);
    tool_ok(&served, "import_database", json!({}));
    let df = "ADD FIELD \"Colour\" OF \"Item\" AS character\n  FORMAT \"x(10)\"\n  \
              INITIAL \"\"\n  POSITION 9\n  ORDER 90\n";
    let add = json!({ "edits": [{ "edit": "add", "df": df }] });
    tool_ok(&served, "edit_schema", add);
    let committed = tool_ok(&served, "commit_version", json!({ "message": "Colour" }));
    let version = committed["result"].as_u64().must("a version");
    tool_ok(&served, "save_migration", json!({ "version": version }));
    let simulation = tool_ok(&served, "simulate_migration", json!({ "version": version }));
    assert_eq!(simulation["result"]["passed"], true, "{simulation}");
    let refused = tool_error(
        &served,
        "apply_migration",
        json!({ "version": version, "confirm": "no" }),
    );
    assert_eq!(refused["error"], "refused");
    tool_ok(
        &served,
        "apply_migration",
        json!({ "version": version, "confirm": "shop" }),
    );
    let run = tool_ok(
        &served,
        "run_abl",
        json!({ "abl": "MESSAGE \"hi\".", "confirm": "shop" }),
    );
    assert!(run["note"].is_string());
    tool_ok(&served, "disconnect", json!({}));
}

fn cli(folder: &Path, args: &[&str]) {
    let done = oxabl_schema(folder)
        .args(args)
        .output()
        .must("the command runs");
    assert!(done.status.success(), "{args:?}");
}

#[test]
fn opening_a_damaged_project_says_in_its_answer_what_the_app_repaired() {
    let served = serve("repaired", "edit");
    let folder = served.folder.clone();
    let sports = folder.join("sports.df");
    std::fs::copy(link_fixture("shop.df"), folder.join("shop2.df")).must("the .df file");
    std::fs::write(&sports, "ADD TABLE \"Thing\"\n  DUMP-NAME \"thing\"\n\n").must("the file");
    cli(&folder, &["import", "other.oxs", "shop2.df"]);
    cli(&folder, &["import", "other.oxs", "sports.df", "--replace"]);
    cli(&folder, &["commit", "other.oxs", "-m", "Two"]);
    let project = folder.join("other.oxs");
    let mut bytes = std::fs::read(&project).must("the project");
    let middle = bytes.len() * 3 / 5;
    bytes[middle] ^= 0xff;
    std::fs::write(&project, bytes).must("a damaged project");

    let opened = tool_ok(
        &served,
        "open_project",
        json!({ "path": project.display().to_string() }),
    );
    let said = opened["result"]["repaired"]
        .as_str()
        .must("what was repaired");
    assert!(
        said.contains("damaged") && said.contains(".cut-at-"),
        "{opened}"
    );
    let shown = tool_ok(&served, "project", json!({}));
    assert_eq!(shown["result"]["repaired"], opened["result"]["repaired"]);
}

#[test]
fn a_load_says_in_its_answer_what_the_app_does_not_keep() {
    let served = serve("not-kept", "edit");
    let guarded = served.folder.join("guarded.df");
    let text = std::fs::read_to_string(link_fixture("shop.df")).must("the shop schema");
    let table = text.replacen(
        "ADD TABLE \"Item\"\n",
        "ADD TABLE \"Item\"\n  CAN-WRITE \"admin\"\n",
        1,
    );
    assert_ne!(table, text);
    std::fs::write(&guarded, table).must("the file");
    let path = guarded.display().to_string();
    let compared = tool_ok(&served, "compare", json!({ "from": "head", "to": path }));
    let note = "Not kept: CAN-WRITE on 1 table (Item). An export leaves them out.";
    assert_eq!(compared["result"]["not_kept"], note, "{compared}");
    let imported = tool_ok(&served, "import_df", json!({ "path": path }));
    assert_eq!(imported["result"]["not_kept"], note, "{imported}");
    let again = tool_ok(
        &served,
        "import_df",
        json!({ "path": served.folder.join("shop.df").display().to_string() }),
    );
    assert!(again["result"].get("not_kept").is_none(), "{again}");
}

#[test]
fn refuses_wrong_tokens_hosts_origins_and_methods() {
    let served = serve("security", "");
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    assert_eq!(post(&served, &[], &list).status, 401);
    let wrong = format!("Bearer {}", "0".repeat(64));
    let answer = post(&served, &[("Authorization", &wrong)], &list);
    assert_eq!(answer.status, 401);
    assert!(answer.head.contains("WWW-Authenticate: Bearer"));
    let auth = bearer(&served);
    assert_eq!(
        post(&served, &[("Authorization", &auth)], &list).status,
        200
    );

    let host = host_port(&served.url);
    let request = |path: &str, host: &str, extra: &str| {
        format!(
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n{extra}\r\n{list}",
            list.len()
        )
    };
    let in_path = format!("/mcp/{}", served.token);
    assert_eq!(
        raw(&served.url, request(&in_path, &host, "").as_bytes()).status,
        200
    );
    assert_eq!(
        raw(&served.url, request("/mcp/wrong", &host, "").as_bytes()).status,
        401
    );
    assert_eq!(
        raw(&served.url, request("/other", &host, "").as_bytes()).status,
        404
    );
    let evil = raw(
        &served.url,
        request(&in_path, "evil.example", "").as_bytes(),
    );
    assert_eq!(evil.status, 403);
    let rebound = raw(
        &served.url,
        request(&in_path, "evil.example:80", "").as_bytes(),
    );
    assert_eq!(rebound.status, 403);
    let foreign = request(&in_path, &host, "Origin: http://evil.example\r\n");
    assert_eq!(raw(&served.url, foreign.as_bytes()).status, 403);
    let own = request(&in_path, &host, &format!("Origin: http://{host}\r\n"));
    assert_eq!(raw(&served.url, own.as_bytes()).status, 200);
    let get = format!("GET {in_path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    assert_eq!(raw(&served.url, get.as_bytes()).status, 405);
}

#[test]
fn refuses_oversized_and_slow_requests() {
    let served = serve("limits", "");
    let host = host_port(&served.url);
    let in_path = format!("/mcp/{}", served.token);
    let large = format!(
        "POST {in_path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Content-Length: 99999999\r\n\r\n"
    );
    assert_eq!(raw(&served.url, large.as_bytes()).status, 413);
    let header = format!("X-Long: {}\r\n", "a".repeat(20_000));
    let long = format!("POST {in_path} HTTP/1.1\r\nHost: {host}\r\n{header}\r\n");
    assert_eq!(raw(&served.url, long.as_bytes()).status, 431);
    let chunked =
        format!("POST {in_path} HTTP/1.1\r\nHost: {host}\r\nTransfer-Encoding: chunked\r\n\r\n");
    assert_eq!(raw(&served.url, chunked.as_bytes()).status, 411);
    let started = Instant::now();
    let slow = format!("POST {in_path} HTTP/1.1\r\nHost: {host}\r\n");
    assert_eq!(raw(&served.url, slow.as_bytes()).status, 408);
    assert!(started.elapsed() < Duration::from_secs(30));
    let not_json = raw_post(&served, "{");
    assert_eq!(not_json.json()["error"]["code"], -32700);
    let batch = raw_post(&served, "[]");
    assert_eq!(batch.json()["error"]["code"], -32600);
}

fn raw_post(served: &Served, body: &str) -> Answer {
    let auth = bearer(served);
    post(served, &[("Authorization", &auth)], body)
}

#[test]
fn serves_many_clients_and_survives_those_that_go_away() {
    let served = serve("clients", "");
    let host = host_port(&served.url);
    for _ in 0..20 {
        let mut stream = TcpStream::connect(&host).must("a connection");
        stream
            .write_all(b"POST /mcp HTTP/1.1\r\nHost: ")
            .must("half a request");
    }
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    wait_for_service(&served, &list);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..10 {
                    let found = tool_ok(&served, "find", json!({ "text": "name" }));
                    assert!(found["page"]["total"].as_u64().must("a count") >= 1);
                }
            });
        }
    });
    let idle = hold_idle_connections(&served, &host, 16);
    let deadline = Instant::now() + Duration::from_secs(10);
    while raw_post(&served, &list).status != 503 {
        assert!(
            Instant::now() < deadline,
            "the server took a 17th connection"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(idle);
    wait_for_service(&served, &list);
}

/// Opens connections that the server keeps. A connection that the server refuses because
/// an earlier one still closes is replaced.
fn hold_idle_connections(served: &Served, host: &str, count: usize) -> Vec<TcpStream> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{ping}",
        bearer(served),
        ping.len()
    );
    let mut held = Vec::with_capacity(count);
    while held.len() < count {
        assert!(Instant::now() < deadline, "the server kept too few");
        let mut stream = TcpStream::connect(host).must("an idle connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .must("a timeout");
        stream.write_all(request.as_bytes()).ok();
        let mut start = [0_u8; 12];
        if stream.read_exact(&mut start).is_ok() && start == *b"HTTP/1.1 200" {
            held.push(stream);
        }
    }
    held
}

fn wait_for_service(served: &Served, body: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while raw_post(served, body).status != 200 {
        assert!(Instant::now() < deadline, "the server did not recover");
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct Bridge {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Bridge {
    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").must("a line to the bridge");
        self.input.flush().must("the line goes out");
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.output
            .read_line(&mut line)
            .must("a line from the bridge");
        serde_json::from_str(&line).must("a JSON line")
    }
}

#[test]
fn a_stdio_client_works_through_the_bridge() {
    let served = serve("bridge", "");
    let mut child = oxabl_schema(&served.folder)
        .args(["mcp-stdio", "--url", &served.url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .must("the bridge starts");
    let input = child.stdin.take().must("the input of the bridge");
    let output = BufReader::new(child.stdout.take().must("the output of the bridge"));
    let mut bridge = Bridge {
        child,
        input,
        output,
    };
    bridge.send(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "stdio", "version": "1" } } }),
    );
    assert_eq!(bridge.receive()["result"]["protocolVersion"], "2025-11-25");
    bridge.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    bridge.send(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "project", "arguments": {} } }));
    let answer = bridge.receive();
    assert_eq!(answer["id"], 2);
    assert_eq!(
        answer["result"]["structuredContent"]["result"]["table_count"],
        2
    );
    bridge.send(
        &json!({ "jsonrpc": "2.0", "id": "three", "method": "server/discover",
        "params": { "_meta": {
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientCapabilities": {} } } }),
    );
    assert_eq!(bridge.receive()["result"]["supportedVersions"][0], MODERN);
    drop(bridge.input);
    let status = bridge.child.wait().must("the bridge ends");
    assert!(status.success());
}

#[test]
fn files_outside_the_project_folder_need_a_folder_that_the_person_allowed() {
    let other = folder("elsewhere");
    let target = other.join("out.df").display().to_string();
    let served = serve("folders-refused", "edit");
    let refused = tool_error(&served, "export_df", json!({ "path": target }));
    assert_eq!(refused["error"], "not_allowed");
    let message = refused["message"].as_str().must("a message");
    assert!(message.contains("--allow-folder"), "{message}");
    assert!(!other.join("out.df").exists());
    drop(served);

    let flag = other.display().to_string();
    let served = serve_with("folders-allowed", "edit", &["--allow-folder", &flag]);
    tool_ok(&served, "export_df", json!({ "path": target }));
    assert!(other.join("out.df").exists());
    let inside = served.folder.join("inside.df").display().to_string();
    tool_ok(&served, "export_df", json!({ "path": inside }));
}

#[test]
fn the_folders_of_the_app_are_never_written() {
    let served = serve("own-folders", "edit");
    let own = served.folder.join("config/oxabl-schema");
    for given in [
        "config/oxabl-schema/out.df",
        "config/oxabl-schema/new/out.df",
    ] {
        let refused = tool_error(&served, "export_df", json!({ "path": given }));
        assert_eq!(refused["error"], "not_allowed");
        assert_eq!(
            refused["message"],
            format!("{given} is in a folder of the app's own. Give another path.")
        );
    }
    let report = json!({ "path": own.join("page.html").display().to_string() });
    tool_error(&served, "export_report", report);
    assert!(!own.join("out.df").exists() && !own.join("page.html").exists());
    tool_ok(&served, "export_df", json!({ "path": "config/out.df" }));
}

#[cfg(unix)]
fn interrupt(served: &Served) {
    let pid = served.child.id().to_string();
    let sent = Command::new("kill")
        .args(["-INT", &pid])
        .status()
        .must("kill runs");
    assert!(sent.success());
}

#[cfg(unix)]
fn ended_within(served: &mut Served, time: Duration) -> Option<std::process::ExitStatus> {
    let started = std::time::Instant::now();
    while started.elapsed() < time {
        if let Some(status) = served.child.try_wait().must("the state of the server") {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[cfg(unix)]
#[test]
fn ctrl_c_stops_a_server_that_has_nothing_to_finish() {
    let mut served = serve("ctrl-c-idle", "read");
    interrupt(&served);
    let status = ended_within(&mut served, Duration::from_secs(5)).must("the server ends");
    assert!(status.success(), "{status:?}");
}

#[cfg(unix)]
#[test]
fn ctrl_c_waits_for_a_program_and_a_second_one_stops_it() {
    let mut served = serve_with(
        "ctrl-c-busy",
        "database,programs",
        &["--connection", "slow"],
    );
    tool_ok(&served, "connect", json!({ "name": "slow" }));
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "run_abl", "arguments": { "abl": "MESSAGE 1.", "confirm": "slow" } } });
    let body = body.to_string();
    let host = host_port(&served.url);
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        bearer(&served),
        body.len()
    );
    TcpStream::connect(&host)
        .must("a connection")
        .write_all(request.as_bytes())
        .must("the request");
    std::thread::sleep(Duration::from_millis(1500));
    interrupt(&served);
    let stderr = served.child.stderr.take().must("the errors of the server");
    let mut line = String::new();
    BufReader::new(stderr)
        .read_line(&mut line)
        .must("a line of the server");
    assert_eq!(
        line.trim(),
        "Waiting for run_abl to end. Press Ctrl+C again to stop it now."
    );
    assert!(ended_within(&mut served, Duration::from_millis(800)).is_none());
    interrupt(&served);
    let status = ended_within(&mut served, Duration::from_secs(10)).must("the server ends");
    assert!(status.success(), "nobody reads its errors now: {status:?}");
}

fn bridge_without_url(folder: &Path) -> Bridge {
    let mut child = oxabl_schema(folder)
        .args(["mcp-stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .must("the bridge starts");
    let input = child.stdin.take().must("the input of the bridge");
    let output = BufReader::new(child.stdout.take().must("the output of the bridge"));
    Bridge {
        child,
        input,
        output,
    }
}

#[test]
fn the_bridge_finds_the_server_by_the_address_that_it_wrote() {
    let mut served = serve("address", "");
    let file = served.folder.join("config/oxabl-schema/mcp-address");
    let written = std::fs::read_to_string(&file).must("the address file");
    assert_eq!(written.trim(), served.url);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file)
            .must("the file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let mut bridge = bridge_without_url(&served.folder);
    bridge.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "project", "arguments": {} } }));
    let answer = bridge.receive();
    assert_eq!(
        answer["result"]["structuredContent"]["result"]["table_count"], 2,
        "{answer}"
    );
    drop(bridge.input);
    bridge.child.wait().must("the bridge ends");
    #[cfg(unix)]
    {
        interrupt(&served);
        ended_within(&mut served, Duration::from_secs(5)).must("the server ends");
        assert!(!file.exists(), "a clean stop removes the address");
    }
}

#[test]
fn a_stale_address_never_gets_the_token() {
    let folder = folder("stale-address");
    let token_path = folder.join("config/oxabl-schema/mcp-token");
    let token = oxabl_schema_mcp::token::load_or_create(&token_path).must("a token");
    let impostor = std::net::TcpListener::bind("127.0.0.1:0").must("a port");
    let url = format!("http://{}/mcp", impostor.local_addr().must("an address"));
    std::fs::write(folder.join("config/oxabl-schema/mcp-address"), &url).must("the file");
    let heard = std::thread::spawn(move || {
        let mut heard = String::new();
        for stream in impostor.incoming().take(2) {
            let mut stream = stream.must("a client");
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .must("a timeout");
            let mut bytes = [0_u8; 4096];
            let count = stream.read(&mut bytes).unwrap_or(0);
            heard.push_str(&String::from_utf8_lossy(&bytes[..count]));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 64\r\nConnection: close\r\n\r\n")
                .ok();
            stream.write_all("0".repeat(64).as_bytes()).ok();
        }
        heard
    });
    let mut bridge = bridge_without_url(&folder);
    for id in 1..=2 {
        bridge.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
        let answer = bridge.receive();
        let message = answer["error"]["message"].as_str().must("an error");
        assert!(message.contains("did not send the token"), "{message}");
    }
    drop(bridge.input);
    bridge.child.wait().must("the bridge ends");
    let heard = heard.join().must("the impostor");
    assert!(heard.contains("POST /prove "), "{heard}");
    assert!(
        !heard.contains(&token),
        "the impostor got the token: {heard}"
    );
}
