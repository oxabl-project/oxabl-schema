//! Simulate and Apply from the Migration screen, over the fake runtime.
//!
//! This test program starts itself as the fake when its arguments name it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window, base::Root, px, size,
};
use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Edit, MigrationScript, Reply, ScriptPhase,
    VersionId,
};
use oxabl_schema_app::session::Show;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const WAIT: Duration = Duration::from_secs(20);

#[test]
fn fake_avm() {
    let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    else {
        return;
    };
    let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}

fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().unwrap_or_else(|error| panic!("the test program: {error}"));
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe.display().to_string(),
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    path.join(name).display().to_string()
}

fn folder() -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui-migrate");
    if path.exists() {
        std::fs::remove_dir_all(&path).unwrap_or_else(|error| panic!("an old folder: {error}"));
    }
    std::fs::create_dir_all(&path).unwrap_or_else(|error| panic!("a test folder: {error}"));
    path.display().to_string()
}

struct Ui {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
    directory: String,
}

impl Ui {
    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        mut ready: impl FnMut(&mut Window, &mut App) -> bool,
    ) {
        let started = Instant::now();
        loop {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            let done = cx
                .update_window(self.handle, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window, cx)
                })
                .unwrap_or_else(|error| panic!("the window is open: {error}"));
            if done {
                return;
            }
            if started.elapsed() >= WAIT {
                let shown = cx
                    .update_window(self.handle, |_, window, _| {
                        let labels = window
                            .elements()
                            .into_iter()
                            .filter_map(|e| e.label().map(str::to_string));
                        labels.collect::<Vec<_>>().join("\n")
                    })
                    .unwrap_or_default();
                panic!("timed out waiting for {what}. On screen:\n{shown}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.handle, |_, window, cx| f(window, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    fn call(&self, command: Command) -> Reply {
        self.client
            .call(command.clone())
            .unwrap_or_else(|failure| panic!("{command:?} failed: {failure}"))
    }

    /// Connects to the fake for development, with a fault or none.
    fn connect(&self, cx: &mut TestAppContext, fault: Option<&str>) {
        let mut words: Vec<String> = vec![
            "--df".into(),
            fixture("shop.df"),
            "--rows".into(),
            fixture("shop.rows"),
            "--state".into(),
            "{directory}/state".into(),
        ];
        if let Some(fault) = fault {
            words.extend(["--fault".into(), fault.into()]);
        }
        words.extend(["-p".into(), "{program}".into()]);
        let connection = Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(self.directory.clone()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: fake(&["-p".into(), "{program}".into()]),
        };
        self.call(Command::SaveConnection { connection });
        self.call(Command::Connect { name: "dev".into() });
        let session = cx.update(|cx| self.shell.read(cx).session().clone());
        self.wait(cx, "the connection", move |_, cx| {
            matches!(
                session.read(cx).connection,
                ConnectionState::Connected { .. }
            )
        });
    }

    fn label(window: &Window, id: &'static str) -> String {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default()
    }

    fn show(&self, cx: &mut TestAppContext, version: VersionId) {
        cx.update(|cx| {
            let session = self.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.show(Show::Migration(version), cx));
        });
        self.wait(cx, "the plan", |window, _| {
            window.try_find("migration-steps").is_some()
        });
    }

    /// Clicks Apply and types the name of the connection.
    fn apply(&self, cx: &mut TestAppContext) {
        self.wait(cx, "Apply to be ready", |window, _| {
            window
                .try_find("migration-apply")
                .is_some_and(|e| e.disabled() != Some(true))
        });
        self.act(cx, |window, cx| window.click("migration-apply", cx));
        self.wait(cx, "the confirm dialog", |window, _| {
            window.try_find("apply-confirm").is_some()
        });
        self.act(cx, |window, cx| {
            window.click("apply-confirm", cx);
            window.input("dev", cx);
            window.click("apply-ok", cx);
        });
    }

    fn summary(&self, cx: &mut TestAppContext, text: &'static str) {
        self.wait(cx, text, move |window, _| {
            Ui::label(window, "run-summary") == text
        });
    }

    fn database(&self, cx: &mut TestAppContext, start: &'static str) {
        self.wait(cx, start, move |window, _| {
            (window.elements().iter()).any(|e| e.label().is_some_and(|l| l.starts_with(start)))
        });
    }
}

fn open(cx: &mut TestAppContext) -> Ui {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    let shop = std::fs::read(fixture("shop.df")).unwrap_or_else(|e| panic!("shop.df: {e}"));
    world.put("/work/shop.df", &shop);
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let mut options = Options::ephemeral();
    options.file = Some("/work/shop.df".into());
    let mut shell = None;
    let window_client = client.clone();
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(window_client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let ui = Ui {
        handle: handle.into(),
        shell: shell.unwrap_or_else(|| panic!("the window ran its builder")),
        client,
        directory: folder(),
    };
    ui.wait(cx, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    ui
}

/// Adds a field to Item, commits it, and keeps an after script with it.
fn version_with(ui: &Ui, field: &str, script: Option<&str>) -> VersionId {
    let df = format!(
        "ADD FIELD \"{field}\" OF \"Item\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"M\"\n  POSITION 9\n  ORDER 90\n\n"
    );
    ui.call(Command::Edit {
        edits: vec![Edit::Add { df }],
    });
    let commit = Command::Commit {
        message: format!("Add {field}"),
        tag: None,
    };
    let Reply::Committed(version) = ui.call(commit) else {
        panic!("a version")
    };
    if let Some(abl) = script {
        let scripts = vec![MigrationScript {
            name: format!("fill-{field}"),
            phase: ScriptPhase::After,
            abl: abl.into(),
            generated: false,
        }];
        ui.call(Command::SaveMigration {
            version,
            scripts,
            renames: Vec::new(),
        });
    }
    version
}

#[gpui_kit::test]
fn simulate_then_apply_two_versions_through_a_crash_and_a_stop(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.connect(cx, None);
    let second = version_with(&ui, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    let third = version_with(&ui, "Size", None);
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    ui.show(cx, second);
    ui.act(cx, |window, cx| window.click("migration-simulate", cx));
    ui.summary(cx, "Every step passed.");

    ui.connect(cx, Some("crash@RUN"));
    ui.apply(cx);
    ui.summary(cx, "A step failed.");
    ui.wait(cx, "the advice", |window, _| {
        Ui::label(window, "run-advice").contains("apply again: it goes on from this step")
    });
    ui.database(cx, "dev stopped in version 2 at Run fill-Color");

    ui.connect(cx, None);
    ui.show(cx, third);
    ui.apply(cx);
    ui.summary(cx, "Applied. The database is at this version.");
    ui.database(cx, "dev is at version 3");
    ui.wait(cx, "both versions", |window, _| {
        let labels: Vec<String> = (window.elements().into_iter())
            .filter_map(|e| e.label().map(str::to_string))
            .collect();
        let has = |text: &str| labels.iter().any(|l| l.as_str() == text);
        has("v2 Run fill-Color passed") && has("v3 Load part 1 passed")
    });

    stop_then_go_on(&ui, cx);
}

/// A load that hangs shows as running, stops, and the next apply goes on.
fn stop_then_go_on(ui: &Ui, cx: &mut TestAppContext) {
    let fourth = version_with(ui, "Weight", None);
    ui.connect(cx, Some("slow@LOAD"));
    ui.show(cx, fourth);
    ui.apply(cx);
    ui.wait(cx, "the running step", |window, _| {
        Ui::label(window, "run-current").starts_with("Running Load part 1")
    });
    ui.act(cx, |window, cx| window.click("run-stop", cx));
    ui.wait(cx, "the stop", |window, _| {
        Ui::label(window, "run-advice") == "You stopped it. Apply again to go on from this step."
    });
    ui.database(cx, "dev stopped in version 4 at Load part 1");
    ui.connect(cx, None);
    ui.apply(cx);
    ui.summary(cx, "Applied. The database is at this version.");
    ui.database(cx, "dev is at version 4");
}
