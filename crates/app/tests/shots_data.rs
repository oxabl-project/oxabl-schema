//! Screenshots of the Data, Health and Diagram screens in their states,
//! through the real renderer, over the fake ABL runtime.
//!
//! Run with `cargo test -p oxabl-schema --test shots_data -- <directory>`. It
//! needs a GPU or a software Vulkan driver, so it is not part of the test suite.
//! The program starts itself as the fake when its arguments name it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, Pixels, Size, base::Root, px,
    size,
};
use oxabl_schema_api::{Access, Command, Connection, Edit, RowQuery};
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::{MemoryWorld, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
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
    for n in 0..1_500 {
        let number = 100 + n;
        text.push_str(&format!(
            "Item\tItemNum={number}\tName=Part%20{number}\tNote=A%20longer%20note%20about%20part%20{number}%2C%20with%20enough%20words%20to%20need%20the%20side%20view\tPrice={number}.25\n"
        ));
    }
    let path = directory.join("shop.rows");
    std::fs::write(&path, text).sure();
    path
}

impl Run {
    fn open(&mut self, size: Size<Pixels>, df: &str) -> (AnyWindowHandle, Entity<Shell>) {
        let world = MemoryWorld::new();
        world.put("/work/schema.df", df.as_bytes());
        let parts = Parts {
            world: Box::new(world),
            shelf: Box::new(MemoryShelf::new()),
            dialer: Box::new(AblDialer::new()),
        };
        let client = Client::start(parts);
        let mut shell = None;
        let handle = self
            .cx
            .open_window(size, |window, cx| {
                let mut options = Options::ephemeral();
                options.file = Some("/work/schema.df".into());
                let view = cx.new(|cx| Shell::new(client, options, window, cx));
                shell = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .sure();
        self.settle();
        (handle.into(), shell.sure())
    }

    fn connect(&mut self, shell: &Entity<Shell>, table_range: Option<u32>) {
        let rows = rows_file(&self.directory);
        let mut words: Vec<String> = vec![
            "--df".into(),
            fixture("shop.df").display().to_string(),
            "--rows".into(),
            rows.display().to_string(),
        ];
        if let Some(range) = table_range {
            words.extend(["--table-range".into(), range.to_string()]);
        }
        words.extend(["-p".into(), "{program}".into()]);
        let client = self.client(shell);
        let connection = Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(self.directory.display().to_string()),
            runtime_directory: None,
            access: Access::ReadOnly,
            scratch_command: Vec::new(),
        };
        client.call(Command::SaveConnection { connection }).sure();
        client.call(Command::Connect { name: "dev".into() }).sure();
        self.settle();
    }

    fn client(&mut self, shell: &Entity<Shell>) -> Client {
        self.cx
            .update(|cx| shell.read(cx).session().read(cx).client().clone())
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
        let path = self.directory.join(format!("{name}.png"));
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

    fn dark(&mut self, dark: bool) {
        let appearance = if dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        self.cx.update(|cx| theme::apply(appearance, 100, None, cx));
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
    if std::env::args().any(|a| a == "--connect") {
        connect_states(&mut run);
        return;
    }
    data(&mut run);
    health(&mut run);
    diagram(&mut run);
    connect_states(&mut run);
}

/// The connect dialog after a failed test, a lost connection on Data and in
/// the status bar, and the rows of Settings.
fn connect_states(run: &mut Run) {
    let shop = std::fs::read_to_string(fixture("shop.df")).sure();
    let (handle, shell) = run.open(size(px(1280.), px(800.)), &shop);
    let printed = "** There is no server active for database shop on -H db1 -S 20599. (704)";
    let command = fake(&["--fail-with".into(), printed.into()])
        .iter()
        .map(|word| format!("'{word}'"))
        .collect::<Vec<_>>()
        .join(" ");
    run.act(handle, |window, cx| window.click("status-connection", cx));
    run.act(handle, |window, cx| {
        window.click("connect-name", cx);
        window.input("shop", cx);
        window.click("connect-place-command", cx);
        window.click("connect-command", cx);
        window.input(&command, cx);
        window.click("connect-test", cx);
    });
    for _ in 0..10 {
        run.settle();
    }
    run.act(handle, |window, cx| window.click("connect-details", cx));
    run.shot(handle, "connect-failed-light");
    run.dark(true);
    run.shot(handle, "connect-failed-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("connect-cancel", cx));

    let rows = rows_file(&run.directory);
    let words = vec![
        "--df".into(),
        fixture("shop.df").display().to_string(),
        "--rows".into(),
        rows.display().to_string(),
        "--fault".into(),
        "crash@MEASURE".into(),
        "-p".into(),
        "{program}".into(),
    ];
    let client = run.client(&shell);
    let connection = Connection {
        name: "dev".into(),
        command: fake(&words),
        directory: Some(run.directory.display().to_string()),
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: Vec::new(),
    };
    client.call(Command::SaveConnection { connection }).sure();
    client.call(Command::Connect { name: "dev".into() }).sure();
    run.settle();
    client.call(Command::Measure).ok();
    run.act(handle, |window, cx| window.click("go-data", cx));
    for _ in 0..5 {
        run.settle();
    }
    run.shot(handle, "data-lost-light");
    run.dark(true);
    run.shot(handle, "data-lost-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("go-settings", cx));
    run.shot(handle, "settings-lost-light");
    run.dark(true);
    run.shot(handle, "settings-lost-dark");
    run.dark(false);
}

fn data(run: &mut Run) {
    let shop = std::fs::read_to_string(fixture("shop.df")).sure();
    let (handle, shell) = run.open(size(px(1440.), px(900.)), &shop);
    run.act(handle, |window, cx| window.click("go-data", cx));
    run.shot(handle, "data-disconnected-light");
    run.connect(&shell, None);
    run.shot(handle, "data-empty-light");
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.click_label(handle, "Item");
    run.shot(handle, "data-rows-light");
    run.act(handle, |window, cx| {
        window.click(
            gpui_kit::ElementId::NamedInteger("data-cell-2".into(), 2),
            cx,
        );
        window.press("enter", cx);
    });
    run.dark(true);
    run.shot(handle, "data-row-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("data-columns", cx));
    run.shot(handle, "data-columns-light");
    run.act(handle, |window, cx| {
        window.click("data-columns", cx);
        window.click("data-search", cx);
        window.input("red", cx);
        window.press("enter", cx);
    });
    run.shot(handle, "data-search-light");
    let client = run.client(&shell);
    let ghost = "ADD TABLE \"Ghost\"\n  AREA \"Schema Area\"\n\nADD FIELD \"Id\" OF \"Ghost\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  ORDER 10\n\n";
    client
        .call(Command::Edit {
            edits: vec![Edit::Add { df: ghost.into() }],
        })
        .sure();
    run.settle();
    run.act(handle, |window, cx| {
        window.click("data-search-back", cx);
        window.click("data-table", cx);
    });
    run.click_label(handle, "Ghost");
    run.shot(handle, "data-error-light");

    let (handle, shell) = run.open(size(px(640.), px(480.)), &shop);
    run.act(handle, |window, cx| window.click("go-data", cx));
    run.connect(&shell, None);
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.click_label(handle, "Item");
    run.act(handle, |window, cx| {
        window.click(
            gpui_kit::ElementId::NamedInteger("data-cell-1".into(), 3),
            cx,
        );
        window.press("enter", cx);
    });
    run.shot(handle, "data-narrow-light");
}

fn health(run: &mut Run) {
    let shop = std::fs::read_to_string(fixture("shop.df")).sure();
    let (handle, shell) = run.open(size(px(1440.), px(900.)), &shop);
    run.act(handle, |window, cx| window.click("go-health", cx));
    run.shot(handle, "health-disconnected-light");
    run.connect(&shell, Some(1));
    let client = run.client(&shell);
    for n in 0..6 {
        let query = RowQuery {
            table: "Item".into(),
            limit: 40 * (n + 1),
            ..Default::default()
        };
        client.call(Command::Rows { query }).sure();
        client.call(Command::Measure).sure();
        std::thread::sleep(Duration::from_millis(1_100));
    }
    run.act(handle, |window, cx| window.click("go-data", cx));
    run.act(handle, |window, cx| window.click("go-health", cx));
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1_000));
        run.settle();
    }
    run.shot(handle, "health-light");
    run.dark(true);
    run.shot(handle, "health-dark");
    run.dark(false);
    run.act(handle, |window, cx| {
        window.click("health-as-table-Reads", cx)
    });
    run.shot(handle, "health-table-light");

    let (handle, shell) = run.open(size(px(800.), px(700.)), &shop);
    run.connect(&shell, None);
    run.act(handle, |window, cx| window.click("go-health", cx));
    run.shot(handle, "health-narrow-light");
}

fn diagram(run: &mut Run) {
    let (handle, _) = run.open(size(px(1440.), px(900.)), SP2K);
    run.act(handle, |window, cx| window.click("go-diagram", cx));
    run.shot(handle, "diagram-neighbours-light");
    run.act(handle, |window, cx| window.click("diagram-all", cx));
    run.shot(handle, "diagram-all-light");
    run.dark(true);
    run.act(handle, |window, cx| {
        window.click("diagram-zoom-in", cx);
        window.click("diagram-zoom-in", cx);
        window.click("diagram-zoom-in", cx);
    });
    run.shot(handle, "diagram-zoomed-dark");
    run.dark(false);

    let (handle, _) = run.open(size(px(640.), px(480.)), SP2K);
    run.act(handle, |window, cx| window.click("go-diagram", cx));
    run.shot(handle, "diagram-narrow-light");

    let (handle, _) = run.open(size(px(2560.), px(1440.)), &schema_df(2_000, 8, 7));
    let started = std::time::Instant::now();
    run.act(handle, |window, cx| window.click("go-diagram", cx));
    run.act(handle, |window, cx| window.click("diagram-all", cx));
    run.shot(handle, "diagram-2000");
    println!(
        "2,000 tables laid out and drawn in {} ms",
        started.elapsed().as_millis()
    );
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
