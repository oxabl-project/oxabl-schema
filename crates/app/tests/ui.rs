//! The window, driven through real input events in headless windows.

use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Role, TestAppContext, Window, base::Root,
    px, size,
};
use oxabl_schema_app::screens::Screen;
use oxabl_schema_app::{Options, Shell, theme};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(5);

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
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

fn has_label(window: &Window, label: &str) -> bool {
    window.try_find_by_label(label).is_some()
}

/// Waits for the engine, which runs on threads of its own in real time.
fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut gpui_kit::App) -> bool,
) {
    let started = std::time::Instant::now();
    loop {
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

fn wait_label(cx: &mut TestAppContext, handle: AnyWindowHandle, label: &str) {
    wait_until(cx, handle, label, |window, _| has_label(window, label));
}

fn cell(column: usize, row: u64) -> ElementId {
    ElementId::NamedInteger(format!("hit-{column}").into(), row)
}

fn cell_label(window: &Window, column: usize, row: u64) -> String {
    let id = ElementId::NamedInteger(format!("cell-{column}").into(), row);
    window
        .try_find(id)
        .and_then(|c| c.label().map(str::to_string))
        .unwrap_or_default()
}

fn click_label(window: &mut Window, label: &str, cx: &mut gpui_kit::App) {
    let path = window.find_by_label(label).path().to_vec();
    let id = path
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("an element has an id"));
    window.click(id, cx);
}

#[gpui_kit::test]
fn edits_a_field_then_undoes_redoes_and_commits(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_label(cx, handle, "Customer");
    cx.update_window(handle, |_, window, cx| click_label(window, "Customer", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        window.try_find("table-name").is_some() && !cell_label(window, 3, 1).is_empty()
    });

    let before = cx
        .update_window(handle, |_, window, _| cell_label(window, 3, 1))
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click(cell(3, 1), cx);
        window.click(cell(3, 1), cx);
        assert_eq!(window.find("cell-editor").focused(), Some(true));
        window.press("ctrl-a", cx);
        window.input("Client name", cx);
        window.press("enter", cx);
    })
    .ok();
    wait_until(cx, handle, "a step", |window, _| {
        cell_label(window, 3, 1) == "Label Client name"
    });

    cx.update_window(handle, |_, window, cx| window.press("ctrl-z", cx))
        .ok();
    let undone = before.clone();
    wait_until(cx, handle, "a step", move |window, _| {
        cell_label(window, 3, 1) == undone
    });

    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-z", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        cell_label(window, 3, 1) == "Label Client name"
    });

    cx.update_window(handle, |_, window, cx| window.press("ctrl-s", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        window.try_find("commit-message").is_some()
    });
    cx.update_window(handle, |_, window, cx| {
        window.click("commit-message", cx);
        window.input("Rename a label", cx);
        window.click("commit-ok", cx);
    })
    .ok();
    let session = cx.update(|cx| shell.read(cx).session().clone());
    wait_until(cx, handle, "a step", move |_, cx| {
        session
            .read(cx)
            .project
            .as_ref()
            .is_some_and(|p| p.head.is_some() && p.changed_objects == 0)
    });
}

#[gpui_kit::test]
fn every_focusable_control_has_a_name(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    wait_label(cx, handle, "Customer");
    for screen in Screen::ALL {
        let id = format!("go-{}", screen.name().to_lowercase());
        cx.update_window(handle, |_, window, cx| {
            window.click(gpui_kit::SharedString::from(id), cx)
        })
        .ok();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert_named(window, screen.name());
        })
        .ok();
    }
}

fn assert_named(window: &Window, place: &str) {
    const NAMED: &[Role] = &[
        Role::Button,
        Role::CheckBox,
        Role::TextInput,
        Role::ListItem,
        Role::Tab,
        Role::Cell,
        Role::Row,
        Role::ListBoxOption,
        Role::Switch,
    ];
    for element in window.elements() {
        let focusable = !matches!(element.try_focused(), Ok(None));
        let needs = focusable || element.role().is_some_and(|r| NAMED.contains(&r));
        if !needs || !element.visible() {
            continue;
        }
        let own = element.label().is_some_and(|l| !l.trim().is_empty());
        let id = element
            .path()
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("an element has an id"));
        let projected = window.find_all(id).iter().any(|other| {
            other.path() == element.path() && other.label().is_some_and(|l| !l.trim().is_empty())
        });
        assert!(
            own || projected,
            "{place}: {:?} has no name",
            element.path()
        );
    }
}

#[test]
fn every_text_color_meets_aa_contrast() {
    for palette in [theme::Palette::light(), theme::Palette::dark()] {
        for (name, text, back) in palette.text_pairs() {
            let ratio = theme::contrast(text, back);
            assert!(
                ratio >= 4.5,
                "{name} #{text:06x} on #{back:06x} is {ratio:.2}:1 (dark: {})",
                palette.dark
            );
        }
    }
}
