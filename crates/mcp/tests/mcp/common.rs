//! A client of the server over a socket, and the rigs that start the server.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use oxabl_schema_api::{Access, Command, Connection};
use oxabl_schema_engine::{Client, MemoryShelf, Parts, PathKind, RealWorld, World};
use oxabl_schema_link::AblDialer;
use oxabl_schema_mcp::{
    ANSWER_BYTES_MAX, Develop, Disk, Permissions, RealDisk, Server, ServerOptions,
};
use serde_json::{Value, json};

pub const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub const MODERN: &str = "2026-07-28";
pub const SHOP: &str = include_str!("../../../link/tests/fixtures/shop.df");
pub const SPORTS: &str = include_str!("../../../image/tests/fixtures/sp2k.df");

/// A password in the command of a saved connection. No answer of the server may hold it.
pub const SECRET: &str = "hunter2";
const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';

pub const ALL: Permissions = Permissions {
    edit: true,
    database: true,
    rows: true,
    programs: true,
};
pub const NONE: Permissions = Permissions {
    edit: false,
    database: false,
    rows: false,
    programs: false,
};

/// `expect` for the helpers of a test, where the lints refuse it.
pub trait Must<T> {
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

pub fn serve_fake_when_asked() {
    let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    else {
        return;
    };
    let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}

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

/// Real files, connections in memory.
struct TestWorld {
    connections: Mutex<Vec<Connection>>,
    clock: AtomicU64,
}

impl World for TestWorld {
    fn now_ms(&self) -> i64 {
        i64::try_from(self.clock.fetch_add(1000, Ordering::Relaxed)).unwrap_or(0)
    }

    fn author(&self) -> String {
        "tester".into()
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            note_scratch_write(parent);
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, bytes).map_err(|error| error.to_string())
    }

    fn kind(&self, path: &Path) -> Result<PathKind, String> {
        RealWorld::new().kind(path)
    }

    fn remove(&self, path: &Path) -> Result<(), String> {
        RealWorld::new().remove(path)
    }

    fn connections(&self) -> Result<Vec<Connection>, String> {
        let list = self.connections.lock();
        Ok(list.unwrap_or_else(PoisonError::into_inner).clone())
    }

    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        let mut list = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *list = connections.to_vec();
        Ok(())
    }
}

static SCRATCH: Mutex<Vec<(PathBuf, Option<u32>)>> = Mutex::new(Vec::new());
static SCRATCH_ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Holds the tests that read `.df` resources one after the other, so that each can count the
/// scratch folders of the server.
pub fn scratch_lock() -> std::sync::MutexGuard<'static, ()> {
    SCRATCH_ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Remembers the folder of a file that the server writes for its own use, with its mode.
fn note_scratch_write(folder: &Path) {
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let prefix = format!("oxabl-schema-{}-", std::process::id());
    if !name.is_some_and(|name| name.starts_with(&prefix)) {
        return;
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(folder)
            .ok()
            .map(|found| found.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let mode = None;
    SCRATCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((folder.to_path_buf(), mode));
}

/// The scratch folders that the server wrote in so far, each with its mode on Unix.
pub fn scratch_writes() -> Vec<(PathBuf, Option<u32>)> {
    SCRATCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// What a rig starts with.
pub struct Start<'a> {
    pub permissions: Permissions,
    /// The `.df` text of the first version of the open project, if one is open.
    pub df: Option<&'a str>,
    /// Whether a saved connection `shop` leads to the fake runtime.
    pub database: bool,
}

/// A running server, a folder of its own, and a client of it.
pub struct Rig {
    pub server: Server,
    pub folder: PathBuf,
    pub host: String,
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.folder).ok();
    }
}

pub fn path(rig_folder: &Path, name: &str) -> String {
    rig_folder.join(name).display().to_string()
}

fn fresh_folder() -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("mcp-{}-{count}", std::process::id()));
    std::fs::remove_dir_all(&folder).ok();
    std::fs::create_dir_all(&folder).must("a folder");
    folder
}

fn broken_connection() -> Connection {
    Connection {
        name: "broken".into(),
        command: vec!["/nonexistent/runtime".into(), "-P".into(), SECRET.into()],
        directory: None,
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: Vec::new(),
    }
}

fn shop_connection(folder: &Path, name: &str, extra: &[&str]) -> Connection {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    let mut command: Vec<String> = vec![
        "--df".into(),
        fixtures.join("shop.df").display().to_string(),
        "--rows".into(),
        fixtures.join("shop.rows").display().to_string(),
        "--state".into(),
        "{directory}/state".into(),
        "-p".into(),
        "{program}".into(),
        "-U".into(),
        "operator".into(),
        "-P".into(),
        SECRET.into(),
    ];
    command.extend(extra.iter().map(|word| (*word).to_string()));
    let runtime = folder.join("runtime");
    std::fs::create_dir_all(&runtime).must("the runtime folder");
    let scratch = fake(&["-p".into(), "{program}".into()]);
    command = fake(&command);
    Connection {
        name: name.into(),
        command,
        directory: Some(runtime.display().to_string()),
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: scratch,
    }
}

pub fn rig(start: &Start<'_>) -> Rig {
    rig_on(start, Box::new(RealDisk))
}

/// A rig whose checks of paths look at `disk`.
pub fn rig_on(start: &Start<'_>, disk: Box<dyn Disk>) -> Rig {
    let folder = fresh_folder();
    let world = TestWorld {
        connections: Mutex::new(Vec::new()),
        clock: AtomicU64::new(1_700_000_000_000),
    };
    if start.database {
        world
            .save_connections(&[
                shop_connection(&folder, "shop", &[]),
                broken_connection(),
                shop_connection(&folder, "slow", &["--fault", "slow@ROWS"]),
                shop_connection(&folder, "lagging", &["--line-delay", "150"]),
                shop_connection(&folder, "sluggish", &["--line-delay", "20"]),
                shop_connection(&folder, "stuck", &["--fault", "slow@RUN"]),
            ])
            .must("connections");
    }
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    if let Some(df) = start.df {
        let df_path = path(&folder, "schema.df");
        std::fs::write(&df_path, df).must("the .df file");
        let create = Command::CreateProject {
            path: path(&folder, "project.oxs"),
            df: Some(df_path),
        };
        client.call(create).must("the project");
    }
    let options = ServerOptions {
        port: 0,
        token: TOKEN.into(),
        permissions: start.permissions,
    };
    let server = Server::start_with_disk(client, options, disk).must("the server");
    let develop = ["shop", "slow", "lagging", "sluggish", "stuck"].map(str::to_string);
    server.set_develop(Develop::new(&develop));
    let host = format!("127.0.0.1:{}", server.port());
    Rig {
        server,
        folder,
        host,
    }
}

/// A rig with the shop schema open and no database.
pub fn shop(permissions: Permissions) -> Rig {
    rig(&Start {
        permissions,
        df: Some(SHOP),
        database: false,
    })
}

/// A rig with the sports schema open.
pub fn sports(permissions: Permissions) -> Rig {
    rig(&Start {
        permissions,
        df: Some(SPORTS),
        database: false,
    })
}

/// A rig with no project open.
pub fn empty(permissions: Permissions) -> Rig {
    rig(&Start {
        permissions,
        df: None,
        database: false,
    })
}

/// A rig with the shop schema open and a connection `shop` to the fake runtime.
pub fn shop_database(permissions: Permissions) -> Rig {
    rig(&Start {
        permissions,
        df: Some(SHOP),
        database: true,
    })
}

pub struct Answer {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).must("a JSON answer")
    }

    pub fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    }
}

pub fn parse_answer(bytes: &[u8]) -> Answer {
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

/// The longest that an answer takes in a test. A server that takes longer is stuck.
const ANSWER_TIME: Duration = Duration::from_secs(7);

/// Sends raw bytes and reads the answer to the end.
pub fn exchange(host: &str, bytes: &[u8]) -> Answer {
    exchange_within(host, bytes, ANSWER_TIME)
}

/// Sends raw bytes and reads the answer to the end, for a server that is slow on purpose.
pub fn exchange_within(host: &str, bytes: &[u8], time: Duration) -> Answer {
    let mut stream = TcpStream::connect(host).must("a connection");
    stream.set_read_timeout(Some(time)).must("a timeout");
    stream.write_all(bytes).must("the request");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).must("the answer");
    parse_answer(&answer)
}

/// A POST of `body` to `path` that names every header in `headers` and no other, but the
/// length and the end of the connection.
pub fn post_bytes(path: &str, headers: &[(&str, &str)], body: &str) -> Vec<u8> {
    let mut text = format!("POST {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    text.into_bytes()
}

impl Rig {
    pub fn bearer(&self) -> String {
        format!("Bearer {TOKEN}")
    }

    /// A POST of JSON that has every header it needs, and `extra` besides.
    pub fn post(&self, extra: &[(&str, &str)], body: &str) -> Answer {
        let auth = self.bearer();
        let mut headers = vec![
            ("Host", self.host.as_str()),
            ("Content-Type", "application/json"),
            ("Authorization", auth.as_str()),
        ];
        headers.extend_from_slice(extra);
        exchange(&self.host, &post_bytes("/mcp", &headers, body))
    }

    /// One message of the earlier protocol, which has no `_meta` and needs no header.
    pub fn message(&self, method: &str, params: &Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let answer = self.post(&[], &body.to_string());
        assert_eq!(
            answer.status,
            200,
            "{method}: {}",
            String::from_utf8_lossy(&answer.body)
        );
        answer.json()
    }

    /// The `result` of a tool call, whether the tool worked or not.
    pub fn tool(&self, name: &str, arguments: &Value) -> Value {
        let message = self.message(
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        );
        let result = message.get("result").cloned();
        let result = result.unwrap_or_else(|| panic!("{name}: {message}"));
        let structured = result["structuredContent"].to_string();
        let everything = result.to_string();
        assert!(
            !everything.contains(SECRET),
            "{name}: the password is in the answer"
        );
        assert!(
            !everything.contains("OXSFAKE"),
            "{name}: the command is in the answer"
        );
        assert!(
            structured.len() <= ANSWER_BYTES_MAX,
            "{name}: {} bytes",
            structured.len()
        );
        result
    }

    /// The structured answer of a tool that must work.
    pub fn ok(&self, name: &str, arguments: &Value) -> Value {
        let result = self.tool(name, arguments);
        assert_eq!(result["isError"], false, "{name} {arguments}: {result}");
        let text = result["content"][0]["text"].as_str().must("a text content");
        let parsed: Value = serde_json::from_str(text).must("the text is the JSON of the result");
        assert_eq!(parsed, result["structuredContent"]);
        result["structuredContent"].clone()
    }

    /// The structured error of a tool that must fail, with its text.
    pub fn fails(&self, name: &str, arguments: &Value) -> Value {
        let result = self.tool(name, arguments);
        assert_eq!(result["isError"], true, "{name} {arguments}: {result}");
        let structured = result["structuredContent"].clone();
        assert_eq!(result["content"][0]["text"], structured["message"]);
        structured
    }

    /// The message of a tool that must fail.
    pub fn failure_message(&self, name: &str, arguments: &Value) -> String {
        let structured = self.fails(name, arguments);
        structured["message"].as_str().must("a message").to_string()
    }
}

/// Adds a table with `fields` fields, each with a description of 30,000 characters.
pub fn add_big_table(rig: &Rig, table: &str, fields: usize) {
    let mut df = format!("ADD TABLE \"{table}\"\n  AREA \"Schema Area\"\n\n");
    for at in 0..fields {
        df.push_str(&format!(
            "ADD FIELD \"F{at}\" OF \"{table}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  \
             POSITION {}\n  DESCRIPTION \"{}\"\n  ORDER {}\n\n",
            at + 2,
            "a".repeat(30_000),
            (at + 1) * 10
        ));
    }
    rig.ok(
        "edit_schema",
        &json!({ "edits": [{ "edit": "add", "df": df }] }),
    );
}
