//! The folders that the person allows for an assistant in Settings, driven through real input
//! events, with an assistant that calls the server of the window over HTTP.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, SharedString, TestAppContext, Window,
    base::Root, px, size,
};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};
use serde_json::{Value, json};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

fn folder(test: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("folders")
        .join(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).unwrap_or_else(|error| panic!("an old folder: {error}"));
    }
    std::fs::create_dir_all(&path).unwrap_or_else(|error| panic!("a test folder: {error}"));
    path
}

fn open(cx: &mut TestAppContext, settings: &Path) -> (AnyWindowHandle, Entity<Shell>, MemoryWorld) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
    options.settings = Some(settings.to_path_buf());
    options.file = Some("/work/sp2k.df".into());
    let mut shell = None;
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    (handle.into(), shell, world)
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
        assert!(
            started.elapsed() < WAIT,
            "timed out waiting for {what}: {}",
            cx.update_window(handle, |_, window, _| format!(
                "{} {} {} {}",
                label(window, "mcp-error"),
                window.try_find("settings").is_some(),
                window.try_find("mcp-on").is_some(),
                label(window, "mcp-url") + &label(window, "status-mcp")
            ))
            .unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn act(cx: &mut TestAppContext, handle: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
    cx.run_until_parked();
}

fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window
        .try_find(id)
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

fn row(what: &str, at: u64) -> ElementId {
    ElementId::NamedInteger(format!("mcp-folder-{what}").into(), at)
}

/// Scrolls Settings until the element shows, as a person would, and clicks it.
fn click(window: &mut Window, id: impl Into<ElementId> + Clone, cx: &mut App) {
    for _ in 0..40 {
        window.render_frame(cx);
        let element = window.find(id.clone());
        let bottom = element.bounds().origin.y + element.bounds().size.height;
        if element.visible() && bottom < px(700.) {
            break;
        }
        window.scroll(
            "settings",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100.))),
            cx,
        );
    }
    window.click(id, cx);
}

fn add_typed(cx: &mut TestAppContext, handle: AnyWindowHandle, path: &Path) {
    act(cx, handle, |window, cx| {
        click(window, "mcp-folder-input", cx);
        window.press("ctrl-a", cx);
        window.input(&path.display().to_string(), cx);
        window.press("enter", cx);
    });
}

/// What an assistant gets from the export of the working copy to `path`: whether it worked,
/// and the text of the answer.
fn export(address: &str, token: &str, path: &Path) -> (bool, String) {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "export_df", "arguments": { "path": path.display().to_string() } },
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
    let mut stream = TcpStream::connect(&host)
        .unwrap_or_else(|error| panic!("the server of the window: {error}"));
    stream
        .set_read_timeout(Some(WAIT))
        .unwrap_or_else(|error| panic!("a timeout: {error}"));
    stream
        .write_all(request.as_bytes())
        .unwrap_or_else(|error| panic!("the request: {error}"));
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .unwrap_or_else(|error| panic!("the answer: {error}"));
    let (_, text) = answer.split_once("\r\n\r\n").unwrap_or_default();
    let message: Value =
        serde_json::from_str(text).unwrap_or_else(|error| panic!("JSON in {answer}: {error}"));
    let result = &message["result"];
    let said = result["content"][0]["text"].as_str().unwrap_or_default();
    (result["isError"] == false, said.to_string())
}

#[gpui_kit::test]
fn an_allowed_folder_works_at_once_and_a_removed_one_is_refused(cx: &mut TestAppContext) {
    let base = folder("allow");
    let settings = base.join("settings.json");
    std::fs::write(&settings, r#"{"mcp_allow": "edit"}"#)
        .unwrap_or_else(|error| panic!("the settings: {error}"));
    let allowed = base.join("allowed");
    let missing = base.join("missing");
    std::fs::create_dir_all(&allowed).unwrap_or_else(|error| panic!("a folder: {error}"));
    let target = oxabl_schema_mcp::real_path(&allowed)
        .unwrap_or_else(|error| panic!("a real folder: {error}"))
        .join("out.df");

    let (handle, shell, world) = open(cx, &settings);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    wait_until(cx, handle, "the server", |window, _| {
        label(window, "mcp-url").starts_with("http://127.0.0.1:")
    });
    let (address, token) = cx.update(|cx| {
        let mcp = mcp.read(cx);
        (
            mcp.url.clone().unwrap_or_default(),
            mcp.token.clone().unwrap_or_default(),
        )
    });
    let (worked, said) = export(&address, &token, &target);
    assert!(!worked && said.contains("Settings"), "{said}");

    add_typed(cx, handle, &missing);
    add_typed(cx, handle, &allowed);
    wait_until(cx, handle, "the folders", |window, _| {
        label(window, row("row", 0)) == format!("{}, not found", missing.display())
            && label(window, row("row", 1)) == allowed.display().to_string()
    });
    let (worked, said) = export(&address, &token, &target);
    assert!(worked, "{said}");
    assert!(world.get(&target.display().to_string()).is_some());
    let kept = std::fs::read_to_string(&settings).unwrap_or_default();
    assert!(
        kept.contains("allowed") && kept.contains("missing"),
        "{kept}"
    );

    act(cx, handle, |window, cx| {
        click(window, row("remove", 1), cx);
    });
    let (worked, said) = export(&address, &token, &target);
    assert!(!worked && said.contains("Settings"), "{said}");
    wait_until(cx, handle, "the file", |_, _| {
        !std::fs::read_to_string(&settings)
            .unwrap_or_default()
            .contains("allowed")
    });
}

#[gpui_kit::test]
fn a_folder_that_is_not_whole_or_is_allowed_twice_is_refused_with_a_reason(
    cx: &mut TestAppContext,
) {
    let base = folder("refuse");
    let settings = base.join("settings.json");
    let (handle, _, _) = open(cx, &settings);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    wait_until(cx, handle, "the server", |window, _| {
        window.try_find("mcp-folder-input").is_some()
    });
    act(cx, handle, |window, cx| {
        click(window, "mcp-folder-input", cx);
        window.input("shop/data", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the reason", |window, _| {
        label(window, "mcp-folder-notice") == "Give the whole path of the folder."
    });
    act(cx, handle, |window, _| {
        assert!(window.try_find(row("row", 0)).is_none());
    });
    add_typed(cx, handle, &base);
    wait_until(cx, handle, "the folder", |window, _| {
        label(window, row("row", 0)) == base.display().to_string()
    });
    act(cx, handle, |window, cx| {
        click(window, "mcp-folder-input", cx);
        window.press("ctrl-a", cx);
        window.input(&base.display().to_string(), cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the reason", |window, _| {
        label(window, "mcp-folder-notice") == "That folder is allowed already."
    });
    act(cx, handle, |window, _| {
        assert!(window.try_find(row("row", 1)).is_none());
    });
}

#[gpui_kit::test]
fn the_folders_in_the_settings_are_allowed_when_the_server_starts(cx: &mut TestAppContext) {
    let base = folder("start");
    let settings = base.join("settings.json");
    let allowed = base
        .canonicalize()
        .unwrap_or_else(|error| panic!("a real folder: {error}"))
        .join("allowed");
    std::fs::create_dir_all(&allowed).unwrap_or_else(|error| panic!("a folder: {error}"));
    let text = json!({ "mcp_allow": "edit", "mcp_folders": [allowed.display().to_string()] });
    std::fs::write(&settings, text.to_string())
        .unwrap_or_else(|error| panic!("the settings: {error}"));

    let (handle, shell, world) = open(cx, &settings);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    wait_until(cx, handle, "the folder", |window, _| {
        label(window, row("row", 0)) == allowed.display().to_string()
    });
    let (address, token) = cx.update(|cx| {
        let mcp = mcp.read(cx);
        (
            mcp.url.clone().unwrap_or_default(),
            mcp.token.clone().unwrap_or_default(),
        )
    });
    let target = oxabl_schema_mcp::real_path(&allowed)
        .unwrap_or_else(|error| panic!("a real folder: {error}"))
        .join("out.df");
    let (worked, said) = export(&address, &token, &target);
    assert!(worked, "{said}");
    assert!(world.get(&target.display().to_string()).is_some());
}

#[gpui_kit::test]
fn a_folder_removed_while_the_server_starts_is_not_allowed(cx: &mut TestAppContext) {
    let base = folder("starting");
    let settings = base.join("settings.json");
    let allowed = oxabl_schema_mcp::real_path(&base)
        .unwrap_or_else(|error| panic!("a real folder: {error}"))
        .join("allowed");
    std::fs::create_dir_all(&allowed).unwrap_or_else(|error| panic!("a folder: {error}"));
    let text = json!({ "mcp_allow": "edit", "mcp_folders": [allowed.display().to_string()] });
    std::fs::write(&settings, text.to_string())
        .unwrap_or_else(|error| panic!("the settings: {error}"));

    let (handle, shell, _world) = open(cx, &settings);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(SharedString::from("go-settings"), cx);
    });
    let mcp = cx.update(|cx| shell.read(cx).session().read(cx).mcp.clone());
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from("mcp-on"), cx);
        mcp.update(cx, |mcp, cx| mcp.set_folders(Vec::new(), cx));
    })
    .unwrap_or_else(|error| panic!("the window is open: {error}"));
    wait_until(cx, handle, "the server", |window, _| {
        label(window, "mcp-url").starts_with("http://127.0.0.1:")
    });
    let (address, token) = cx.update(|cx| {
        let mcp = mcp.read(cx);
        (
            mcp.url.clone().unwrap_or_default(),
            mcp.token.clone().unwrap_or_default(),
        )
    });
    let (worked, said) = export(&address, &token, &allowed.join("out.df"));
    assert!(!worked && said.contains("Settings"), "{said}");
}
