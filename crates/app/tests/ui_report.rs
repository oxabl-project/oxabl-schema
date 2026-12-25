//! The report of the schema, asked for in the window from the Export menu.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, Window, base::Root, px, size,
};
use oxabl_schema_api::{Command, VersionRef};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::NoDatabase;
use oxabl_schema_engine::{Client, Parts, RealWorld};
use oxabl_schema_store::FileShelf;

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

fn open(cx: &mut TestAppContext, file: &Path) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let folder = file.parent().unwrap_or(file);
    let world = RealWorld {
        connections_file: Some(folder.join("connections.json")),
    };
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    });
    let mut options = Options::ephemeral();
    options.file = Some(file.to_path_buf());
    let mut shell = None;
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    (
        handle.into(),
        shell.unwrap_or_else(|| panic!("the window ran its builder")),
    )
}

fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut gpui_kit::App) -> bool,
) {
    let started = std::time::Instant::now();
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

fn act(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    act: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(handle, |_, window, cx| act(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
}

fn folder(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap_or_else(|error| panic!("a clean folder: {error}"));
    }
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("a folder: {error}"));
    folder
}

/// The path of the visible element with this label.
fn shown(window: &Window, label: &str) -> Option<gpui_kit::ElementId> {
    window
        .elements()
        .into_iter()
        .find(|e| e.visible() && e.label() == Some(label))
        .and_then(|e| e.path().last().cloned())
}

/// Answers the question where to save, after the actions that asked it ran.
fn answer(cx: &mut TestAppContext, handle: AnyWindowHandle, to: &Path) {
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        act(cx, handle, |window, cx| window.render_frame(cx));
    }
    let to = to.to_path_buf();
    cx.simulate_new_path_selection(move |_| Some(to));
}

/// Chooses an entry of the Export menu.
fn from_the_menu(cx: &mut TestAppContext, handle: AnyWindowHandle, entry: &str, to: &Path) {
    act(cx, handle, |window, cx| {
        window.click("object-filter", cx);
    });
    act(cx, handle, |window, cx| window.click("export", cx));
    wait_until(cx, handle, entry, |window, _| {
        shown(window, entry).is_some()
    });
    act(cx, handle, |window, cx| {
        if let Some(id) = shown(window, entry) {
            window.click(id, cx);
        }
    });
    answer(cx, handle, to);
}

/// Runs an action as the command palette does.
fn from_the_palette(cx: &mut TestAppContext, handle: AnyWindowHandle, action: &str, to: &Path) {
    act(cx, handle, |window, cx| {
        window.click("object-filter", cx);
        let entry = oxabl_schema_app::actions::PALETTE
            .iter()
            .find(|entry| entry.label == action)
            .unwrap_or_else(|| panic!("the palette has {action}"));
        window.dispatch_action((entry.action)(), cx);
    });
    answer(cx, handle, to);
}

#[gpui_kit::test]
fn the_export_menu_writes_a_report_and_never_over_a_project(cx: &mut TestAppContext) {
    let folder = folder("ui-report");
    let df = folder.join("sports.df");
    std::fs::write(&df, SP2K).unwrap_or_else(|error| panic!("the schema: {error}"));
    let (handle, shell) = open(cx, &df);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });

    let plain = folder.join("plain.html");
    from_the_menu(cx, handle, "Report of the schema…", &plain);
    wait_until(cx, handle, "the report", |_, _| plain.exists());
    let page = std::fs::read_to_string(&plain).unwrap_or_default();
    assert!(page.contains("<h2>Customer</h2>"));
    assert!(!page.contains("id=\"findings\""));

    let with = folder.join("with.html");
    from_the_palette(cx, handle, "Export a report with the findings", &with);
    wait_until(cx, handle, "the report with findings", |_, _| with.exists());
    let page = std::fs::read_to_string(&with).unwrap_or_default();
    assert!(page.contains("id=\"findings\""));

    let project = folder.join("sports.oxs");
    let before = std::fs::read(&project).unwrap_or_default();
    assert!(!before.is_empty(), "the project is a file");
    from_the_palette(cx, handle, "Export a report of the schema", &project);
    cx.run_until_parked();
    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    let refused = client.call(Command::ExportReport {
        version: VersionRef::Draft,
        path: project.to_string_lossy().into_owned(),
        findings: false,
    });
    let message = refused
        .err()
        .map(|failure| failure.message)
        .unwrap_or_default();
    assert!(message.contains("is a project file"), "{message}");
    assert_eq!(std::fs::read(&project).unwrap_or_default(), before);
}
