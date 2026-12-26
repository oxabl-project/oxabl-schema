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
use oxabl_schema_api::{Access, Command, Connection, ConnectionState, Reply, RowQuery};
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
    fake_words(&[]).join(" ")
}

/// The words that start this program as the fake of the shop, with `extra` words for the fake.
fn fake_words(extra: &[&str]) -> Vec<String> {
    let exe = std::env::current_exe().unwrap_or_else(|error| panic!("the test program: {error}"));
    let (shop, rows) = (fixture("shop.df"), fixture("shop.rows"));
    let mut args = vec!["--df", &shop, "--rows", &rows];
    args.extend(extra);
    args.extend(["-p", "{program}"]);
    vec![
        exe.display().to_string(),
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{}", args.join(SEPARATOR)),
    ]
}

fn save(client: &Client, name: &str, command: Vec<String>) {
    let connection = Connection {
        name: name.into(),
        command,
        ..Connection::default()
    };
    assert_eq!(
        client.call(Command::SaveConnection { connection }),
        Ok(Reply::Done)
    );
}

fn connect_from_settings(cx: &mut TestAppContext, handle: AnyWindowHandle, row: u64) {
    act(cx, handle, |window, cx| {
        window.click(
            ElementId::NamedInteger("connection-connect".into(), row),
            cx,
        );
    });
}

fn row_detail(window: &Window, row: u64) -> String {
    window
        .try_find(ElementId::NamedInteger("connection-detail".into(), row))
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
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
    open_with(cx, test, file, |_| {})
}

/// Opens a window; `before` gets the settings file of the window before it is read.
fn open_with(
    cx: &mut TestAppContext,
    test: &str,
    file: bool,
    before: impl FnOnce(&std::path::Path),
) -> (AnyWindowHandle, Entity<Shell>) {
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
    let settings = folder(test).join("settings.json");
    before(&settings);
    options.settings = Some(settings);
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

/// Opens Settings with saved connections and a window that has read them.
fn settings_with(
    cx: &mut TestAppContext,
    test: &str,
    saved: &[(&str, Vec<String>)],
) -> (AnyWindowHandle, Entity<Shell>, Client) {
    let (handle, shell) = open(cx, test, true);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    let client = cx.update(|cx| session.read(cx).client().clone());
    for (name, command) in saved {
        save(&client, name, command.clone());
    }
    act(cx, handle, |window, cx| {
        click(window, "go-settings", cx);
        session.update(cx, |s, cx| s.load_connections(cx));
    });
    let rows = saved.len() as u64;
    wait_until(cx, handle, "the saved connections", move |window, _| {
        window
            .try_find(ElementId::NamedInteger("connection-row".into(), rows - 1))
            .is_some()
    });
    (handle, shell, client)
}

#[gpui_kit::test]
fn a_failed_connection_names_the_cause_and_keeps_the_one_before(cx: &mut TestAppContext) {
    let nowhere = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("nowhere/dlc");
    let runtime = nowhere.join("bin/_progres").display().to_string();
    let missing = [
        &runtime,
        "-b",
        "-db",
        "shop",
        "-H",
        "db1",
        "-S",
        "20500",
        "-p",
        "{program}",
    ];
    let saved = [
        ("shop", fake_words(&[])),
        ("other", missing.map(str::to_string).to_vec()),
    ];
    let (handle, _, client) = settings_with(cx, "keeps", &saved);
    connect_from_settings(cx, handle, 0);
    wait_until(cx, handle, "the first connection", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
    connect_from_settings(cx, handle, 1);
    let cause = format!("There is no OpenEdge folder {}", nowhere.display());
    wait_until(cx, handle, "the failure", |window, _| {
        row_detail(window, 1).contains(&cause)
    });
    act(cx, handle, |window, _| {
        assert_eq!(label(window, "status-connection"), "Connected to shop");
        assert!(row_detail(window, 0).ends_with("connected"));
    });
    assert!(matches!(
        client.call(Command::ConnectionState),
        Ok(Reply::ConnectionState(ConnectionState::Connected { name, .. })) if name == "shop"
    ));
    let rows = client.call(Command::Rows {
        query: RowQuery {
            table: "Item".into(),
            limit: 5,
            ..RowQuery::default()
        },
    });
    assert!(rows.is_ok(), "{rows:?}");
}

#[gpui_kit::test]
fn the_dialog_says_why_and_keeps_what_openedge_printed(cx: &mut TestAppContext) {
    let (handle, _) = open(cx, "why", false);
    let printed = "** There is no server active for database shop on -H db1 -S 20599. (704)";
    let command = fake_words(&["--fail-with", printed])
        .iter()
        .map(|word| format!("'{word}'"))
        .collect::<Vec<_>>()
        .join(" ");
    act(cx, handle, |window, cx| {
        click(window, "status-connection", cx)
    });
    wait_until(cx, handle, "the dialog", |window, _| {
        window.try_find("connect-form").is_some()
    });
    act(cx, handle, |window, cx| {
        click(window, "connect-name", cx);
        window.input("shop", cx);
        click(window, "connect-place-command", cx);
        click(window, "connect-command", cx);
        window.input(&command, cx);
        click(window, "connect-test", cx);
    });
    wait_until(cx, handle, "the test", |window, _| {
        !label(window, "connect-status").is_empty()
            && label(window, "connect-status") != "Connecting…"
    });
    act(cx, handle, |window, cx| {
        assert_eq!(
            label(window, "connect-status"),
            "No database server answers at db1 port 20599. Start the database, or check the port."
        );
        assert!(window.try_find("connect-output").is_none());
        click(window, "connect-details", cx);
    });
    act(cx, handle, |window, cx| {
        assert!(label(window, "connect-output").contains(printed));
        click(window, "connect-copy-details", cx);
    });
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert!(copied.contains(printed), "{copied}");
}

#[gpui_kit::test]
fn a_lost_connection_says_so_and_reconnects(cx: &mut TestAppContext) {
    let saved = [("shop", fake_words(&["--fault", "crash@MEASURE"]))];
    let (handle, shell, client) = settings_with(cx, "lost", &saved);
    connect_from_settings(cx, handle, 0);
    wait_until(cx, handle, "the connection", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
    assert!(client.call(Command::Measure).is_err());
    wait_until(cx, handle, "the lost connection", |window, _| {
        label(window, "status-connection") == "Lost shop"
    });
    act(cx, handle, |window, cx| {
        assert!(
            row_detail(window, 0).contains("lost"),
            "{}",
            row_detail(window, 0)
        );
        click(window, "go-health", cx);
    });
    wait_until(cx, handle, "the health page", |window, _| {
        label(window, "health-next").starts_with("Lost the connection.")
    });
    act(cx, handle, |window, cx| {
        click(window, "status-reconnect", cx)
    });
    wait_until(cx, handle, "the connection again", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    cx.update(|cx| assert!(!session.read(cx).is_lost()));
}

#[gpui_kit::test]
fn the_hit_ratio_shows_the_last_value_that_it_draws(cx: &mut TestAppContext) {
    let saved = [("shop", fake_words(&[]))];
    let (handle, _, client) = settings_with(cx, "ratio", &saved);
    connect_from_settings(cx, handle, 0);
    wait_until(cx, handle, "the connection", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
    let read = RowQuery {
        table: "Item".into(),
        limit: 5,
        ..RowQuery::default()
    };
    for reads in [true, true, false] {
        assert!(client.call(Command::Measure).is_ok());
        if reads {
            let rows = client.call(Command::Rows {
                query: read.clone(),
            });
            assert!(rows.is_ok(), "{rows:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(client.call(Command::Measure).is_ok());
    act(cx, handle, |window, cx| click(window, "go-health", cx));
    wait_until(cx, handle, "the chart", |window, _| {
        label(window, "health-Hit ratio").starts_with("Buffer hit ratio, %: 93.3.")
    });
}

#[gpui_kit::test]
fn the_status_bar_stops_working_when_the_work_ends(cx: &mut TestAppContext) {
    let saved = [("shop", fake_words(&["--line-delay", "40"]))];
    let (handle, shell, _) = settings_with(cx, "working", &saved);
    connect_from_settings(cx, handle, 0);
    wait_until(cx, handle, "the connection", |window, _| {
        label(window, "status-connection") == "Connected to shop"
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    let query = RowQuery {
        table: "Item".into(),
        limit: 50,
        ..RowQuery::default()
    };
    act(cx, handle, |_, cx| {
        session.update(cx, |s, cx| {
            s.refresh(cx);
            s.try_send(Command::Rows { query }, cx, |_, _, _| {});
        });
    });
    wait_until(cx, handle, "the work to end", |_, cx| {
        !session.read(cx).is_busy()
    });
    cx.update(|cx| assert_eq!(session.read(cx).busy_for(), None));
    act(cx, handle, |window, _| {
        assert!(window.try_find("stop").is_none())
    });
}

#[gpui_kit::test]
fn a_changed_command_keeps_the_folders_of_the_saved_one(cx: &mut TestAppContext) {
    let remote = Connection {
        name: "remote".into(),
        command: ["ssh", "db1", "run", "{program}", "{program_bytes}"]
            .map(String::from)
            .to_vec(),
        runtime_directory: Some("/tmp".into()),
        ..Connection::default()
    };
    let (handle, shell, client) =
        settings_with(cx, "folders", &[("remote", remote.command.clone())]);
    assert_eq!(
        client.call(Command::SaveConnection { connection: remote }),
        Ok(Reply::Done)
    );
    let session = cx.update(|cx| shell.read(cx).session().clone());
    act(cx, handle, |_, cx| {
        session.update(cx, |s, cx| s.load_connections(cx))
    });
    wait_until(cx, handle, "the saved folder", move |_, cx| {
        session
            .read(cx)
            .connections
            .iter()
            .any(|c| c.runtime_directory.is_some())
    });
    let saved = |client: &Client| match client.call(Command::Connections) {
        Ok(Reply::Connections(list)) => list,
        other => panic!("{other:?}"),
    };
    for (edit, typed) in [
        (true, " -v"),
        (false, "ssh db2 run {program} {program_bytes}"),
    ] {
        act(cx, handle, |window, cx| {
            if edit {
                window.click(ElementId::NamedInteger("connection-edit".into(), 0), cx);
            } else {
                click(window, "connection-add", cx);
            }
        });
        wait_until(cx, handle, "the dialog", |window, _| {
            window.try_find("connect-form").is_some()
        });
        act(cx, handle, |window, cx| {
            if !edit {
                click(window, "connect-name", cx);
                window.input("typed", cx);
                click(window, "connect-place-command", cx);
            }
            click(window, "connect-command", cx);
            window.press("end", cx);
            window.input(typed, cx);
            click(window, "connect-save", cx);
        });
        wait_until(cx, handle, "the dialog to close", |window, _| {
            window.try_find("connect-form").is_none()
        });
    }
    let list = saved(&client);
    let folder = |name: &str| {
        list.iter()
            .find(|c| c.name == name)
            .and_then(|c| c.runtime_directory.clone())
    };
    assert_eq!(folder("remote").as_deref(), Some("/tmp"), "{list:?}");
    assert_eq!(folder("typed").as_deref(), Some("."), "{list:?}");
    assert!(
        list.iter()
            .any(|c| c.command.last().map(String::as_str) == Some("-v"))
    );
}

fn saved_list(client: &Client) -> Vec<Connection> {
    match client.call(Command::Connections) {
        Ok(Reply::Connections(list)) => list,
        other => panic!("{other:?}"),
    }
}

fn open_form(cx: &mut TestAppContext, handle: AnyWindowHandle, edit: Option<u64>) {
    act(cx, handle, |window, cx| match edit {
        Some(row) => window.click(ElementId::NamedInteger("connection-edit".into(), row), cx),
        None => click(window, "connection-add", cx),
    });
    wait_until(cx, handle, "the dialog", |window, _| {
        window.try_find("connect-form").is_some()
    });
}

fn name_and_save(cx: &mut TestAppContext, handle: AnyWindowHandle, name: &str) {
    act(cx, handle, |window, cx| {
        click(window, "connect-name", cx);
        window.press("ctrl-a", cx);
        window.input(name, cx);
        click(window, "connect-save", cx);
    });
}

#[gpui_kit::test]
fn a_name_in_use_is_refused_in_the_dialog_and_a_rename_leaves_one_connection(
    cx: &mut TestAppContext,
) {
    let (handle, _, client) = settings_with(
        cx,
        "names",
        &[
            ("remote", vec!["ssh".into(), "db1".into()]),
            ("local", vec!["ssh".into(), "db2".into()]),
        ],
    );
    open_form(cx, handle, None);
    act(cx, handle, |window, cx| {
        click(window, "connect-place-command", cx);
        click(window, "connect-command", cx);
        window.input("ssh db3", cx);
    });
    name_and_save(cx, handle, "remote");
    wait_until(cx, handle, "the refusal", |window, _| {
        label(window, "connect-status").contains("already")
    });
    let list = saved_list(&client);
    assert_eq!(list.len(), 2, "{list:?}");
    assert!(
        list.iter()
            .all(|c| c.command.last().map(String::as_str) != Some("db3"))
    );

    name_and_save(cx, handle, "fresh");
    wait_until(cx, handle, "the dialog to close", |window, _| {
        window.try_find("connect-form").is_none()
    });
    assert_eq!(saved_list(&client).len(), 3);

    open_form(cx, handle, Some(0));
    name_and_save(cx, handle, "local");
    wait_until(cx, handle, "the refusal", |window, _| {
        label(window, "connect-status").contains("already")
    });
    name_and_save(cx, handle, "renamed");
    wait_until(cx, handle, "the dialog to close", |window, _| {
        window.try_find("connect-form").is_none()
    });
    let names: Vec<_> = saved_list(&client).into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["renamed", "local", "fresh"]);
}

#[gpui_kit::test]
fn remove_asks_first_and_keeps_the_connection_when_the_person_says_no(cx: &mut TestAppContext) {
    let (handle, _, client) = settings_with(cx, "remove", &[("remote", vec!["ssh".into()])]);
    let remove = |cx: &mut TestAppContext| {
        act(cx, handle, |window, cx| {
            window.click(ElementId::NamedInteger("connection-remove".into(), 0), cx);
        });
        wait_until(cx, handle, "the question", |window, _| {
            window.try_find("connection-remove-text").is_some()
        });
    };
    remove(cx);
    act(cx, handle, |window, cx| {
        assert!(label(window, "connection-remove-text").contains("remote"));
        window.press("escape", cx);
    });
    wait_until(cx, handle, "the question to close", |window, _| {
        window.try_find("connection-remove-text").is_none()
    });
    assert_eq!(saved_list(&client).len(), 1);

    remove(cx);
    act(cx, handle, |window, cx| {
        click(window, "connection-remove-ok", cx)
    });
    let started = Instant::now();
    while !saved_list(&client).is_empty() {
        cx.run_until_parked();
        assert!(started.elapsed() < WAIT, "the connection is still there");
    }
}

#[gpui_kit::test]
fn a_settings_file_that_does_not_read_is_kept_and_the_person_is_told(cx: &mut TestAppContext) {
    let (handle, _) = open_with(cx, "broken-settings", false, |settings| {
        std::fs::write(settings, b"{\"scale\": 120} that was cut")
            .unwrap_or_else(|e| panic!("{e}"));
    });
    wait_until(cx, handle, "the notice", |window, _| {
        label(window, "settings-notice").contains("settings.json.bad")
    });
    let kept = folder_path("broken-settings").join("settings.json.bad");
    assert_eq!(
        std::fs::read(&kept).unwrap_or_default(),
        b"{\"scale\": 120} that was cut"
    );
}

#[gpui_kit::test]
fn a_container_connection_saved_as_develop_keeps_its_commands_byte_for_byte(
    cx: &mut TestAppContext,
) {
    let container = oxabl_schema_link::suggest(&oxabl_schema_link::Suggestion {
        name: "box".into(),
        dlc: "/usr/dlc".into(),
        database: "/data/sports".into(),
        host: None,
        port: None,
        user: Some("it's".into()),
        password_variable: None,
        container: Some("oe".into()),
        windows: false,
    });
    assert!(container.command.iter().any(|word| word.contains('"')));
    let (handle, shell, client) =
        settings_with(cx, "container", &[("box", container.command.clone())]);
    assert_eq!(
        client.call(Command::SaveConnection {
            connection: container.clone()
        }),
        Ok(Reply::Done)
    );
    let session = cx.update(|cx| shell.read(cx).session().clone());
    act(cx, handle, |_, cx| {
        session.update(cx, |s, cx| s.load_connections(cx))
    });
    let wanted = container.scratch_command.clone();
    wait_until(cx, handle, "the connection as it is saved", move |_, cx| {
        let connections = &session.read(cx).connections;
        connections.iter().any(|c| c.scratch_command == wanted)
    });
    open_form(cx, handle, Some(0));
    act(cx, handle, |window, cx| {
        click(window, "connect-develop", cx);
        click(window, "connect-save", cx);
    });
    wait_until(cx, handle, "the dialog to close", |window, _| {
        window.try_find("connect-form").is_none()
    });
    let list = saved_list(&client);
    let kept = list
        .iter()
        .find(|c| c.name == "box")
        .unwrap_or_else(|| panic!("{list:?}"));
    assert_eq!(kept.command, container.command);
    assert_eq!(kept.scratch_command, container.scratch_command);
    assert_eq!(kept.access, Access::Develop);
}

#[gpui_kit::test]
fn a_connection_that_ends_late_does_not_close_the_dialog_of_another_task(cx: &mut TestAppContext) {
    let saved = [("shop", fake_words(&["--line-delay", "150"]))];
    let (handle, shell, client) = settings_with(cx, "late", &saved);
    open_form(cx, handle, Some(0));
    act(cx, handle, |window, cx| click(window, "connect-ok", cx));
    act(cx, handle, |window, cx| click(window, "connect-cancel", cx));
    let label_edit = Command::Edit {
        edits: vec![oxabl_schema_api::Edit::Set {
            object: oxabl_schema_api::ObjectName {
                kind: oxabl_schema_api::ObjectKind::Field,
                table: Some("Customer".into()),
                name: "Country".into(),
            },
            attribute: oxabl_schema_api::AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Land".into()),
            },
        }],
    };
    assert!(client.call(label_edit).is_ok());
    let session = cx.update(|cx| shell.read(cx).session().clone());
    act(cx, handle, |_, cx| {
        session.update(cx, |s, cx| s.refresh(cx))
    });
    wait_until(cx, handle, "the change", |_, cx| {
        let project = session.read(cx).project.clone();
        project.is_some_and(|p| p.changed_objects > 0)
    });
    act(cx, handle, |window, cx| {
        window.dispatch_action(Box::new(oxabl_schema_app::actions::Commit), cx);
    });
    wait_until(cx, handle, "the commit dialog", |window, _| {
        window.try_find("commit-message").is_some()
    });
    act(cx, handle, |window, cx| {
        click(window, "commit-message", cx);
        window.input("kept", cx);
    });
    wait_until(cx, handle, "the connection to end", |_, cx| {
        !session.read(cx).is_busy()
    });
    act(cx, handle, |window, _| {
        assert!(window.try_find("commit-message").is_some());
    });
}
