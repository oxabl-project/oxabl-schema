//! The overview of a schema, the walk back and forward between tables and
//! their joins, and the ABL snippets of a table, through the window.

use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext, Window, base::Root, px,
    size,
};
use oxabl_schema_app::actions::{CopyFind, CopyForEach};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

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

fn copied(cx: &mut TestAppContext) -> String {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

#[gpui_kit::test]
fn the_overview_counts_the_schema_and_opens_a_table(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    wait_until(cx, handle, "the overview", |window, _| {
        label_of(window, "overview-size").starts_with("25\u{a0}tables")
            && window
                .try_find(ElementId::NamedInteger("overview-finding".into(), 0))
                .is_some()
    });
    act(cx, handle, |window, _| {
        assert_eq!(
            label_of(window, "overview-size"),
            "25\u{a0}tables, 211\u{a0}fields, 55\u{a0}indexes, 13\u{a0}sequences"
        );
        assert!(window.try_find("table-name").is_none());
    });
    let largest = cx
        .update_window(handle, |_, window, _| {
            label_of(window, ElementId::NamedInteger("overview-table".into(), 0))
        })
        .unwrap_or_default();
    assert!(largest.ends_with("\u{a0}fields"), "{largest}");
    act(cx, handle, |window, cx| {
        window.click(ElementId::NamedInteger("overview-table".into(), 0), cx);
    });
    let name = largest.split(',').next().unwrap_or_default().to_string();
    wait_table(cx, handle, &name);
    act(cx, handle, |window, cx| window.click("go-overview", cx));
    wait_until(cx, handle, "the overview again", |window, _| {
        window.try_find("table-name").is_none() && window.try_find("overview").is_some()
    });
}

#[gpui_kit::test]
fn walks_back_and_forward_through_joined_tables(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    wait_until(cx, handle, "the list", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label("Customer").path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_table(cx, handle, "Customer");
    wait_until(cx, handle, "the joins", |window, _| {
        window.try_find_by_label("Open Order").is_some()
    });
    act(cx, handle, |window, cx| {
        let path = window.find_by_label("Open Order").path().to_vec();
        if let Some(id) = path.last().cloned() {
            window.click(id, cx);
        }
    });
    wait_table(cx, handle, "Order");
    act(cx, handle, |window, cx| window.press("alt-left", cx));
    wait_table(cx, handle, "Customer");
    act(cx, handle, |window, cx| window.press("alt-right", cx));
    wait_table(cx, handle, "Order");
    act(cx, handle, |window, cx| window.click("go-overview", cx));
    wait_until(cx, handle, "the overview", |window, _| {
        window.try_find("table-name").is_none()
    });
    act(cx, handle, |window, cx| window.click("go-back", cx));
    wait_table(cx, handle, "Order");
    act(cx, handle, |window, cx| window.press("alt-left", cx));
    wait_table(cx, handle, "Customer");
}

#[gpui_kit::test]
fn copies_a_find_and_a_for_each_of_the_table(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_until(cx, handle, "the summary", |_, cx| {
        shell.read(cx).session().read(cx).summary.is_some()
    });
    cx.update(|cx| {
        let session = shell.read(cx).session().clone();
        session.update(cx, |s, cx| {
            s.select(
                Some(oxabl_schema_app::session::Selected::Table(
                    "Customer".into(),
                )),
                cx,
            );
        });
    });
    wait_table(cx, handle, "Customer");
    wait_until(cx, handle, "the fields", |window, _| {
        window
            .try_find(ElementId::NamedInteger("cell-0".into(), 1))
            .is_some()
    });
    act(cx, handle, |window, cx| {
        window.click(ElementId::NamedInteger("cell-0".into(), 1), cx);
        window.dispatch_action(Box::new(CopyFind), cx);
    });
    assert_eq!(
        copied(cx),
        "FIND Customer NO-LOCK\n    WHERE Customer.CustNum = 0 NO-ERROR.\n\
         IF AVAILABLE Customer THEN DO:\nEND.\n"
    );
    act(cx, handle, |window, cx| {
        window.dispatch_action(Box::new(CopyForEach), cx);
    });
    assert_eq!(
        copied(cx),
        "FOR EACH Customer NO-LOCK\n    WHERE Customer.Country = \"\":\nEND.\n"
    );
}
