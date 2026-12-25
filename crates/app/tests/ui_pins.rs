//! Pinned tables: pinned from the More menu and from the keyboard, listed
//! first, and kept for the project in the settings of the person.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext, Window, base::Root, px,
    size,
};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

fn open(cx: &mut TestAppContext, settings: &Path) -> (AnyWindowHandle, Entity<Shell>) {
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

fn label_of(window: &Window, id: impl Into<ElementId>) -> String {
    window
        .try_find(id)
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

fn table_name(window: &Window) -> String {
    label_of(window, "table-name")
}

fn wait_table(cx: &mut TestAppContext, handle: AnyWindowHandle, name: &str) {
    wait_until(cx, handle, name, |window, _| table_name(window) == name);
}

fn settings_file(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap_or_else(|error| panic!("a clean folder: {error}"));
    }
    folder.join("settings.json")
}

/// The labels of the first rows of the list of tables.
fn first_rows(window: &Window, count: u64) -> Vec<String> {
    (0..count)
        .map(|at| label_of(window, ElementId::NamedInteger("object".into(), at)))
        .collect()
}

fn pick(cx: &mut TestAppContext, handle: AnyWindowHandle, table: &str) {
    wait_until(cx, handle, table, |window, _| {
        window.try_find_by_label(table).is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label(table).path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_table(cx, handle, table);
}

#[gpui_kit::test]
fn pinned_tables_come_first_and_stay_pinned_for_the_project(cx: &mut TestAppContext) {
    let settings = settings_file("pins");
    let (handle, _) = open(cx, &settings);
    pick(cx, handle, "Order");
    act(cx, handle, |window, cx| {
        window.click("table-more", cx);
    });
    wait_until(cx, handle, "the menu", |window, _| {
        window.try_find_by_label("Pin table").is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label("Pin table").path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_until(cx, handle, "Order first", |window, _| {
        first_rows(window, 2) == ["Order, pinned", "Benefits"]
    });
    pick(cx, handle, "Customer");
    act(cx, handle, |window, cx| window.press("ctrl-shift-p", cx));
    wait_until(cx, handle, "two pinned", |window, _| {
        first_rows(window, 3) == ["Customer, pinned", "Order, pinned", "Benefits"]
    });
    act(cx, handle, |window, cx| window.press("ctrl-shift-p", cx));
    wait_until(cx, handle, "Customer unpinned", |window, _| {
        first_rows(window, 2) == ["Order, pinned", "Benefits"]
    });
    cx.run_until_parked();
    let kept = std::fs::read_to_string(&settings).unwrap_or_default();
    assert!(kept.contains("\"Order\""), "{kept}");
    assert!(!kept.contains("Customer"), "{kept}");
    assert!(
        !kept.contains("Pin"),
        "pins are not in a project file: {kept}"
    );

    let (again, _) = open(cx, &settings);
    wait_until(cx, again, "the pins again", |window, _| {
        first_rows(window, 2) == ["Order, pinned", "Benefits"]
    });
}

#[gpui_kit::test]
fn a_pin_keeps_what_another_run_wrote_to_the_file_meanwhile(cx: &mut TestAppContext) {
    let settings = settings_file("pins-other-run");
    let (handle, _) = open(cx, &settings);
    pick(cx, handle, "Order");
    act(cx, handle, |window, cx| window.press("ctrl-shift-p", cx));
    wait_until(cx, handle, "Order pinned", |window, _| {
        first_rows(window, 2) == ["Order, pinned", "Benefits"]
    });
    cx.run_until_parked();

    let mut other = oxabl_schema_app::settings::Settings::load(Some(&settings));
    other.project_mut("/work/other.oxs").toggle_pin("Visit");
    other.save(Some(&settings));

    pick(cx, handle, "Customer");
    act(cx, handle, |window, cx| window.press("ctrl-shift-p", cx));
    wait_until(cx, handle, "two pinned", |window, _| {
        first_rows(window, 3) == ["Customer, pinned", "Order, pinned", "Benefits"]
    });
    let started = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        let kept = std::fs::read_to_string(&settings).unwrap_or_default();
        if kept.contains("Customer") {
            assert!(
                kept.contains("Visit"),
                "the other run's pin is kept: {kept}"
            );
            assert!(kept.contains("Order"), "{kept}");
            break;
        }
        assert!(started.elapsed() < WAIT, "the pin was never written");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn the_sixty_fifth_pin_says_how_many_a_project_can_have(cx: &mut TestAppContext) {
    let settings = settings_file("pins-full");
    let mut full = oxabl_schema_app::settings::Settings::load(Some(&settings));
    for at in 0..oxabl_schema_app::settings::PINS_MAX {
        full.project_mut("/work/sp2k.oxs")
            .toggle_pin(&format!("Gone{at}"));
    }
    full.save(Some(&settings));
    let (handle, shell) = open(cx, &settings);
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let heard = std::rc::Rc::clone(&said);
    cx.update(|cx| {
        let session = shell.read(cx).session().clone();
        cx.subscribe(
            &session,
            move |_, event: &oxabl_schema_app::session::SessionEvent, _| {
                if let oxabl_schema_app::session::SessionEvent::Failed(failure) = event {
                    heard.borrow_mut().push(failure.message.clone());
                }
            },
        )
        .detach();
    });
    pick(cx, handle, "Order");
    act(cx, handle, |window, cx| window.press("ctrl-shift-p", cx));
    wait_until(cx, handle, "the refusal", |_, _| !said.borrow().is_empty());
    assert_eq!(*said.borrow(), ["You can pin 64 tables for a project."]);
    act(cx, handle, |window, _| {
        assert_eq!(first_rows(window, 1), ["Benefits"], "Order is not pinned");
    });
}
