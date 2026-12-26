//! Screenshots of the run panel of the Migration screen: running, stopped,
//! failed and passed, light and dark, over the fake runtime.
//!
//! Run with `cargo run -p oxabl-schema --example run_shots -- <directory>`.
//! It needs a GPU or a software Vulkan driver. The program starts itself as
//! the fake runtime when its arguments name it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, base::Root, px, size,
};
use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Edit, MigrationScript, Reply, ScriptPhase,
    StepAction, VersionId,
};
use oxabl_schema_app::session::Show;
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const WAIT: Duration = Duration::from_secs(30);

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
    state: String,
    /// The words that start the fake database.
    start: Vec<String>,
}

/// What a window opens: a project made from `df`, with `files` beside it,
/// over a fake database that `start` makes.
struct Scene {
    name: &'static str,
    df: String,
    files: Vec<(String, String)>,
    start: Vec<String>,
    width: f32,
    height: f32,
}

fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().unwrap_or_else(|error| panic!("the program: {error}"));
    let joined = args.join(&SEPARATOR.to_string());
    vec![exe.display().to_string(), format!("{FAKE}{joined}")]
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    path.join(name).display().to_string()
}

impl Run {
    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.advance_clock(Duration::from_millis(50));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&gpui_kit::Window) -> bool) {
        let started = Instant::now();
        loop {
            self.cx.advance_clock(Duration::from_millis(50));
            self.cx.run_until_parked();
            let done = self
                .cx
                .update_window(self.handle, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window)
                })
                .unwrap_or_else(|error| panic!("the window is open: {error}"));
            if done {
                return;
            }
            assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn label(window: &gpui_kit::Window, id: &'static str) -> String {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default()
    }

    fn shot(&mut self, name: &str) {
        for dark in [false, true] {
            let appearance = if dark {
                theme::Appearance::Dark
            } else {
                theme::Appearance::Light
            };
            self.cx.update(|cx| theme::apply(appearance, 100, None, cx));
            self.cx
                .update_window(self.handle, |_, window, cx| window.render_frame(cx))
                .unwrap_or_else(|error| panic!("the window is open: {error}"));
            let image = self
                .cx
                .capture_screenshot(self.handle)
                .unwrap_or_else(|error| panic!("the renderer works: {error}"));
            let suffix = if dark { "dark" } else { "light" };
            let path = self.directory.join(format!("{name}-{suffix}.png"));
            image
                .save(&path)
                .unwrap_or_else(|error| panic!("the screenshot is written: {error}"));
            println!("{}", path.display());
        }
        self.cx
            .update(|cx| theme::apply(theme::Appearance::Light, 100, None, cx));
    }

    fn call(&self, command: Command) -> Reply {
        self.client
            .call(command.clone())
            .unwrap_or_else(|failure| panic!("{command:?} failed: {failure}"))
    }

    fn connect(&mut self, fault: Option<&str>) {
        let fault = fault.map(|f| vec!["--fault".to_string(), f.to_string()]);
        self.connect_with(&fault.unwrap_or_default());
    }

    fn connect_with(&mut self, more: &[String]) {
        let mut words = self.start.clone();
        words.extend(["--state".into(), "{directory}/state".into()]);
        words.extend(more.iter().cloned());
        words.extend(["-p".into(), "{program}".into()]);
        let connection = Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(self.state.clone()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: fake(&["-p".into(), "{program}".into()]),
        };
        self.call(Command::SaveConnection { connection });
        let Reply::ConnectionState(state) = self.call(Command::Connect { name: "dev".into() })
        else {
            panic!("a connection state")
        };
        assert!(
            matches!(state, ConnectionState::Connected { .. }),
            "{state:?}"
        );
        self.wait("the connection", |window| {
            window.try_find_by_label("Connected to dev").is_some()
        });
    }

    fn version_with(&self, field: &str, script: Option<&str>) -> VersionId {
        let df = format!(
            "ADD FIELD \"{field}\" OF \"Item\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"M\"\n  POSITION 9\n  ORDER 90\n\n"
        );
        self.call(Command::Edit {
            edits: vec![Edit::Add { df }],
        });
        let commit = Command::Commit {
            message: format!("Add {field}"),
            tag: None,
        };
        let Reply::Committed(version) = self.call(commit) else {
            panic!("a version")
        };
        if let Some(abl) = script {
            let scripts = vec![MigrationScript {
                name: format!("fill-{field}"),
                phase: ScriptPhase::After,
                abl: abl.into(),
                generated: false,
            }];
            self.call(Command::SaveMigration {
                version,
                scripts: Some(scripts),
                renames: Some(Vec::new()),
            });
        }
        version
    }

    /// Scrolls the steps until the row shows, then clicks it.
    fn click_step(&mut self, at: usize) {
        let row = gpui_kit::ElementId::NamedInteger("step".into(), at as u64);
        for _ in 0..20 {
            let shown = self
                .cx
                .update_window(self.handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.try_find(row.clone()).is_some_and(|e| e.visible())
                })
                .unwrap_or(false);
            if shown {
                break;
            }
            let down = gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -3.));
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.scroll("migration-steps-panel", down, cx);
                })
                .ok();
            self.settle();
        }
        self.cx
            .update_window(self.handle, |_, window, cx| window.click(row, cx))
            .ok();
    }

    fn show(&mut self, version: VersionId) {
        self.cx.update(|cx| {
            let session = self.shell.read(cx).session().clone();
            session.update(cx, |s, cx| s.show(Show::Migration(version), cx));
        });
        self.wait("the plan", |window| {
            window.try_find("migration-steps").is_some()
        });
    }

    fn apply(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.click("migration-apply", cx);
            })
            .ok();
        self.wait("the dialog", |window| {
            window.try_find("apply-confirm").is_some()
        });
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.click("apply-confirm", cx);
                window.input("dev", cx);
                window.click("apply-ok", cx);
            })
            .ok();
    }
}

/// Opens the window of a scene, with a new client and a new fake database.
fn window(
    cx: &mut HeadlessAppContext,
    directory: &std::path::Path,
    scene: &Scene,
) -> (AnyWindowHandle, Entity<Shell>, Client, String) {
    let world = MemoryWorld::new();
    let text = std::fs::read(&scene.df).unwrap_or_else(|e| panic!("{}: {e}", scene.df));
    world.put("/work/project.df", &text);
    for (path, text) in &scene.files {
        world.put(path, text.as_bytes());
    }
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let mut options = Options::ephemeral();
    options.file = Some("/work/project.df".into());
    let mut shell = None;
    let window_client = client.clone();
    let handle = cx
        .open_window(size(px(scene.width), px(scene.height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(window_client, options, window, cx));
            shell = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap_or_else(|error| panic!("the window opens: {error}"));
    let state = directory.join(scene.name);
    if state.exists() {
        std::fs::remove_dir_all(&state).unwrap_or_else(|error| panic!("an old folder: {error}"));
    }
    std::fs::create_dir_all(&state).unwrap_or_else(|error| panic!("a folder: {error}"));
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    (handle.into(), shell, client, state.display().to_string())
}

fn open(cx: HeadlessAppContext, directory: PathBuf, scene: &Scene) -> Run {
    let mut cx = cx;
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, shell, client, state) = window(&mut cx, &directory, scene);
    let mut run = Run {
        cx,
        directory,
        handle,
        shell,
        client,
        state,
        start: scene.start.clone(),
    };
    run.settle();
    run
}

impl Run {
    /// Opens the window of another scene in place of this one.
    fn scene(&mut self, scene: &Scene) {
        let (handle, shell, client, state) = window(&mut self.cx, &self.directory, scene);
        self.handle = handle;
        self.shell = shell;
        self.client = client;
        self.state = state;
        self.start = scene.start.clone();
        self.settle();
    }
}

fn main() {
    if let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    {
        let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
        let code =
            oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
        std::process::exit(code);
    }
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
    let shop = Scene {
        name: "shop",
        df: fixture("shop.df"),
        files: Vec::new(),
        start: vec![
            "--df".into(),
            fixture("shop.df"),
            "--rows".into(),
            fixture("shop.rows"),
        ],
        width: 1280.,
        height: 820.,
    };
    let mut run = open(cx, directory, &shop);
    states(&mut run);
    for (name, width, height) in [("kinds", 1280., 820.), ("kinds-narrow", 640., 600.)] {
        run.scene(&kinds_scene(name, width, height));
        kinds(&mut run, name.strip_prefix("kinds").unwrap_or_default());
    }
}

fn case(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../migrate/tests/cases");
    path.join(name).display().to_string()
}

/// A project of the LOB case, and a version that builds a unique index, moves
/// a table and moves the LOB field: every new kind of step.
fn kinds_scene(name: &'static str, width: f32, height: f32) -> Scene {
    let from = case("lob-area.from.df");
    let text = std::fs::read_to_string(&from).unwrap_or_else(|e| panic!("{from}: {e}"));
    let to = text.replace("LOB-AREA \"Data\"", "LOB-AREA \"Notes\"").replace(
        "ADD TABLE \"Note\"\n  AREA \"Data\"",
        "ADD INDEX \"Code\" ON \"Item\"\n  AREA \"Index\"\n  UNIQUE\n  INDEX-FIELD \"Code\" ASCENDING\n\n\
         ADD TABLE \"Note\"\n  AREA \"Notes\"",
    );
    Scene {
        name,
        df: from.clone(),
        files: vec![("/work/to.df".into(), to)],
        start: vec!["--df".into(), from],
        width,
        height,
    }
}

/// The step list with each new kind, the detail of a build and of a step for
/// the person, and an apply that waits for the person.
fn kinds(run: &mut Run, suffix: &str) {
    run.call(Command::ImportDf {
        path: "/work/to.df".into(),
        mode: oxabl_schema_api::ImportMode::Ask,
    });
    let Reply::Committed(version) = run.call(Command::Commit {
        message: "Index, move and LOB".into(),
        tag: None,
    }) else {
        panic!("a version")
    };
    let Reply::Migration(migration) = run.call(Command::Migration { version }) else {
        panic!("a migration")
    };
    let at = |kind: fn(&StepAction) -> bool| {
        (migration.steps.iter())
            .position(|s| kind(&s.action))
            .unwrap_or_else(|| panic!("a step of each kind: {:?}", migration.steps))
    };
    let person = at(|a| matches!(a, StepAction::ForPerson { .. }));
    let build = at(|a| matches!(a, StepAction::ActivateIndex { .. }));
    run.connect_with(&["--no-proutil".into()]);
    run.show(version);
    run.click_step(build);
    run.wait("the build", |w| {
        Run::label(w, "step-explain").starts_with("Builds index")
    });
    run.shot(&format!("step-build{suffix}"));
    run.click_step(person);
    run.wait("the text", |w| !Run::label(w, "step-todo").is_empty());
    run.shot(&format!("step-person{suffix}"));
    run.apply();
    run.wait("the person", |w| {
        Run::label(w, "run-summary") == "Waiting for you."
    });
    run.shot(&format!("run-waiting{suffix}"));
}

fn states(run: &mut Run) {
    run.connect(None);
    let second = run.version_with("Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    let third = run.version_with("Size", None);
    run.show(second);
    run.cx
        .update_window(run.handle, |_, window, cx| {
            window.click("migration-simulate", cx)
        })
        .ok();
    run.wait("the test run", |w| {
        Run::label(w, "run-summary") == "Every step passed."
    });
    run.shot("run-passed");

    run.connect(Some("crash@RUN"));
    run.apply();
    run.wait("the failure", |w| {
        Run::label(w, "run-summary") == "A step failed."
    });
    run.shot("run-failed");

    run.connect(Some("slow@LOAD"));
    run.show(third);
    run.apply();
    run.wait("the running step", |w| {
        Run::label(w, "run-current").starts_with("Running Load the")
    });
    std::thread::sleep(Duration::from_millis(1_200));
    run.settle();
    run.shot("run-running");
    run.cx
        .update_window(run.handle, |_, window, cx| window.click("run-stop", cx))
        .ok();
    run.wait("the stop", |w| {
        Run::label(w, "run-advice").starts_with("You stopped it")
    });
    run.shot("run-stopped");
}
