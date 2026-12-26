//! What the window does while an assistant changes a database through its MCP server, over the
//! fake ABL runtime. The test program starts itself as the fake: its test `fake_avm` serves
//! when its arguments name it.

use std::io::Write as _;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, SharedString, TestAppContext, Window,
    base::Root, px, size,
};
use oxabl_schema_api::{Access, Command, Connection, ConnectionState, Reply};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;
use serde_json::json;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const WAIT: Duration = Duration::from_secs(20);
const SHOP: &str = include_str!("../../link/tests/fixtures/shop.df");

trait Sure<T> {
    fn sure(self) -> T;
}

impl<T, E: std::fmt::Debug> Sure<T> for Result<T, E> {
    fn sure(self) -> T {
        self.unwrap_or_else(|error| panic!("{error:?}"))
    }
}

impl<T> Sure<T> for Option<T> {
    fn sure(self) -> T {
        self.unwrap_or_else(|| panic!("a value is there"))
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

fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().sure().display().to_string();
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe,
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn folder(test: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui-mcp")
        .join(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).sure();
    }
    std::fs::create_dir_all(&path).sure();
    path
}

/// A window with the shop schema open, a Develop connection `dev` that the person connected,
/// and settings that allow the switches of `allow`.
fn open(cx: &mut TestAppContext, test: &str, allow: &str) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let base = folder(test);
    let settings = base.join("settings.json");
    std::fs::write(&settings, json!({ "mcp_allow": allow }).to_string()).sure();
    let world = MemoryWorld::new();
    world.put("/work/shop.df", SHOP.as_bytes());
    let parts = Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    };
    let client = Client::start(parts);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    let words: Vec<String> = vec![
        "--df".into(),
        fixtures.join("shop.df").display().to_string(),
        "--rows".into(),
        fixtures.join("shop.rows").display().to_string(),
        "--fault".into(),
        "slow@RUN".into(),
        "-p".into(),
        "{program}".into(),
    ];
    let save = Command::SaveConnection {
        connection: Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(base.display().to_string()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: Vec::new(),
        },
    };
    client.call(save).sure();
    let other = Command::SaveConnection {
        connection: Connection {
            name: "other".into(),
            command: fake(&words),
            directory: Some(base.display().to_string()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: Vec::new(),
        },
    };
    client.call(other).sure();
    let reply = client.call(Command::Connect { name: "dev".into() }).sure();
    assert!(matches!(
        reply,
        Reply::ConnectionState(ConnectionState::Connected { .. })
    ));
    let mut options = Options::ephemeral();
    options.settings = Some(settings);
    options.file = Some("/work/shop.df".into());
    let mut shell = None;
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    (handle.into(), shell.sure())
}

fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window)
            })
            .sure();
        if done {
            return;
        }
        if started.elapsed() >= WAIT {
            let labels = cx
                .update_window(handle, |_, window, _| {
                    window
                        .elements()
                        .into_iter()
                        .filter_map(|e| e.label().map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            panic!("timed out waiting for {what}; the window shows {labels:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn act(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .sure();
    cx.run_until_parked();
}

fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window
        .try_find(id)
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

/// Turns the server on in Settings, and gives its address and token.
fn serve(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    shell: &Entity<Shell>,
) -> (String, String) {
    wait_until(cx, handle, "the project", |window| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    wait_until(cx, handle, "the server", |window| {
        label(window, "mcp-url").starts_with("http://127.0.0.1:")
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    cx.update(|cx| {
        let mcp = mcp.read(cx);
        (mcp.url.clone().sure(), mcp.token.clone().sure())
    })
}

/// Calls a tool and gives the structured answer.
fn call(
    address: &str,
    token: &str,
    tool: &str,
    arguments: &serde_json::Value,
) -> serde_json::Value {
    use std::io::Read as _;
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    })
    .to_string();
    let host = address
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or_default()
        .to_string();
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(&host).sure();
    stream.set_read_timeout(Some(WAIT)).sure();
    stream.write_all(request.as_bytes()).sure();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).sure();
    let (_, text) = answer.split_once("\r\n\r\n").sure();
    let message: serde_json::Value = serde_json::from_str(text).sure();
    message["result"]["structuredContent"].clone()
}

/// Sends a call of a tool and hangs up at once.
fn call_and_leave(address: &str, token: &str, tool: &str, arguments: &serde_json::Value) {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    })
    .to_string();
    let host = address
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or_default()
        .to_string();
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(&host).sure();
    stream.write_all(request.as_bytes()).sure();
}

#[gpui_kit::test]
fn the_server_is_turned_off_during_a_program_only_after_a_question(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, "turn-off", "database,programs");
    let (address, token) = serve(cx, handle, &shell);
    let program = json!({ "abl": "MESSAGE \"hi\".", "confirm": "dev" });
    call_and_leave(&address, &token, "run_abl", &program);
    wait_until(cx, handle, "the program", |window| {
        label(window, "mcp-busy") == "An assistant runs an ABL program."
    });

    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("apply-stop").is_some(), "the question");
        window.press("escape", cx);
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert_eq!(label(window, "status-mcp"), "MCP on");
        assert_eq!(
            label(window, "mcp-busy"),
            "An assistant runs an ABL program."
        );
    });

    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from("apply-stop"), cx);
    });
    wait_until(cx, handle, "the server to stop", |window| {
        label(window, "status-mcp") == "MCP off" && window.try_find("mcp-busy").is_none()
    });
    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    let started = Instant::now();
    let state = client.call(Command::ConnectionState).sure();
    assert!(matches!(state, Reply::ConnectionState(_)));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the program was stopped, so the engine is free"
    );
}

#[gpui_kit::test]
fn a_person_can_stop_what_an_assistant_runs(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, "stop", "database,programs");
    let (address, token) = serve(cx, handle, &shell);
    let program = json!({ "abl": "MESSAGE \"hi\".", "confirm": "dev" });
    call_and_leave(&address, &token, "run_abl", &program);
    wait_until(cx, handle, "the program", |window| {
        window.try_find("mcp-busy").is_some()
    });
    act(cx, handle, |window, cx| {
        let entry = oxabl_schema_app::actions::PALETTE
            .iter()
            .find(|entry| entry.label == "Quit")
            .sure();
        window.dispatch_action((entry.action)(), cx);
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("apply-stop").is_some(), "a quit asks first");
        window.press("escape", cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-stop"), cx);
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from("apply-stop"), cx);
    });
    wait_until(cx, handle, "the program to stop", |window| {
        window.try_find("mcp-busy").is_none()
    });
    act(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert_eq!(label(window, "status-mcp"), "MCP on");
    });
}

#[gpui_kit::test]
fn an_assistant_uses_only_the_develop_connections_that_the_person_connected(
    cx: &mut TestAppContext,
) {
    let (handle, shell) = open(cx, "develop", "database");
    let (address, token) = serve(cx, handle, &shell);
    let refused = call(&address, &token, "connect", &json!({ "name": "other" }));
    assert_eq!(refused["error"], "not_allowed", "{refused}");
    let connected = call(&address, &token, "connect", &json!({ "name": "dev" }));
    assert_eq!(connected["result"]["state"], "connected", "{connected}");
    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    client
        .call(Command::Connect {
            name: "other".into(),
        })
        .sure();
    let started = Instant::now();
    loop {
        let answer = call(&address, &token, "connect", &json!({ "name": "other" }));
        if answer["result"]["state"] == "connected" {
            break;
        }
        assert!(started.elapsed() < WAIT, "{answer}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[gpui_kit::test]
fn a_server_that_is_turned_off_while_it_starts_does_not_come_on(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, "off-while-starting", "database");
    wait_until(cx, handle, "the project", |window| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
        window.click(SharedString::from("mcp-on"), cx);
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    let started = Instant::now();
    while cx.update(|cx| mcp.read(cx).starting) {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert!(started.elapsed() < WAIT, "the start did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    act(cx, handle, |window, cx| window.render_frame(cx));
    cx.update(|cx| {
        let mcp = mcp.read(cx);
        assert!(!mcp.is_on(), "the server is off");
        assert!(mcp.url.is_none());
    });
    act(cx, handle, |window, _| {
        assert_eq!(label(window, "status-mcp"), "MCP off");
    });
}
