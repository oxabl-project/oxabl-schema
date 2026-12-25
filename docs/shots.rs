//! The pictures of the guide: each screen in the light and the dark theme,
//! through the real renderer, over the sp2k schema and the fake ABL runtime.
//!
//! It is an example of the app crate. Run it from the root of the repository:
//!
//! ```sh
//! cp docs/shots.rs crates/app/examples/guide_shots.rs
//! cargo run -p oxabl-schema --example guide_shots -- target/guide-shots
//! rm crates/app/examples/guide_shots.rs
//! docs/shrink.sh target/guide-shots docs/book/images
//! ```
//!
//! It needs a GPU or a software Vulkan driver. The program starts itself as
//! the fake runtime when its arguments name it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, HeadlessAppContext, ScrollDelta, base::Root,
    point, px, size,
};
use oxabl_schema_api::{Access, AttributeEdit, Command, Connection, Edit, ObjectKind, ObjectName, RowQuery};
use oxabl_schema_app::session::Selected;
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts, World};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
/// 2 November 2026, 09:00 UTC, so that the pictures show a plausible time.
const CLOCK_START_MS: i64 = 1_793_610_000_000;
const CLOCK_STEP_MS: i64 = 37 * 60 * 1_000;

/// A world in memory with a clock that moves like a working day.
#[derive(Clone)]
struct GuideWorld {
    inner: MemoryWorld,
    clock_ms: Arc<Mutex<i64>>,
}

impl World for GuideWorld {
    fn now_ms(&self) -> i64 {
        let mut clock = self.clock_ms.lock().unwrap_or_else(|e| e.into_inner());
        *clock += CLOCK_STEP_MS;
        *clock
    }
    fn author(&self) -> String {
        "sam".into()
    }
    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        self.inner.read(path)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        self.inner.write(path, bytes)
    }
    fn connections(&self) -> Result<Vec<Connection>, String> {
        self.inner.connections()
    }
    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        self.inner.save_connections(connections)
    }
}

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
}

struct Window {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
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

fn object(kind: ObjectKind, table: Option<&str>, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: table.map(Into::into),
        name: name.into(),
    }
}

impl Run {
    fn open(&mut self, df: Option<&str>) -> Window {
        let world = GuideWorld {
            inner: MemoryWorld::new(),
            clock_ms: Arc::new(Mutex::new(CLOCK_START_MS)),
        };
        if let Some(df) = df {
            world.inner.put("/work/sports.df", df.as_bytes());
        }
        let parts = Parts {
            world: Box::new(world),
            shelf: Box::new(MemoryShelf::new()),
            dialer: Box::new(AblDialer::new()),
        };
        let client = Client::start(parts);
        let mut shell = None;
        let engine = client.clone();
        let settings = self.directory.join("config").join("settings.json");
        let handle = self
            .cx
            .open_window(size(px(1280.), px(800.)), |window, cx| {
                let mut options = Options::ephemeral();
                options.settings = Some(settings.clone());
                options.file = df.map(|_| "/work/sports.df".into());
                let view = cx.new(|cx| Shell::new(engine, options, window, cx));
                shell = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .sure();
        self.settle();
        let window = Window {
            handle: handle.into(),
            shell: shell.sure(),
            client,
        };
        self.act(&window, |w, cx| {
            if w.try_find("not-kept-hide").is_some() {
                w.click("not-kept-hide", cx);
            }
        });
        window
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn act(&mut self, window: &Window, act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) {
        self.cx.update_window(window.handle, |_, w, cx| act(w, cx)).sure();
        self.settle();
    }

    fn click_label(&mut self, window: &Window, label: &str) {
        self.act(window, |w, cx| {
            let found = w
                .elements()
                .into_iter()
                .find(|e| e.label().is_some_and(|l| l.starts_with(label)))
                .and_then(|e| e.path().last().cloned());
            if let Some(id) = found {
                w.click(id, cx);
            }
        });
    }

    fn look(&mut self, dark: bool) {
        let appearance = if dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        self.cx.update(|cx| theme::apply(appearance, 100, None, cx));
    }

    /// Waits up to 10 s until the window shows no long work.
    fn calm(&mut self, window: &Window) {
        for _ in 0..30 {
            let busy = self
                .cx
                .update_window(window.handle, |_, w, _| {
                    w.elements()
                        .into_iter()
                        .any(|e| e.label().is_some_and(|l| l.starts_with("Working")))
                })
                .sure();
            if !busy {
                return;
            }
            self.settle();
        }
    }

    /// `name-light.png` and `name-dark.png` of the window as it is.
    fn pair(&mut self, window: &Window, name: &str) {
        self.calm(window);
        for (dark, theme) in [(false, "light"), (true, "dark")] {
            self.look(dark);
            self.settle();
            self.cx
                .update_window(window.handle, |_, w, cx| w.render_frame(cx))
                .sure();
            self.settle();
            let image = self.cx.capture_screenshot(window.handle).sure();
            let path = self.directory.join(format!("{name}-{theme}.png"));
            image.save(&path).sure();
            println!("{}", path.display());
        }
        self.look(false);
        self.settle();
    }

    fn refresh(&mut self, window: &Window) {
        self.cx.update(|cx| {
            let session = window.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.refresh(cx));
        });
        self.settle();
    }

    fn select(&mut self, window: &Window, table: &str) {
        self.cx.update(|cx| {
            let session = window.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.select(Some(Selected::Table(table.into())), cx));
        });
        self.settle();
    }

    fn connect(&mut self, window: &Window) {
        let mut text = std::fs::read_to_string(fixture("shop.rows")).sure();
        for n in 0..400 {
            let number = 100 + n;
            text.push_str(&format!(
                "Item\tItemNum={number}\tName=Part%20{number}\tNote=Spare%20part%20{number}\tPrice={number}.25\n"
            ));
        }
        let rows = self.directory.join("shop.rows");
        std::fs::write(&rows, text).sure();
        let words: Vec<String> = vec![
            "--df".into(),
            fixture("shop.df").display().to_string(),
            "--rows".into(),
            rows.display().to_string(),
            "--table-range".into(),
            "2".into(),
            "-p".into(),
            "{program}".into(),
        ];
        let connection = Connection {
            name: "sports-test".into(),
            command: fake(&words),
            directory: Some(self.directory.display().to_string()),
            runtime_directory: None,
            access: Access::ReadOnly,
            scratch_command: Vec::new(),
        };
        window.client.call(Command::SaveConnection { connection }).sure();
        window
            .client
            .call(Command::Connect {
                name: "sports-test".into(),
            })
            .sure();
        self.settle();
    }
}

fn edit(window: &Window, edits: Vec<Edit>) {
    window.client.call(Command::Edit { edits }).sure();
}

fn commit(window: &Window, message: &str, tag: Option<&str>) {
    window
        .client
        .call(Command::Commit {
            message: message.into(),
            tag: tag.map(Into::into),
        })
        .sure();
}

fn some_changes(window: &Window) {
    edit(
        window,
        vec![
            Edit::Rename {
                object: object(ObjectKind::Table, None, "State"),
                new_name: "Province".into(),
            },
            Edit::Remove {
                object: object(ObjectKind::Field, Some("Customer"), "Fax"),
            },
            Edit::Set {
                object: object(ObjectKind::Field, Some("Customer"), "Name"),
                attribute: AttributeEdit {
                    keyword: "LABEL".into(),
                    value: Some("Customer name".into()),
                },
            },
        ],
    );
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
        .map_or_else(|| PathBuf::from("guide-shots"), PathBuf::from);
    std::fs::create_dir_all(&directory).sure();
    let directory = directory.canonicalize().sure();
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
    start_and_schema(&mut run);
    versions(&mut run);
    database(&mut run);
}

fn start_and_schema(run: &mut Run) {
    let window = run.open(None);
    run.pair(&window, "start");
    run.act(&window, |w, cx| w.click("go-settings", cx));
    run.pair(&window, "settings");

    assistants(run);

    let window = run.open(Some(SP2K));
    run.select(&window, "Customer");
    run.pair(&window, "schema");
    run.act(&window, |w, cx| {
        w.click(ElementId::NamedInteger("cell-3".into(), 2), cx);
        w.input("Customer name", cx);
    });
    run.pair(&window, "edit");
    run.act(&window, |w, cx| {
        w.press("escape", cx);
        w.press("ctrl-k", cx);
        w.input("cust", cx);
    });
    run.pair(&window, "palette");
    run.act(&window, |w, cx| w.press("escape", cx));
    run.act(&window, |w, cx| w.click("go-diagram", cx));
    run.pair(&window, "diagram");
}

/// Settings while the server runs, with the switches and the folders of an assistant.
fn assistants(run: &mut Run) {
    let settings = run.directory.join("config").join("settings.json");
    std::fs::create_dir_all(settings.parent().sure()).sure();
    std::fs::write(&settings, r#"{"mcp_folders": ["/tmp", "/home/you/old-schemas"]}"#).sure();
    let window = run.open(Some(SP2K));
    run.act(&window, |w, cx| w.click("go-settings", cx));
    run.act(&window, |w, cx| w.click("mcp-on", cx));
    run.act(&window, |w, cx| {
        for _ in 0..40 {
            w.render_frame(cx);
            let input = w.find("mcp-folder-input").bounds();
            if input.origin.y + input.size.height < px(720.) {
                break;
            }
            let up = ScrollDelta::Pixels(point(px(0.), px(-100.)));
            w.scroll("settings", up, cx);
        }
    });
    run.pair(&window, "settings-folders");
    std::fs::remove_file(&settings).sure();
}

fn versions(run: &mut Run) {
    let window = run.open(Some(SP2K));
    some_changes(&window);
    commit(&window, "Rename State to Province and drop the fax", Some("release-1"));
    edit(
        &window,
        vec![Edit::Set {
            object: object(ObjectKind::Field, Some("Customer"), "City"),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Town".into()),
            },
        }],
    );
    commit(&window, "Call the city a town", None);
    edit(
        &window,
        vec![
            Edit::Set {
                object: object(ObjectKind::Field, Some("Customer"), "Phone"),
                attribute: AttributeEdit {
                    keyword: "MANDATORY".into(),
                    value: None,
                },
            },
            Edit::Remove {
                object: object(ObjectKind::Field, Some("Customer"), "Address2"),
            },
        ],
    );
    run.refresh(&window);
    run.act(&window, |w, cx| w.click("go-versions", cx));
    run.pair(&window, "versions");
    run.act(&window, |w, cx| w.click("go-changes", cx));
    run.act(&window, |w, cx| w.click(ElementId::NamedInteger("change".into(), 0), cx));
    run.pair(&window, "changes");
    run.act(&window, |w, cx| w.click("go-migration", cx));
    run.pair(&window, "migration");
}

fn database(run: &mut Run) {
    let shop = std::fs::read_to_string(fixture("shop.df")).sure();
    let window = run.open(Some(&shop));
    run.act(&window, |w, cx| w.press("ctrl-k", cx));
    run.act(&window, |w, cx| w.input("Connect to a database", cx));
    run.act(&window, |w, cx| w.press("enter", cx));
    run.pair(&window, "connect");
    run.act(&window, |w, cx| w.press("escape", cx));
    run.connect(&window);
    run.act(&window, |w, cx| w.click("go-data", cx));
    run.act(&window, |w, cx| w.click("data-table", cx));
    run.click_label(&window, "Item");
    run.pair(&window, "data");
    for n in 0..6 {
        let query = RowQuery {
            table: "Item".into(),
            limit: 40 * (n + 1),
            ..Default::default()
        };
        window.client.call(Command::Rows { query }).sure();
        window.client.call(Command::Measure).sure();
        std::thread::sleep(Duration::from_millis(1_100));
    }
    run.act(&window, |w, cx| w.click("go-health", cx));
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1_000));
        run.settle();
    }
    run.pair(&window, "health");
}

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
