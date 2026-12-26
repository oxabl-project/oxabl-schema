//! How long the window takes to make a frame while a person scrolls 2,000
//! tables and types in Find, with the real text system.
//!
//! Run with `cargo test --release -p oxabl-schema --test frames`. It prints
//! the median and the 99th percentile of each part; it is not part of the
//! test suite because the numbers depend on the machine.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, Keystroke, PlatformInput,
    ScrollDelta, ScrollEvent, base::Root, point, px, size,
};
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName};
use oxabl_schema_app::session::Selected;
use oxabl_schema_app::{AppAssets, Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf};

/// The frames that each part measures.
const FRAMES: usize = 300;

struct Run {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Run {
    fn settle(&mut self, until: impl Fn(&mut Self) -> bool) {
        let started = Instant::now();
        while !until(self) && started.elapsed() < Duration::from_secs(30) {
            self.cx.advance_clock(Duration::from_millis(20));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The time of one frame after `input`, in microseconds.
    fn frame(&mut self, input: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) -> u128 {
        let started = Instant::now();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                input(window, cx);
                window.render_frame(cx);
            })
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
        started.elapsed().as_micros()
    }
}

fn press(window: &mut gpui_kit::Window, name: &str, cx: &mut gpui_kit::App) {
    let os = cx.platform_info().os;
    let key = Keystroke::parse_with_os(name, os).unwrap_or_else(|_| panic!("{name} is a key"));
    window.dispatch_keystroke(key, cx);
}

fn percentiles(name: &str, mut times: Vec<u128>) {
    times.sort_unstable();
    let at = |p: usize| times[(times.len() * p / 100).min(times.len() - 1)];
    let over = times.iter().filter(|t| **t > 16_000).count();
    println!(
        "{name}: p50 {:.1} ms, p99 {:.1} ms, max {:.1} ms, over 16 ms {over} of {}",
        at(50) as f64 / 1000.0,
        at(99) as f64 / 1000.0,
        times.last().copied().unwrap_or(0) as f64 / 1000.0,
        times.len()
    );
}

fn open() -> Run {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(AppAssets),
        || Ok(None),
    );
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/big.df", schema_df(2_000, 40, 7).as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut shell = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(client, Options::ephemeral(), window, cx));
            shell = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap_or_else(|error| panic!("the window opens: {error}"));
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    let mut run = Run {
        cx,
        handle: handle.into(),
        shell,
    };
    let started = Instant::now();
    run.cx.update(|cx| {
        let session = run.shell.read(cx).session().clone();
        session.update(cx, |s, cx| {
            s.create("/work/big.oxs".into(), Some("/work/big.df".into()), cx)
        });
    });
    run.settle(|run| {
        run.cx
            .update(|cx| run.shell.read(cx).session().read(cx).summary.is_some())
    });
    println!(
        "open 2,000 tables and 80,000 fields: {} ms",
        started.elapsed().as_millis()
    );
    run
}

fn main() {
    let mut run = open();
    run.cx.update(|cx| {
        let session = run.shell.read(cx).session().clone();
        session.update(cx, |s, cx| {
            s.select(Some(Selected::Table("tab01000".into())), cx)
        });
    });
    run.settle(|run| {
        run.cx
            .update(|cx| run.shell.read(cx).session().read(cx).table.is_some())
    });
    redraws(&mut run);
    moves(&mut run);
    typing(&mut run);
    typing_as_drawn(&mut run);
    other_screens(&mut run);
}

/// Changes, Versions, Diagram and Health with the 2,000 tables: the switch, a redraw, and a key.
fn other_screens(run: &mut Run) {
    let client = run
        .cx
        .update(|cx| run.shell.read(cx).session().read(cx).client().clone());
    for round in 0..3 {
        let edits = (0..20)
            .map(|field| Edit::Set {
                object: ObjectName {
                    kind: ObjectKind::Field,
                    table: Some(format!("tab{:05}", 1_000 + round)),
                    name: format!("fld{field:03}"),
                },
                attribute: AttributeEdit {
                    keyword: "LABEL".into(),
                    value: Some(format!("Changed {round}")),
                },
            })
            .collect();
        client
            .call(Command::Edit { edits })
            .unwrap_or_else(|failure| panic!("{failure}"));
        if round < 2 {
            let commit = Command::Commit {
                message: format!("Round {round}"),
                tag: None,
            };
            client
                .call(commit)
                .unwrap_or_else(|failure| panic!("{failure}"));
        }
    }
    run.cx.update(|cx| {
        let session = run.shell.read(cx).session().clone();
        session.update(cx, |s, cx| s.refresh(cx));
    });
    run.settle(|run| {
        run.cx
            .update(|cx| !run.shell.read(cx).session().read(cx).is_busy())
    });
    for screen in ["changes", "versions", "diagram", "health"] {
        let switch = run.frame(|window, cx| window.click(format!("go-{screen}"), cx));
        println!("switch to {screen}: {:.1} ms", switch as f64 / 1000.0);
        run.settle(|run| {
            run.cx
                .update(|cx| !run.shell.read(cx).session().read(cx).is_busy())
        });
        run.frame(|_, _| {});
        idle(run, &format!("draw {screen} again"));
        let mut times = Vec::with_capacity(FRAMES);
        for step in 0..FRAMES {
            let key = if step % 40 < 20 { "down" } else { "up" };
            times.push(run.frame(|window, cx| press(window, key, cx)));
        }
        percentiles(&format!("a key on {screen}"), times);
    }
    all_tables_diagram(run);
}

/// The diagram of all 2,000 tables: the switch, a redraw, and a zoom.
fn all_tables_diagram(run: &mut Run) {
    run.frame(|window, cx| window.click("go-diagram", cx));
    let switch = run.frame(|window, cx| window.click("diagram-all", cx));
    println!(
        "switch the diagram to all tables: {:.1} ms",
        switch as f64 / 1000.0
    );
    run.settle(|run| {
        run.cx.update(|cx| {
            let session = run.shell.read(cx).session().read(cx);
            !session.is_busy()
        })
    });
    std::thread::sleep(Duration::from_secs(3));
    run.cx.run_until_parked();
    run.frame(|_, _| {});
    idle(run, "draw all tables of the diagram again");
    let mut times = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let id = if step % 2 == 0 {
            "diagram-zoom-in"
        } else {
            "diagram-zoom-out"
        };
        times.push(run.frame(|window, cx| window.click(id, cx)));
    }
    percentiles("zoom the diagram of all tables", times);
}

/// The time of one input and of the frame that the window then draws because something changed,
/// as a platform draws it: not again from scratch.
fn as_drawn(run: &mut Run, input: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) -> u128 {
    let started = Instant::now();
    run.cx
        .update_window(run.handle, |_, window, cx| input(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
    started.elapsed().as_micros()
}

fn typing_as_drawn(run: &mut Run) {
    let text = "tab01234 fld003 ";
    let mut keys = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let letter = text.chars().nth(step % text.len()).unwrap_or('a');
        keys.push(as_drawn(run, |window, cx| {
            if step % text.len() == 0 {
                press(window, "ctrl-a", cx);
                press(window, "backspace", cx);
            }
            let os = cx.platform_info().os;
            let mut key = Keystroke::parse_with_os(&letter.to_string(), os)
                .unwrap_or_else(|_| panic!("a letter is a key"));
            key.key_char = Some(letter.to_string());
            window.dispatch_keystroke(key, cx);
        }));
        run.cx.run_until_parked();
    }
    percentiles("type in Find: the key, drawn as a platform draws", keys);
}

fn idle(run: &mut Run, name: &str) {
    let times = (0..FRAMES)
        .map(|_| run.frame(|window, _| window.refresh()))
        .collect();
    percentiles(name, times);
}

fn redraws(run: &mut Run) {
    idle(run, "draw the schema screen again");
    run.frame(|window, cx| press(window, "ctrl-i", cx));
    idle(run, "  without the details");
    run.frame(|window, cx| press(window, "ctrl-b", cx));
    idle(run, "  without the details and the tables");
    run.frame(|window, cx| press(window, "ctrl-i", cx));
    run.frame(|window, cx| press(window, "ctrl-b", cx));
    run.frame(|window, cx| window.click("go-settings", cx));
    idle(run, "draw the settings screen again");
    run.frame(|window, cx| window.click("go-schema", cx));
}

fn moves(run: &mut Run) {
    let list = run
        .cx
        .update_window(run.handle, |_, window, _| {
            window.find("object-list").bounds()
        })
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
    let mut times = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let dy = if step < FRAMES / 2 { -120. } else { 120. };
        times.push(run.frame(|window, cx| {
            let wheel = ScrollEvent {
                position: list.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..ScrollEvent::default()
            };
            window.dispatch_event(PlatformInput::Scroll(wheel), cx);
        }));
    }
    percentiles("scroll the tables", times);
    run.frame(|window, cx| window.click("fields", cx));
    let mut times = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let key = if step % 40 < 20 { "down" } else { "up" };
        times.push(run.frame(|window, cx| press(window, key, cx)));
    }
    percentiles("move in the fields", times);
    run.frame(|window, cx| window.click("object-list", cx));
    let mut times = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let key = if step % 2 == 0 { "down" } else { "up" };
        times.push(run.frame(|window, cx| press(window, key, cx)));
        run.cx.run_until_parked();
        times.push(run.frame(|_, _| {}));
    }
    percentiles("open the next table (key and answer frames)", times);
}

fn typing(run: &mut Run) {
    run.frame(|window, cx| press(window, "ctrl-k", cx));
    let text = "tab01234 fld003 ";
    let mut times = Vec::with_capacity(FRAMES);
    let mut waits = Vec::with_capacity(FRAMES);
    let mut keys = Vec::with_capacity(FRAMES);
    for step in 0..FRAMES {
        let letter = text.chars().nth(step % text.len()).unwrap_or('a');
        let typed = run.frame(|window, cx| {
            if step % text.len() == 0 {
                press(window, "ctrl-a", cx);
                press(window, "backspace", cx);
            }
            let os = cx.platform_info().os;
            let mut key = Keystroke::parse_with_os(&letter.to_string(), os)
                .unwrap_or_else(|_| panic!("a letter is a key"));
            key.key_char = Some(letter.to_string());
            window.dispatch_keystroke(key, cx);
        });
        keys.push(typed);
        let started = Instant::now();
        run.cx.run_until_parked();
        waits.push(started.elapsed().as_micros());
        times.push(run.frame(|_, _| {}));
    }
    percentiles("type in Find: the key", keys);
    percentiles("type in Find: the answer", times);
    percentiles(
        "  wait for the engine's answer (not on the window's thread)",
        waits,
    );
}
