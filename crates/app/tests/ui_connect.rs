//! Connect, Guide and Settings, driven through real input events.
//!
//! The database is the fake runtime: this test program starts itself as the
//! fake when its arguments name it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, SharedString, TestAppContext, Window,
    base::Root, px, size,
};
use oxabl_schema_api::{Command, ConnectionState, Reply};
use oxabl_schema_app::{Options, Shell, theme};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: &str = "|";
const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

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

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    path.join(name).display().to_string()
}

/// The command that starts this program as the fake, as a person types it.
fn fake_command() -> String {
    let exe = std::env::current_exe().unwrap_or_else(|error| panic!("the test program: {error}"));
    let args = ["--df", &fixture("shop.df"), "-p", "{program}"].join(SEPARATOR);
    format!(
        "{} fake_avm --exact --nocapture {FAKE}{args}",
        exe.display()
    )
}

fn folder(test: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui")
        .join(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).unwrap_or_else(|error| panic!("an old folder: {error}"));
    }
    std::fs::create_dir_all(&path).unwrap_or_else(|error| panic!("a test folder: {error}"));
    path
}

fn open(cx: &mut TestAppContext, test: &str, file: bool) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let mut options = Options::ephemeral();
    options.settings = Some(folder(test).join("settings.json"));
    options.file = file.then(|| "/work/sp2k.df".into());
    let mut shell = None;
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    (handle.into(), shell)
}

fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window, cx)
            })
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
        if done {
            return;
        }
        assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn act(cx: &mut TestAppContext, handle: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
    cx.run_until_parked();
}

fn label(window: &Window, id: &str) -> String {
    window
        .try_find(SharedString::from(id.to_string()))
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

fn click(window: &mut Window, id: &str, cx: &mut App) {
    window.click(SharedString::from(id.to_string()), cx);
}

#[gpui_kit::test]
fn adds_a_connection_tests_it_and_connects(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, "connect", false);
    act(cx, handle, |window, cx| {
        assert_eq!(window.find("go-changes").disabled(), Some(true));
        click(window, "status-connection", cx);
    });
    wait_until(cx, handle, "the dialog", |window, _| {
        window.try_find("connect-form").is_some()
    });
    act(cx, handle, |window, cx| {
        click(window, "connect-test", cx);
        assert_eq!(
            label(window, "connect-status"),
            "Give the connection a name."
        );
        click(window, "connect-name", cx);
        window.input("shop", cx);
        click(window, "connect-place-command", cx);
        click(window, "connect-command", cx);
        window.input(&fake_command(), cx);
        click(window, "connect-test", cx);
    });
    wait_until(cx, handle, "the test", |window, _| {
        label(window, "connect-status").starts_with("Connected to")
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    let client = cx.update(|cx| session.read(cx).client().clone());
    assert_eq!(
        client.call(Command::Connections),
        Ok(Reply::Connections(Vec::new())),
        "Test saves nothing"
    );
    assert_eq!(
        client.call(Command::ConnectionState),
        Ok(Reply::ConnectionState(ConnectionState::Disconnected)),
        "Test does not connect"
    );
    act(cx, handle, |window, cx| click(window, "connect-ok", cx));
    wait_until(cx, handle, "the connection", move |window, cx| {
        let connected = matches!(
            session.read(cx).connection,
            ConnectionState::Connected { .. }
        );
        connected && window.try_find("connect-form").is_none()
    });
    wait_until(cx, handle, "the status bar", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
}

#[gpui_kit::test]
fn opens_the_guide_beside_a_screen_searches_and_goes_back(cx: &mut TestAppContext) {
    let (handle, _) = open(cx, "guide", true);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label("Customer").path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_until(cx, handle, "the inspector", |window, _| {
        window.try_find("inspector-panel").is_some()
    });
    act(cx, handle, |window, cx| window.press("f1", cx));
    wait_until(cx, handle, "the guide", |window, _| {
        window.try_find("guide-panel").is_some() && label(window, "guide-body") == "Edit"
    });
    act(cx, handle, |window, cx| {
        assert!(window.try_find("inspector-panel").is_none());
        for column in 0..4 {
            let header = window.find(ElementId::NamedInteger("grid-column".into(), column));
            let panel = window.find("guide-panel").bounds();
            assert!(
                header.visible() && header.bounds().right() <= panel.left(),
                "{column}"
            );
        }
        click(window, "guide-search", cx);
        window.input("password", cx);
    });
    wait_until(cx, handle, "a hit in the panel", |window, _| {
        window
            .try_find(ElementId::NamedInteger("guide-hit".into(), 0))
            .is_some()
    });
    act(cx, handle, |window, cx| window.press("enter", cx));
    act(cx, handle, |window, _| {
        assert!(window.try_find("guide-hits").is_none());
        assert_ne!(label(window, "guide-body"), "Edit");
    });
    act(cx, handle, |window, cx| window.press("escape", cx));
    act(cx, handle, |window, _| {
        assert!(window.try_find("guide-panel").is_none());
        assert!(window.try_find("inspector-panel").is_some());
    });
    act(cx, handle, |window, cx| click(window, "go-guide", cx));
    let before = cx
        .update_window(handle, |_, window, _| label(window, "guide-body"))
        .unwrap_or_default();
    act(cx, handle, |window, cx| {
        assert!(window.try_find("guide-panel").is_none());
        click(window, "guide-search", cx);
        window.input("undo", cx);
    });
    wait_until(cx, handle, "a hit", |window, _| {
        window
            .try_find(ElementId::NamedInteger("guide-hit".into(), 0))
            .is_some()
    });
    act(cx, handle, |window, cx| window.press("enter", cx));
    let opened = cx
        .update_window(handle, |_, window, _| label(window, "guide-body"))
        .unwrap_or_default();
    act(cx, handle, |window, cx| {
        click(window, "guide-back", cx);
        if opened != before {
            assert_eq!(label(window, "guide-body"), before);
        }
    });
    assert!(!opened.is_empty());
}

#[gpui_kit::test]
fn changes_the_theme_and_turns_on_the_mcp_server(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, "settings", false);
    act(cx, handle, |window, cx| click(window, "go-settings", cx));
    act(cx, handle, |window, cx| {
        click(window, "theme-dark", cx);
        click(window, "text-larger", cx);
    });
    cx.update(|cx| {
        let look = theme::Look::global(cx);
        assert!(look.palette.dark);
        assert_eq!(look.scale, 110);
    });
    act(cx, handle, |window, cx| click(window, "mcp-on", cx));
    wait_until(cx, handle, "the server", |window, _| {
        label(window, "mcp-claude")
            .starts_with("claude mcp add --transport http oxabl-schema http://127.0.0.1:")
    });
    act(cx, handle, |window, cx| {
        let line = label(window, "mcp-claude");
        assert!(line.contains("Bearer ••••"), "{line}");
        click(window, "mcp-claude-copy", cx);
    });
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert!(
        copied.contains("Bearer ") && !copied.contains('•'),
        "{copied}"
    );
    act(cx, handle, |window, cx| click(window, "mcp-reveal", cx));
    act(cx, handle, |window, _| {
        assert_eq!(label(window, "mcp-claude"), copied);
    });
    act(cx, handle, |window, cx| {
        window.scroll(
            "settings",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-300.))),
            cx,
        );
        window.render_frame(cx);
        let switch = window.find("mcp-rows");
        assert!(switch.visible(), "{:?}", switch.bounds());
        click(window, "mcp-rows", cx);
        window.scroll(
            "settings",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(300.))),
            cx,
        );
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    cx.update(|cx| {
        let mcp = mcp.read(cx);
        assert!(mcp.permissions.rows && !mcp.permissions.edit);
    });
    act(cx, handle, |window, cx| {
        assert_eq!(label(window, "status-mcp"), "MCP on");
        click(window, "mcp-on", cx);
    });
    wait_until(cx, handle, "the server to stop", |window, _| {
        label(window, "status-mcp") == "MCP off"
    });
    let saved =
        std::fs::read_to_string(folder_path("settings").join("settings.json")).unwrap_or_default();
    assert!(
        saved.contains("\"dark\"") && saved.contains("rows"),
        "{saved}"
    );
}

fn folder_path(test: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui")
        .join(test)
}
