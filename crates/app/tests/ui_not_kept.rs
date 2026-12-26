//! A file that holds what the app does not keep says so in the window, where it can be hidden and
//! found again.

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, Window, base::Root, px, size,
};
use oxabl_schema_api::VersionRef;
use oxabl_schema_app::session::Show;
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
    mut ready: impl FnMut(&Window) -> bool,
) {
    let started = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window)
            })
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
        if done {
            return;
        }
        assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, window, cx| {
        window.click(id, cx);
    })
    .unwrap_or_else(|error| panic!("the window is open: {error}"));
}

fn present(window: &Window, id: &'static str) -> bool {
    window.try_find(id).is_some()
}

#[gpui_kit::test]
fn a_file_with_what_the_app_does_not_keep_says_so_until_it_is_hidden_and_finds_it_again(
    cx: &mut TestAppContext,
) {
    let (handle, _) = open(cx);
    wait_until(cx, handle, "the banner", |window| {
        window
            .try_find("not-kept")
            .and_then(|banner| banner.label().map(str::to_string))
            .is_some_and(|text| {
                text == "Not kept: BUFFER-POOL on 1 index (Warehouse.warehousenum), 1 constraint (xxx). \
                         An export leaves them out."
            })
    });
    wait_until(cx, handle, "no status item", |window| {
        !present(window, "status-not-kept")
    });
    click(cx, handle, "not-kept-hide");
    wait_until(cx, handle, "the banner hidden", |window| {
        !present(window, "not-kept") && present(window, "status-not-kept")
    });
    click(cx, handle, "status-not-kept");
    wait_until(cx, handle, "the banner again", |window| {
        present(window, "not-kept") && !present(window, "status-not-kept")
    });
}

#[gpui_kit::test]
fn a_comparison_with_a_file_says_what_the_file_did_not_keep(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_until(cx, handle, "the project", |window| {
        present(window, "not-kept")
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    cx.update(|cx| {
        session.update(cx, |session, cx| {
            session.show(
                Show::Compare {
                    from: VersionRef::Draft,
                    to: VersionRef::File("/work/sp2k.df".into()),
                },
                cx,
            )
        })
    });
    wait_until(cx, handle, "the note of the file", |window| {
        window
            .try_find("changes-not-kept")
            .and_then(|note| note.label().map(str::to_string))
            .is_some_and(|text| text.starts_with("Not kept: BUFFER-POOL on 1 index"))
    });
}
