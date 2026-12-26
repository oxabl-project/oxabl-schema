//! Simulate and Apply from the Migration screen, over the fake runtime.
//!
//! This test program starts itself as the fake when its arguments name it.

mod faulty;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use faulty::{Full, FullShelf};

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, VisualTestContext, Window,
    base::Root, px, size,
};
use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Edit, MigrationScript, ObjectKind, ObjectName,
    Reply, ScriptPhase, VersionId, VersionRef,
};
use oxabl_schema_app::session::Show;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts, Pending};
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

fn folder(test: &str) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui-migrate")
        .join(test);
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
    /// The schema and the rows that the fake database starts with.
    start: Vec<String>,
    /// While it is on, the project cannot save its working copy.
    full: Full,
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
        let fault = fault.map(|f| vec!["--fault".to_string(), f.to_string()]);
        self.connect_with(cx, &fault.unwrap_or_default());
    }

    /// Connects to the fake for development, with more words for the fake.
    fn connect_with(&self, cx: &mut TestAppContext, more: &[String]) {
        let mut words = self.start.clone();
        words.extend(["--state".into(), "{directory}/state".into()]);
        words.extend(more.iter().cloned());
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
    open_named(cx, "shop")
}

/// Opens the shop with a folder of its own for the test `test`.
fn open_named(cx: &mut TestAppContext, test: &str) -> Ui {
    let start = vec![
        "--df".into(),
        fixture("shop.df"),
        "--rows".into(),
        fixture("shop.rows"),
    ];
    open_with(cx, &fixture("shop.df"), start, test)
}

/// Opens a project made from the `.df` file at `df`, whose fake database
/// starts with the words `start`.
fn open_with(cx: &mut TestAppContext, df: &str, start: Vec<String>, test: &str) -> Ui {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    let text = std::fs::read(df).unwrap_or_else(|e| panic!("{df}: {e}"));
    world.put("/work/shop.df", &text);
    let full: Full = Arc::new(AtomicBool::new(false));
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(FullShelf {
            inner: Box::new(MemoryShelf::new()),
            full: Arc::clone(&full),
        }),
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
        directory: folder(test),
        start,
        full,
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
            scripts: Some(scripts),
            renames: Some(Vec::new()),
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
    ui.wait(cx, "the question of the scripts", |window, _| {
        window.try_find("run-scripts").is_some()
            && Ui::label(window, "run-refused").contains("fill-Color")
    });
    ui.act(cx, |window, cx| window.click("run-scripts", cx));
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
    ui.wait(cx, "the question of the script", |window, _| {
        window.try_find("run-again").is_some()
    });
    ui.act(cx, |window, cx| window.click("run-again", cx));
    ui.summary(cx, "Applied. The database is at this version.");
    ui.database(cx, "dev is at version 3");
    ui.wait(cx, "both versions", |window, _| {
        let labels: Vec<String> = (window.elements().into_iter())
            .filter_map(|e| e.label().map(str::to_string))
            .collect();
        let has = |text: &str| labels.iter().any(|l| l.as_str() == text);
        has("v2 Run fill-Color passed: 1 rows created")
            && has("v3 Load the pre-deploy section passed")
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
        Ui::label(window, "run-current").starts_with("Running Load the pre-deploy section")
    });
    ui.act(cx, |window, cx| window.click("run-stop", cx));
    ui.wait(cx, "the question of the stop", |window, _| {
        window.try_find("apply-stop").is_some()
    });
    ui.act(cx, |window, cx| window.click("apply-stop", cx));
    ui.wait(cx, "the stop", |window, _| {
        Ui::label(window, "run-advice") == "You stopped it. Apply again to go on from this step."
    });
    ui.database(
        cx,
        "dev stopped in version 4 at Load the pre-deploy section",
    );
    ui.connect(cx, None);
    ui.apply(cx);
    ui.summary(cx, "Applied. The database is at this version.");
    ui.database(cx, "dev is at version 4");
}

fn case(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../migrate/tests/cases")
        .join(name)
        .display()
        .to_string()
}

/// A new unique index on a machine without proutil waits for the person:
/// the run shows the line to run with Copy, and "I did it" applies again.
#[gpui_kit::test]
fn a_step_for_the_person_waits_and_i_did_it_goes_on(cx: &mut TestAppContext) {
    let base = case("base.df");
    let ui = open_with(cx, &base, vec!["--df".into(), base.clone()], "person");
    let to = std::fs::read_to_string(case("add-unique-index.df"))
        .unwrap_or_else(|error| panic!("the case: {error}"));
    let edits = vec![Edit::Add {
        df: to[to.find("ADD INDEX \"Code\"").unwrap_or(0)..]
            .split("\n\n")
            .next()
            .unwrap_or_default()
            .to_string(),
    }];
    ui.call(Command::Edit { edits });
    let Reply::Committed(version) = ui.call(Command::Commit {
        message: "A unique code".into(),
        tag: None,
    }) else {
        panic!("a version")
    };
    ui.connect_with(cx, &["--no-proutil".into()]);
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    ui.show(cx, version);
    ui.apply(cx);
    ui.summary(cx, "Waiting for you.");
    let todo = |window: &Window| Ui::label(window, "run-todo");
    ui.wait(cx, "the line to run", move |window, _| {
        let line = todo(window);
        line.starts_with("proutil ") && line.ends_with(" -C idxactivate Item.Code")
    });
    ui.database(
        cx,
        "dev waits for you in version 2 at Build the index Item.Code",
    );
    let shown = cx
        .update_window(ui.handle, |_, window, cx| {
            window.click("run-copy", cx);
            Ui::label(window, "run-todo")
        })
        .unwrap_or_default();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(shown.as_str()));
    ui.wait(cx, "the waiting step in view", move |window, _| {
        Ui::label(window, "step-title") == "Build the index Item.Code"
            && Ui::label(window, "step-todo") == shown
    });
    i_did_it(&ui, cx);
}

/// The person ran the line: here the fake gets proutil back, and "I did it"
/// applies again through the confirm dialog.
fn i_did_it(ui: &Ui, cx: &mut TestAppContext) {
    ui.connect_with(cx, &[]);
    ui.wait(cx, "I did it", |window, _| {
        window.try_find("run-did-it").is_some()
    });
    ui.act(cx, |window, cx| window.click("run-did-it", cx));
    ui.wait(cx, "the confirm dialog", |window, _| {
        window.try_find("apply-confirm").is_some()
    });
    ui.act(cx, |window, cx| {
        window.click("apply-confirm", cx);
        window.input("dev", cx);
        window.click("apply-ok", cx);
    });
    ui.summary(cx, "Applied. The database is at this version.");
    ui.database(cx, "dev is at version 2");
}

/// The answer to "did the script run" goes to the database whose name the
/// person typed, never to the one connected later.
#[gpui_kit::test]
fn the_question_of_a_script_goes_away_with_its_connection(cx: &mut TestAppContext) {
    let ui = open_named(cx, "question");
    let second = version_with(&ui, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    ui.connect(cx, Some("crash@RUN"));
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    ui.show(cx, second);
    ui.apply(cx);
    ui.summary(cx, "A step failed.");
    ui.connect(cx, None);
    ui.apply(cx);
    ui.wait(cx, "the question of the script", |window, _| {
        window.try_find("run-again").is_some()
    });

    let connection = Connection {
        name: "prod".into(),
        command: fake(&[
            "--df".into(),
            fixture("shop.df"),
            "--rows".into(),
            fixture("shop.rows"),
            "-p".into(),
            "{program}".into(),
        ]),
        directory: Some(folder("prod")),
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: Vec::new(),
    };
    ui.call(Command::SaveConnection { connection });
    ui.call(Command::Connect {
        name: "prod".into(),
    });
    ui.wait(cx, "the question to go", |window, _| {
        window.try_find("run-again").is_none() && window.try_find("run-it-ran").is_none()
    });
    let Reply::Applied(records) = ui.call(Command::Applied) else {
        panic!("the records")
    };
    assert!(
        records.iter().all(|record| record.connection == "dev"),
        "{records:?}"
    );
}

/// An apply that cannot go on ends after the person sees what differs and
/// types the name.
#[gpui_kit::test]
fn a_stopped_apply_ends_as_it_is(cx: &mut TestAppContext) {
    let ui = open_named(cx, "end");
    let second = version_with(&ui, "Weight", None);
    ui.connect(cx, Some("slow@LOAD"));
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    ui.show(cx, second);
    ui.apply(cx);
    ui.wait(cx, "the running step", |window, _| {
        Ui::label(window, "run-current").starts_with("Running Load the pre-deploy section")
    });
    ui.act(cx, |window, cx| window.click("run-stop", cx));
    ui.wait(cx, "the question of the stop", |window, _| {
        window.try_find("apply-stop").is_some()
    });
    ui.act(cx, |window, cx| window.click("apply-stop", cx));
    ui.database(
        cx,
        "dev stopped in version 2 at Load the pre-deploy section",
    );

    let state = PathBuf::from(&ui.directory).join("state");
    std::fs::create_dir_all(&state).unwrap_or_else(|e| panic!("the state: {e}"));
    let shop = std::fs::read_to_string(fixture("shop.df")).unwrap_or_else(|e| panic!("{e}"));
    let junk = "ADD TABLE \"Junk\"\n  DUMP-NAME \"junk\"\n\nADD FIELD \"j\" OF \"Junk\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  POSITION 2\n  ORDER 10\n\n";
    std::fs::write(state.join("fake.df"), format!("{junk}{shop}"))
        .unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(state.join("fake.rows"), "").unwrap_or_else(|e| panic!("{e}"));
    ui.connect(cx, None);
    ui.apply(cx);
    ui.wait(cx, "End it as it is", |window, _| {
        window.try_find("apply-end").is_some()
    });
    ui.act(cx, |window, cx| window.click("apply-end", cx));
    ui.wait(cx, "what differs", |window, _| {
        Ui::label(window, "run-refused").contains("Junk") && window.try_find("end-type").is_some()
    });
    ui.act(cx, |window, cx| window.click("end-type", cx));
    ui.wait(cx, "the end dialog", |window, _| {
        window.try_find("end-confirm").is_some()
    });
    ui.act(cx, |window, cx| {
        window.click("end-confirm", cx);
        window.input("dev", cx);
        window.click("end-ok", cx);
    });
    ui.database(cx, "dev is at version 2");
}

/// An apply of a version, held in a slow load: started in the window, or by
/// an assistant through the server of the window.
fn running_apply(ui: &Ui, cx: &mut TestAppContext, from_the_window: bool) -> Option<Pending> {
    let version = version_with(ui, "Weight", None);
    ui.connect(cx, Some("slow@LOAD"));
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    let assistant = (!from_the_window).then(|| {
        ui.client.send(Command::ApplyMigration {
            version,
            confirm: "dev".into(),
            script_ran: None,
            plan: None,
        })
    });
    if from_the_window {
        ui.show(cx, version);
        ui.apply(cx);
    }
    let session = cx.update(|cx| ui.shell.read(cx).session().clone());
    ui.wait(cx, "the running step", move |_, cx| {
        session.read(cx).running.current.is_some()
    });
    assistant
}

/// Stops the apply that holds the database, so that the test can end.
fn end_apply(ui: &Ui, cx: &mut TestAppContext, assistant: Option<Pending>) {
    match assistant {
        Some(pending) => pending.cancel(),
        None => {
            ui.act(cx, |window, cx| window.click("run-stop", cx));
            ui.wait(cx, "the question of the stop", |window, _| {
                window.try_find("apply-stop").is_some()
            });
            ui.act(cx, |window, cx| window.click("apply-stop", cx));
        }
    }
    let session = cx.update(|cx| ui.shell.read(cx).session().clone());
    ui.wait(cx, "the apply to end", move |_, cx| {
        session.read(cx).running.current.is_none()
    });
}

fn quit(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| {
        window.click("find", cx);
        let entry = oxabl_schema_app::actions::PALETTE
            .iter()
            .find(|entry| entry.label == "Quit")
            .unwrap_or_else(|| panic!("the palette has Quit"));
        window.dispatch_action((entry.action)(), cx);
    });
}

fn close(ui: &Ui, cx: &mut TestAppContext) {
    let closed = VisualTestContext::from_window(ui.handle, cx).simulate_close();
    assert!(!closed, "the window closed in the middle of an apply");
}

/// Asked in the way that `way` leaves; `title` is the question and `text` a part of what it says.
fn asked(ui: &Ui, cx: &mut TestAppContext, title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    ui.wait(cx, "the question", move |window, _| {
        window.try_find_by_label(&title).is_some()
            && (window.elements().into_iter()).any(|e| e.label().is_some_and(|l| l.contains(&text)))
    });
}

fn keep_open(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| window.close_dialog(cx));
    ui.wait(cx, "the question to go", |window, _| {
        window.try_find("apply-stop").is_none() && window.try_find("give-up").is_none()
    });
}

#[gpui_kit::test]
fn quit_and_close_ask_during_an_apply_whoever_started_it(cx: &mut TestAppContext) {
    for from_the_window in [true, false] {
        let ui = open_named(
            cx,
            if from_the_window {
                "quit-own"
            } else {
                "quit-other"
            },
        );
        let assistant = running_apply(&ui, cx, from_the_window);
        for way in [quit, close] {
            way(&ui, cx);
            asked(
                &ui,
                cx,
                "Quit during the apply?",
                "OpenEdge stops in the middle",
            );
            keep_open(&ui, cx);
        }
        end_apply(&ui, cx, assistant);
    }
}

#[gpui_kit::test]
fn quit_and_close_ask_once_when_a_save_failed_and_an_apply_runs(cx: &mut TestAppContext) {
    let ui = open_named(cx, "quit-both");
    let assistant = running_apply(&ui, cx, true);
    ui.full.store(true, Ordering::SeqCst);
    let relabel = Command::Edit {
        edits: vec![Edit::Remove {
            object: oxabl_schema_api::ObjectName {
                kind: oxabl_schema_api::ObjectKind::Field,
                table: Some("Item".into()),
                name: "Price".into(),
            },
        }],
    };
    ui.call(relabel);
    ui.wait(cx, "the red line", |window, _| {
        window.try_find("save-failed").is_some()
    });
    for way in [quit, close] {
        way(&ui, cx);
        asked(&ui, cx, "Leave without your changes?", "and an apply runs");
        ui.act(cx, |window, _| {
            assert!(window.try_find_by_label("Quit during the apply?").is_none());
        });
        keep_open(&ui, cx);
    }
    end_apply(&ui, cx, assistant);
}

fn price() -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some("Item".into()),
        name: "Price".into(),
    }
}

fn commit(ui: &Ui, edit: Edit) -> VersionId {
    ui.call(Command::Edit { edits: vec![edit] });
    let commit = Command::Commit {
        message: "Price".into(),
        tag: None,
    };
    let Reply::Committed(version) = ui.call(commit) else {
        panic!("a version")
    };
    version
}

/// Renames Price to Cost, says on Changes that it is the same field, and plans.
fn plan_an_accepted_rename(ui: &Ui, cx: &mut TestAppContext) -> VersionId {
    ui.connect(cx, None);
    let version = commit(
        ui,
        Edit::Rename {
            object: price(),
            new_name: "Cost".into(),
        },
    );
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    cx.update(|cx| {
        let session = ui.shell.read(cx).session().clone();
        let show = Show::Compare {
            from: VersionRef::Version(VersionId(1)),
            to: VersionRef::Version(version),
        };
        session.update(cx, |s, cx| s.show(show, cx));
    });
    let yes = |window: &Window| {
        let element = window.elements().into_iter().find(|e| {
            e.label()
                .is_some_and(|l| l.starts_with("Same field?") && l.ends_with("Yes"))
        });
        element.and_then(|e| e.path().last().cloned())
    };
    ui.wait(cx, "the question of the rename", |window, _| {
        yes(window).is_some()
    });
    ui.act(cx, |window, cx| {
        let id = yes(window).unwrap_or_else(|| panic!("the button"));
        window.click(id, cx);
    });
    ui.wait(cx, "the answer", |window, _| yes(window).is_none());
    ui.act(cx, |window, cx| window.click("changes-plan", cx));
    ui.wait(cx, "the plan of the rename", |window, _| {
        (window.elements().iter())
            .any(|e| e.label().is_some_and(|l| l.contains("Renamed from Price")))
            && window
                .try_find("migration-apply")
                .is_some_and(|e| e.disabled() != Some(true))
    });
    version
}

/// The fake database as `.df` text and rows.
fn state(ui: &Ui) -> String {
    let path = PathBuf::from(&ui.directory).join("state");
    let files: Vec<PathBuf> = if path.is_dir() {
        let read = std::fs::read_dir(&path).unwrap_or_else(|e| panic!("the state: {e}"));
        read.filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect()
    } else {
        vec![path]
    };
    files
        .iter()
        .map(|file| String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).into_owned())
        .collect()
}

#[gpui_kit::test]
fn apply_runs_the_rename_that_the_person_accepted(cx: &mut TestAppContext) {
    let ui = open_named(cx, "rename-apply");
    let version = plan_an_accepted_rename(&ui, cx);
    ui.act(cx, |window, _| {
        assert_ne!(window.find("migration-save").disabled(), Some(true));
    });
    ui.apply(cx);
    ui.summary(cx, "Applied. The database is at this version.");
    let state = state(&ui);
    assert!(state.contains("cost=2.50\titemnum=2"), "{state}");
    let Reply::Migration(kept) = ui.call(Command::Migration { version }) else {
        panic!("a migration")
    };
    assert_eq!(kept.renames.len(), 1);
}

#[gpui_kit::test]
fn a_rename_is_kept_by_save(cx: &mut TestAppContext) {
    let ui = open_named(cx, "rename-save");
    let version = plan_an_accepted_rename(&ui, cx);
    ui.act(cx, |window, cx| window.click("migration-save", cx));
    ui.wait(cx, "Save to end", |window, _| {
        window.find("migration-save").disabled() == Some(true)
    });
    let Reply::Migration(kept) = ui.call(Command::Migration { version }) else {
        panic!("a migration")
    };
    assert_eq!(kept.renames.len(), 1);
    ui.act(cx, |window, cx| window.click("migration-simulate", cx));
    ui.summary(cx, "Every step passed.");
}

#[gpui_kit::test]
fn the_question_of_apply_names_what_is_lost(cx: &mut TestAppContext) {
    let ui = open_named(cx, "loss");
    ui.connect(cx, None);
    let version = commit(&ui, Edit::Remove { object: price() });
    ui.act(cx, |window, cx| window.clear_notifications(cx));
    ui.show(cx, version);
    ui.act(cx, |window, cx| window.click("migration-apply", cx));
    ui.wait(cx, "what is lost", |window, _| {
        Ui::label(window, "apply-losses").starts_with("Data loss: Item.Price")
    });
    // An assistant renames in the meantime: the plan that was shown must not run.
    ui.call(Command::SaveMigration {
        version,
        scripts: Some(vec![MigrationScript {
            name: "extra".into(),
            phase: ScriptPhase::After,
            abl: "MESSAGE 1.".into(),
            generated: false,
        }]),
        renames: Some(Vec::new()),
    });
    ui.act(cx, |window, cx| {
        window.click("apply-confirm", cx);
        window.input("dev", cx);
        window.click("apply-ok", cx);
    });
    ui.wait(cx, "the refusal", |window, _| {
        Ui::label(window, "run-refused").contains("is not the plan that you saw")
    });
}
