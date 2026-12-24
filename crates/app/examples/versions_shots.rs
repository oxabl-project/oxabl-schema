//! Screenshots of the Changes, Versions and Migration screens, through the
//! real renderer.
//!
//! Run with `cargo run -p oxabl-schema --example versions_shots -- <directory>`.
//! It needs a GPU or a software Vulkan driver.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, HeadlessAppContext, Pixels, Size,
    base::Root, px, size,
};
use oxabl_schema_api::{Command, Edit, ObjectKind, ObjectName};
use oxabl_schema_app::session::Show;
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
/// The versions of the large timeline.
const MANY_VERSIONS: u32 = 10_000;

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
}

struct Window {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
}

impl Run {
    fn open(&mut self, size: Size<Pixels>, df: &str) -> Window {
        let world = MemoryWorld::new();
        world.put("/work/schema.df", df.as_bytes());
        let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
        let mut shell = None;
        let window_client = client.clone();
        let handle = self
            .cx
            .open_window(size, |window, cx| {
                let view = cx.new(|cx| Shell::new(window_client, Options::ephemeral(), window, cx));
                shell = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .unwrap_or_else(|error| panic!("the window opens: {error}"));
        let window = Window {
            handle: handle.into(),
            shell: shell.unwrap_or_else(|| panic!("the window ran its builder")),
            client,
        };
        self.cx.update(|cx| {
            let session = window.shell.read(cx).session().clone();
            session.update(cx, |s, cx| {
                s.create(
                    "/work/schema.oxs".into(),
                    Some("/work/schema.df".into()),
                    cx,
                );
            });
        });
        self.settle();
        window
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn shot(&mut self, window: &Window, name: &str) {
        self.settle();
        self.act(window, |window, cx| window.render_frame(cx));
        let image = self
            .cx
            .capture_screenshot(window.handle)
            .unwrap_or_else(|error| panic!("the renderer works: {error}"));
        let path = self.directory.join(format!("{name}.png"));
        image
            .save(&path)
            .unwrap_or_else(|error| panic!("the screenshot is written: {error}"));
        println!("{}", path.display());
    }

    fn act(
        &mut self,
        window: &Window,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        self.cx
            .update_window(window.handle, |_, w, cx| act(w, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    fn show(&mut self, window: &Window, show: Show) {
        self.cx.update(|cx| {
            let session = window.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.show(show, cx));
        });
        self.settle();
    }

    /// Reads the project again after commands that went past the window.
    fn refresh(&mut self, window: &Window) {
        self.cx.update(|cx| {
            let session = window.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.refresh(cx));
        });
        self.settle();
    }

    fn dark(&mut self, dark: bool) {
        let appearance = if dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        self.cx.update(|cx| theme::apply(appearance, 100, None, cx));
    }
}

fn send(window: &Window, command: Command) {
    window
        .client
        .send(command)
        .wait()
        .unwrap_or_else(|failure| panic!("the engine answers: {failure}"));
}

fn object(kind: ObjectKind, table: Option<&str>, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: table.map(Into::into),
        name: name.into(),
    }
}

/// Edits that make a rename, a dropped field and a changed label.
fn some_changes(window: &Window) {
    let edits = vec![
        Edit::Rename {
            object: object(ObjectKind::Table, None, "State"),
            new_name: "Province".into(),
        },
        Edit::Remove {
            object: object(ObjectKind::Field, Some("Customer"), "Fax"),
        },
        Edit::Unset {
            object: object(ObjectKind::Field, Some("Customer"), "Name"),
            keyword: "LABEL".into(),
        },
    ];
    send(window, Command::Edit { edits });
}

fn main() {
    let directory = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("shots"), PathBuf::from);
    std::fs::create_dir_all(&directory)
        .unwrap_or_else(|error| panic!("the directory is made: {error}"));
    let cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    let mut run = Run { cx, directory };
    run.cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let started = Instant::now();
    changes(&mut run);
    versions(&mut run);
    migration(&mut run);
    println!("done in {} ms", started.elapsed().as_millis());
}

fn changes(run: &mut Run) {
    let window = run.open(size(px(1440.), px(900.)), SP2K);
    run.act(&window, |w, cx| w.click("go-changes", cx));
    run.shot(&window, "changes-empty-light");
    some_changes(&window);
    run.refresh(&window);
    run.act(&window, |w, cx| {
        w.click(ElementId::NamedInteger("change".into(), 0), cx);
    });
    run.shot(&window, "changes-light");
    run.act(&window, |w, cx| w.press("f8", cx));
    run.dark(true);
    run.shot(&window, "changes-member-dark");
    run.act(&window, |w, cx| {
        w.press("shift-f8", cx);
        w.click(ElementId::NamedInteger("change".into(), 0), cx);
    });
    run.settle();
    run.act(&window, |w, cx| {
        let path = w.find_by_label("Text").path().to_vec();
        if let Some(id) = path.last().cloned() {
            w.click(id, cx);
        }
    });
    run.shot(&window, "changes-text-dark");
    run.dark(false);
    run.shot(&window, "changes-text-light");
    run.act(&window, |w, cx| w.click("diff-mode", cx));
    run.shot(&window, "changes-unified-light");

    let narrow = run.open(size(px(640.), px(480.)), SP2K);
    some_changes(&narrow);
    run.refresh(&narrow);
    run.act(&narrow, |w, cx| w.click("go-changes", cx));
    run.shot(&narrow, "changes-narrow-light");
    run.show(
        &narrow,
        Show::Compare {
            from: oxabl_schema_api::VersionRef::File("/work/missing.df".into()),
            to: oxabl_schema_api::VersionRef::Draft,
        },
    );
    run.shot(&narrow, "changes-error-light");
}

fn versions(run: &mut Run) {
    let window = run.open(size(px(1440.), px(900.)), SP2K);
    some_changes(&window);
    send(
        &window,
        Command::Commit {
            message: "Rename State to Province and drop the fax".into(),
            tag: Some("release-1".into()),
        },
    );
    send(
        &window,
        Command::Edit {
            edits: vec![Edit::Unset {
                object: object(ObjectKind::Field, Some("Customer"), "City"),
                keyword: "LABEL".into(),
            }],
        },
    );
    send(
        &window,
        Command::Commit {
            message: "Drop the label of City".into(),
            tag: None,
        },
    );
    run.refresh(&window);
    run.act(&window, |w, cx| w.click("go-versions", cx));
    run.shot(&window, "versions-light");
    run.dark(true);
    run.shot(&window, "versions-dark");
    run.dark(false);

    let started = Instant::now();
    let many = run.open(size(px(1280.), px(800.)), "ADD TABLE \"t\"\n\nADD FIELD \"f\" OF \"t\" AS integer\n  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\n");
    for n in 1..MANY_VERSIONS {
        let edits = vec![Edit::Set {
            object: object(ObjectKind::Field, Some("t"), "f"),
            attribute: oxabl_schema_api::AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(format!("Label {n}")),
            },
        }];
        send(&many, Command::Edit { edits });
        send(
            &many,
            Command::Commit {
                message: format!("Label {n}"),
                tag: None,
            },
        );
    }
    println!(
        "{MANY_VERSIONS} versions in {} ms",
        started.elapsed().as_millis()
    );
    run.refresh(&many);
    let shown = Instant::now();
    run.act(&many, |w, cx| w.click("go-versions", cx));
    run.shot(&many, "versions-10000-light");
    println!("timeline shown in {} ms", shown.elapsed().as_millis());
    run.act(&many, |w, cx| {
        w.click("versions-timeline", cx);
        w.press("end", cx);
    });
    run.shot(&many, "versions-10000-end-light");
}

fn migration(run: &mut Run) {
    let window = run.open(size(px(1440.), px(900.)), SP2K);
    some_changes(&window);
    send(
        &window,
        Command::Commit {
            message: "Rename State and drop the fax".into(),
            tag: None,
        },
    );
    run.refresh(&window);
    run.show(&window, Show::Migration(oxabl_schema_api::VersionId(2)));
    run.act(&window, |w, cx| {
        w.click(ElementId::NamedInteger("step".into(), 0), cx);
    });
    run.shot(&window, "migration-light");
    run.act(&window, |w, cx| w.click("migration-simulate", cx));
    run.settle();
    run.dark(true);
    run.shot(&window, "migration-run-dark");
    run.dark(false);
    run.act(&window, |w, cx| {
        w.click(ElementId::NamedInteger("step".into(), 1), cx);
    });
    run.shot(&window, "migration-section-light");
    run.show(
        &window,
        Show::Plan {
            from: oxabl_schema_api::VersionRef::Head,
            to: oxabl_schema_api::VersionRef::Draft,
            renames: Vec::new(),
        },
    );
    run.shot(&window, "migration-nothing-light");

    let narrow = run.open(size(px(640.), px(480.)), SP2K);
    some_changes(&narrow);
    run.refresh(&narrow);
    run.act(&narrow, |w, cx| w.click("go-migration", cx));
    run.shot(&narrow, "migration-narrow-light");
}
