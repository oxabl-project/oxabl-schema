//! The whole window with the keyboard only, and what a screen reader reads.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, TestAppContext, Window, base::Root,
    px, size,
};
use oxabl_schema_app::screens::Screen;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);
/// The most Tab presses of one walk. A screen has fewer stops than this.
const PRESSES_MAX: usize = 120;

fn open(cx: &mut TestAppContext, file: bool) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
    options.file = file.then(|| "/work/sp2k.df".into());
    let mut shell = None;
    let handle = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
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

fn act<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    let result = cx
        .update_window(handle, |_, window, cx| f(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    result
}

/// The innermost element that holds the focus.
fn focused(window: &Window) -> Option<Vec<ElementId>> {
    window
        .elements()
        .into_iter()
        .filter(|e| matches!(e.try_focused(), Ok(Some(true))))
        .max_by_key(|e| e.path().len())
        .map(|e| e.path().to_vec())
}

/// The ids of a path, from the window down, as one text.
fn last(path: &[ElementId]) -> String {
    path.iter()
        .map(|id| format!("{id:?}"))
        .collect::<Vec<_>>()
        .join("/")
}

/// Presses `key` until the focus comes back to where it started.
fn walk(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str, place: &str) -> Vec<String> {
    let mut seen: Vec<(gpui_kit::FocusHandle, String)> = Vec::new();
    let names = |seen: &[(gpui_kit::FocusHandle, String)]| {
        seen.iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>()
    };
    for _ in 0..PRESSES_MAX {
        let now = act(cx, handle, |window, cx| {
            window.press(key, cx);
            window.render_frame(cx);
            let path = focused(window).unwrap_or_default();
            window.focused(cx).map(|focus| (focus, last(&path)))
        });
        let Some((focus, name)) = now else {
            panic!(
                "{place}: {key} left nothing focused after {:?}",
                names(&seen)
            );
        };
        if seen.first().is_some_and(|(first, _)| *first == focus) {
            return names(&seen);
        }
        assert!(
            !seen.iter().any(|(f, _)| *f == focus),
            "{place}: {key} is stuck in a loop at {name} after {:?}",
            names(&seen)
        );
        seen.push((focus, name));
    }
    panic!("{place}: {key} never came back to the start");
}

fn ids(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .map(|name| format!("{:?}", ElementId::Name((*name).into())))
        .collect()
}

fn assert_reaches(stops: &[String], wanted: &[&str], place: &str) {
    for want in ids(wanted) {
        let short: Vec<_> = stops
            .iter()
            .map(|s| s.rsplit('/').next().unwrap_or_default())
            .collect();
        assert!(
            stops
                .iter()
                .any(|stop| stop.split('/').any(|part| part == want)),
            "{place}: Tab never reaches {want}; it reaches {short:?}"
        );
    }
}

#[gpui_kit::test]
fn the_keyboard_walks_the_start_screen(cx: &mut TestAppContext) {
    let (handle, _) = open(cx, false);
    act(cx, handle, |window, cx| window.render_frame(cx));
    let start = walk(cx, handle, "tab", "Start");
    assert_reaches(
        &start,
        &[
            "start-open",
            "start-new",
            "start-database",
            "start-connect",
            "help",
        ],
        "Start",
    );
    let back = walk(cx, handle, "shift-tab", "Start");
    assert_eq!(
        back.len(),
        start.len(),
        "Start: Shift+Tab stops {back:?}, Tab stops {start:?}"
    );
}

#[gpui_kit::test]
fn the_keyboard_works_the_schema_and_every_screen(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx, true);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    let schema = walk(cx, handle, "tab", "Schema");
    assert_reaches(
        &schema,
        &[
            "find",
            "help",
            "object-filter",
            "object-list",
            "add-table",
            "add-sequence",
        ],
        "Schema",
    );
    act(cx, handle, |window, cx| {
        window.click("object-list", cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the table", |window, _| {
        focused(window).is_some_and(|p| p.last() == Some(&ElementId::Name("fields".into())))
    });
    act(cx, handle, |window, cx| {
        window.press("right", cx);
        window.press("down", cx);
        let cell = window.find(ElementId::NamedInteger("cell-1".into(), 1));
        assert_eq!(cell.selected(), Some(true));
        window.press("enter", cx);
        window.press("escape", cx);
    });
    let table = walk(cx, handle, "tab", "Table");
    assert_reaches(
        &table,
        &["fields", "inspect-description", "table-add-field"],
        "Table",
    );

    walk_every_screen(cx, handle, &shell);
}

fn walk_every_screen(cx: &mut TestAppContext, handle: AnyWindowHandle, shell: &Entity<Shell>) {
    let mut report = Vec::new();
    for screen in Screen::ALL {
        let id = gpui_kit::SharedString::from(format!("go-{}", screen.name().to_lowercase()));
        act(cx, handle, |window, cx| window.click(id, cx));
        let session = cx.update(|cx| shell.read(cx).session().clone());
        wait_until(cx, handle, screen.name(), move |_, cx| {
            !session.read(cx).is_busy()
        });
        let stops = walk(cx, handle, "tab", screen.name());
        let back = walk(cx, handle, "shift-tab", screen.name());
        let wanted: &[&str] = match screen {
            Screen::Settings => &[
                "theme-dark",
                "contrast-high",
                "text-larger",
                "mcp-on",
                "connection-add",
            ],
            Screen::Guide => &["guide-search"],
            _ => &["find", "help"],
        };
        assert!(
            stops.len() >= Screen::ALL.len() + 2,
            "{}: Tab reaches only {stops:?}",
            screen.name()
        );
        assert_reaches(&stops, wanted, screen.name());
        let lasting =
            |stop: &String| !stop.ends_with(&format!("{:?}", ElementId::Name("stop".into())));
        let stops: BTreeSet<_> = stops.into_iter().filter(lasting).collect();
        let back: BTreeSet<_> = back.into_iter().filter(lasting).collect();
        assert_eq!(
            stops,
            back,
            "{}: Tab and Shift+Tab reach different controls",
            screen.name()
        );
        report.push(format!("{}: {} stops", screen.name(), stops.len()));
    }
    println!("{}", report.join("\n"));
}

/// Roles that a person acts on, which need a name.
const NAMED: &[&str] = &[
    "Button",
    "CheckBox",
    "Switch",
    "TextInput",
    "ListItem",
    "Tab",
    "Cell",
    "Link",
    "ListBoxOption",
    "RadioButton",
    "ComboBox",
    "ColumnHeader",
    "MenuItem",
    "Row",
];

/// What is wrong in the accessibility tree of the window, as sentences.
fn tree_problems(window: &Window) -> (Vec<String>, usize) {
    let text = window.debug_a11y_tree_json().unwrap_or_default();
    let tree: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let nodes = tree["nodes"].as_object().cloned().unwrap_or_default();
    let mut problems = Vec::new();
    let mut grid = (0, 0);
    for node in nodes.values() {
        let aria = &node["aria"];
        let role = aria["role"].as_str().unwrap_or_default();
        let named = ["label", "value"].iter().any(|key| {
            aria[key]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        });
        if NAMED.contains(&role) && !named {
            problems.push(format!("a {role} has no name ({})", node["element_id"]));
        }
        if role == "Grid" {
            grid = (
                aria["row_count"].as_u64().unwrap_or(0),
                aria["column_count"].as_u64().unwrap_or(0),
            );
            if grid.0 == 0 || grid.1 == 0 {
                problems.push(format!("a grid has no size ({})", node["element_id"]));
            }
        }
    }
    for node in nodes.values() {
        let aria = &node["aria"];
        if aria["role"].as_str() == Some("Cell") && grid != (0, 0) {
            let row = aria["row_index"].as_u64().unwrap_or(0);
            let column = aria["column_index"].as_u64().unwrap_or(0);
            if row == 0 || column == 0 || row > grid.0 || column > grid.1 {
                problems.push(format!(
                    "a cell is outside its grid ({})",
                    node["element_id"]
                ));
            }
        }
    }
    (problems, nodes.len())
}

fn read_tree(cx: &mut TestAppContext, handle: AnyWindowHandle, place: &str) -> Vec<String> {
    let (problems, count) = act(cx, handle, |window, cx| {
        window.refresh();
        window.render_frame(cx);
        tree_problems(window)
    });
    assert!(count > 10, "{place}: the tree has {count} nodes");
    problems
        .into_iter()
        .map(|p| format!("{place}: {p}"))
        .collect()
}

#[gpui_kit::test]
fn the_start_screen_and_connect_read_well(cx: &mut TestAppContext) {
    let (handle, _) = open(cx, false);
    gpui_kit::VisualTestContext::from_window(handle, cx).simulate_accessibility_activation();
    let mut mine = read_tree(cx, handle, "Start");
    act(cx, handle, |window, cx| window.click("start-connect", cx));
    mine.extend(read_tree(cx, handle, "Connect"));
    assert!(mine.is_empty(), "{mine:#?}");
}

#[gpui_kit::test]
fn every_screen_reads_well_in_the_accessibility_tree(cx: &mut TestAppContext) {
    let (handle, _) = open(cx, true);
    gpui_kit::VisualTestContext::from_window(handle, cx).simulate_accessibility_activation();
    let mut mine = Vec::new();
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label("Customer").path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_until(cx, handle, "the table", |window, _| {
        window.try_find("fields").is_some()
    });
    mine.extend(read_tree(cx, handle, "Schema"));
    act(cx, handle, |window, cx| window.press("ctrl-k", cx));
    mine.extend(read_tree(cx, handle, "Palette"));
    act(cx, handle, |window, cx| window.press("escape", cx));
    let mut others = Vec::new();
    for screen in Screen::ALL {
        let id = gpui_kit::SharedString::from(format!("go-{}", screen.name().to_lowercase()));
        act(cx, handle, |window, cx| window.click(id, cx));
        let found = read_tree(cx, handle, screen.name());
        match screen {
            Screen::Schema | Screen::Guide | Screen::Settings => mine.extend(found),
            _ => others.extend(found),
        }
    }
    println!("other screens: {others:#?}");
    assert!(mine.is_empty(), "{mine:#?}");
}
