//! Screenshots of every screen in a small window at the largest text size, through the real
//! renderer, over the fake ABL runtime.
//!
//! Run with `cargo test -p oxabl-schema --test shots_small -- <directory>`. It needs a GPU or a
//! software Vulkan driver, so it is not part of the test suite. The program starts itself as the
//! fake when its arguments name it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, ScrollDelta, base::Root, point,
    px, size,
};
use oxabl_schema_api::{Access, Command, Connection, Edit, ObjectKind, ObjectName};
use oxabl_schema_app::session::Selected;
use oxabl_schema_app::theme::{self, SCALE_MAX};
use oxabl_schema_app::{AppAssets, Options, Shell};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
/// The smallest window that the guide promises to work in.
const WIDTH: f32 = 800.;
const HEIGHT: f32 = 500.;

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
    scale: u16,
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../link/tests/fixtures")
        .join(name)
}

fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().sure().display().to_string();
    vec![exe, format!("{FAKE}{}", args.join(&SEPARATOR.to_string()))]
}

fn rows_file(directory: &Path) -> PathBuf {
    let mut text = std::fs::read_to_string(fixture("shop.rows")).sure();
    for n in 0..300 {
        let number = 100 + n;
        text.push_str(&format!(
            "Item\tItemNum={number}\tName=Part%20{number}\tNote=A%20note%20about%20part%20{number}\tPrice={number}.25\n"
        ));
    }
    let path = directory.join("shop.rows");
    std::fs::write(&path, text).sure();
    path
}

fn field(table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some(table.into()),
        name: name.into(),
    }
}

impl Run {
    fn open(&mut self) -> (AnyWindowHandle, Entity<Shell>) {
        let world = MemoryWorld::new();
        let shop = std::fs::read(fixture("shop.df")).sure();
        world.put("/work/shop.df", &shop);
        let parts = Parts {
            world: Box::new(world),
            shelf: Box::new(MemoryShelf::new()),
            dialer: Box::new(AblDialer::new()),
        };
        let client = Client::start(parts);
        let mut shell = None;
        let handle = self
            .cx
            .open_window(size(px(WIDTH), px(HEIGHT)), |window, cx| {
                let mut options = Options::ephemeral();
                options.file = Some("/work/shop.df".into());
                let view = cx.new(|cx| Shell::new(client, options, window, cx));
                shell = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .sure();
        let scale = self.scale;
        self.cx
            .update(|cx| theme::apply(theme::Appearance::Light, scale, None, cx));
        self.settle();
        (handle.into(), shell.sure())
    }

    fn client(&mut self, shell: &Entity<Shell>) -> Client {
        self.cx
            .update(|cx| shell.read(cx).session().read(cx).client().clone())
    }

    fn connect(&mut self, shell: &Entity<Shell>) {
        let rows = rows_file(&self.directory);
        let words: Vec<String> = vec![
            "--df".into(),
            fixture("shop.df").display().to_string(),
            "--rows".into(),
            rows.display().to_string(),
            "-p".into(),
            "{program}".into(),
        ];
        let connection = Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(self.directory.display().to_string()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: fake(&["-p".into(), "{program}".into()]),
        };
        let client = self.client(shell);
        client.call(Command::SaveConnection { connection }).sure();
        client.call(Command::Connect { name: "dev".into() }).sure();
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shot(&mut self, handle: AnyWindowHandle, name: &str) {
        self.settle();
        self.cx
            .update_window(handle, |_, window, cx| window.render_frame(cx))
            .sure();
        self.settle();
        let image = self.cx.capture_screenshot(handle).sure();
        let path = self.directory.join(format!("{name}-{}.png", self.scale));
        image.save(&path).sure();
        println!("{}", path.display());
    }

    fn act(
        &mut self,
        handle: AnyWindowHandle,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        self.cx
            .update_window(handle, |_, window, cx| act(window, cx))
            .sure();
        self.settle();
    }

    fn click_label(&mut self, handle: AnyWindowHandle, label: &str) {
        self.act(handle, |window, cx| {
            let found = window
                .elements()
                .into_iter()
                .find(|e| e.label().is_some_and(|l| l.starts_with(label)))
                .and_then(|e| e.path().last().cloned());
            if let Some(id) = found {
                window.click(id, cx);
            }
        });
    }

    fn select(&mut self, shell: &Entity<Shell>, table: &str) {
        self.cx.update(|cx| {
            let session = shell.read(cx).session().clone();
            session.update(cx, |s, cx| {
                s.select(Some(Selected::Table(table.into())), cx)
            });
        });
        self.settle();
    }

    fn go(&mut self, handle: AnyWindowHandle, screen: &str) {
        let id = format!("go-{screen}");
        for dy in [0., -1000., 1000.] {
            let at = id.clone();
            let shown = self
                .cx
                .update_window(handle, |_, window, _| {
                    window.try_find(at).is_some_and(|e| e.visible())
                })
                .sure();
            if shown {
                break;
            }
            self.act(handle, |window, cx| {
                let delta = ScrollDelta::Pixels(point(px(0.), px(dy)));
                window.scroll("rail", delta, cx);
            });
        }
        self.act(handle, |window, cx| window.click(id, cx));
    }
}

fn main() {
    if let Some(args) = std::env::args().find_map(|a| a.strip_prefix(FAKE).map(str::to_string)) {
        let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
        let code =
            oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
        std::process::exit(code);
    }
    let directory = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("shots"), PathBuf::from);
    std::fs::create_dir_all(&directory).sure();
    let directory = directory.canonicalize().sure();
    for scale in [100, SCALE_MAX] {
        let cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        let mut run = Run {
            cx,
            directory: directory.clone(),
            scale,
        };
        run.cx.update(|cx| {
            oxabl_schema_app::init(cx);
            cx.set_reduce_motion(true);
        });
        screens(&mut run);
    }
}

fn screens(run: &mut Run) {
    let (handle, shell) = run.open();
    run.select(&shell, "Item");
    run.shot(handle, "schema");
    run.click_label(handle, "Text");
    run.shot(handle, "schema-text");
    run.click_label(handle, "Indexes");
    run.shot(handle, "schema-indexes");
    run.connect(&shell);
    let client = run.client(&shell);
    let edits = vec![Edit::Rename {
        object: field("Item", "Name"),
        new_name: "Caption".into(),
    }];
    client.call(Command::Edit { edits }).sure();
    client
        .call(Command::Commit {
            message: "Rename the name".into(),
            tag: None,
        })
        .sure();
    client
        .call(Command::Edit {
            edits: vec![Edit::Remove {
                object: field("Item", "Price"),
            }],
        })
        .sure();
    run.cx.update(|cx| {
        let session = shell.read(cx).session().clone();
        session.update(cx, |s, cx| s.refresh(cx));
    });
    run.settle();
    for screen in [
        "changes",
        "versions",
        "migration",
        "diagram",
        "data",
        "health",
    ] {
        run.go(handle, screen);
        run.shot(handle, screen);
    }
    run.go(handle, "data");
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.click_label(handle, "Item");
    run.act(handle, |window, cx| window.click("data-filter-toggle", cx));
    run.shot(handle, "data-rows-filter");
    run.go(handle, "migration");
    run.act(handle, |window, cx| window.click("migration-apply", cx));
    run.shot(handle, "migration-apply");
    run.act(handle, |window, cx| window.press("escape", cx));
    run.go(handle, "guide");
    run.shot(handle, "guide");
    run.go(handle, "settings");
    run.shot(handle, "settings");
    run.act(handle, |window, cx| window.click("status-connection", cx));
    run.shot(handle, "connect");
    run.act(handle, |window, cx| window.click("connect-cancel", cx));
    run.go(handle, "schema");
    run.act(handle, |window, cx| window.press("ctrl-s", cx));
    run.shot(handle, "commit");
    run.act(handle, |window, cx| window.press("escape", cx));
    run.act(handle, |window, cx| window.press("ctrl-k", cx));
    run.shot(handle, "palette");
}

/// Ends the test with the error when a step fails.
trait Sure<T> {
    fn sure(self) -> T;
}

impl<T, E: std::fmt::Debug> Sure<T> for Result<T, E> {
    fn sure(self) -> T {
        self.unwrap_or_else(|error| panic!("{error:?}"))
    }
}

impl<T> Sure<T> for Option<T> {
    fn sure(self) -> T {
        self.unwrap_or_else(|| panic!("a value is there"))
    }
}
