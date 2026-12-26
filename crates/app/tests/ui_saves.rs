//! A project that cannot save, and what the window says and refuses then: the red line, the
//! questions at quit and close, the notice of a repaired file, and the files that never replace
//! the open project.

mod faulty;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use faulty::{Full, FullShelf};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, Window,
    base::Root, px, size,
};
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, Reply, VersionRef};
use oxabl_schema_app::session::SessionEvent;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::NoDatabase;
use oxabl_schema_engine::{Client, Parts, RealWorld};
use oxabl_schema_store::FileShelf;

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(15);

struct Ui {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
    full: Full,
    folder: PathBuf,
    /// What the session said went wrong, in order.
    failures: Rc<RefCell<Vec<String>>>,
}

fn folder(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap_or_else(|error| panic!("a clean folder: {error}"));
    }
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("a folder: {error}"));
    folder
}

fn client_in(folder: &Path, full: &Full) -> Client {
    let world = RealWorld {
        connections_file: Some(folder.join("connections.json")),
    };
    Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(FullShelf {
            inner: Box::new(FileShelf::default()),
            full: Arc::clone(full),
        }),
        dialer: Box::new(NoDatabase),
    })
}

/// A window on `file`, a `.df` or a project in `folder`.
fn open(cx: &mut TestAppContext, folder: PathBuf, file: &Path) -> Ui {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let full: Full = Arc::new(AtomicBool::new(false));
    let client = client_in(&folder, &full);
    let mut options = Options::ephemeral();
    options.file = Some(file.to_path_buf());
    let mut shell = None;
    let window_client = client.clone();
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(window_client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    let failures = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&failures);
    cx.update(|cx| {
        let session = shell.read(cx).session().clone();
        cx.subscribe(&session, move |_, event: &SessionEvent, _| {
            if let SessionEvent::Failed(failure) = event {
                heard.borrow_mut().push(failure.message.clone());
            }
        })
        .detach();
    });
    let ui = Ui {
        handle: handle.into(),
        shell,
        client,
        full,
        folder,
        failures,
    };
    ui.wait(cx, "the project", |window| {
        window.try_find_by_label("Customer").is_some()
    });
    ui
}

/// A window on a project made from the Sports schema.
fn open_sports(cx: &mut TestAppContext, test: &str) -> Ui {
    let folder = folder(test);
    let df = folder.join("sports.df");
    std::fs::write(&df, SP2K).unwrap_or_else(|error| panic!("the schema: {error}"));
    open(cx, folder, &df)
}

impl Ui {
    fn wait(&self, cx: &mut TestAppContext, what: &str, mut ready: impl FnMut(&Window) -> bool) {
        let started = std::time::Instant::now();
        loop {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            let done = cx
                .update_window(self.handle, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window)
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
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
        cx.update_window(self.handle, |_, window, cx| act(window, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    fn call(&self, command: Command) -> Reply {
        self.client
            .call(command.clone())
            .unwrap_or_else(|failure| panic!("{command:?} failed: {failure}"))
    }

    fn label(window: &Window, id: &'static str) -> String {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default()
    }

    fn has_project(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.shell.read(cx).session().read(cx).project.is_some())
    }

    /// Changes a label of the working copy, which the engine then tries to save.
    fn edit(&self) {
        self.call(relabel());
    }

    fn save_fails(&self, cx: &mut TestAppContext) {
        self.full.store(true, Ordering::SeqCst);
        self.edit();
        self.wait(cx, "the red line", |window| {
            window.try_find("save-failed").is_some()
        });
    }

    /// Asks the window to quit, as the menu and the keyboard do.
    fn quit(&self, cx: &mut TestAppContext) {
        self.act(cx, |window, cx| {
            window.click("object-filter", cx);
            let entry = oxabl_schema_app::actions::PALETTE
                .iter()
                .find(|entry| entry.label == "Quit")
                .unwrap_or_else(|| panic!("the palette has Quit"));
            window.dispatch_action((entry.action)(), cx);
        });
    }

    /// Closes the window as the window manager does. The window stays while it asks.
    fn close(&self, cx: &mut TestAppContext) {
        let closed = VisualTestContext::from_window(self.handle, cx).simulate_close();
        assert!(!closed, "the window closed with no question");
    }

    fn asked(&self, cx: &mut TestAppContext, button: &'static str, text: &str) {
        self.wait(cx, "the question", |window| {
            window.try_find(button).is_some()
        });
        self.act(cx, |window, _| {
            let shown: Vec<String> = window
                .elements()
                .into_iter()
                .filter_map(|e| e.label().map(str::to_string))
                .collect();
            assert!(shown.iter().any(|l| l.contains(text)), "{text}: {shown:?}");
        });
    }

    fn keep_open(&self, cx: &mut TestAppContext) {
        self.act(cx, |window, cx| window.close_dialog(cx));
        self.wait(cx, "the question to go", |window| {
            window.try_find("give-up").is_none() && window.try_find("apply-stop").is_none()
        });
        assert!(self.has_project(cx), "the project closed");
    }
}

#[gpui_kit::test]
fn a_failed_save_shows_in_red_with_a_way_out_until_a_save_works(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-red");
    ui.act(cx, |window, _| {
        assert!(window.try_find("save-failed").is_none());
    });
    ui.save_fails(cx);
    ui.act(cx, |window, _| {
        let said = Ui::label(window, "save-failed");
        assert!(
            said.starts_with("Your changes are not saved. The disk is full."),
            "{said}"
        );
        assert!(window.try_find("save-failed-export").is_some());
    });

    let out = ui.folder.join("working-copy.df");
    ui.act(cx, |window, cx| window.click("save-failed-export", cx));
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    let to = out.clone();
    cx.simulate_new_path_selection(move |_| Some(to));
    ui.wait(cx, "the working copy as a file", |_| out.exists());
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    assert!(text.contains("\"Buyer\""), "the edit is in the file");
    ui.act(cx, |window, _| {
        assert!(window.try_find("save-failed").is_some());
    });

    ui.full.store(false, Ordering::SeqCst);
    ui.wait(cx, "the red line to go", |window| {
        window.try_find("save-failed").is_none()
    });
}

#[gpui_kit::test]
fn quit_and_close_ask_when_a_save_failed(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-quit");
    ui.save_fails(cx);
    for way in [Ui::quit, Ui::close] {
        way(&ui, cx);
        ui.asked(cx, "give-up", "Your changes could not be saved.");
        ui.act(cx, |window, _| {
            assert!(window.try_find("apply-stop").is_none());
        });
        ui.keep_open(cx);
    }

    ui.full.store(false, Ordering::SeqCst);
    ui.wait(cx, "the red line to go", |window| {
        window.try_find("save-failed").is_none()
    });
    ui.close(cx);
    ui.wait(cx, "the project to close", |window| {
        window.try_find("start").is_some()
    });
    ui.act(cx, |window, _| {
        assert!(window.try_find("give-up").is_none());
    });
    assert!(!ui.has_project(cx), "the project stayed open");
}

/// Nothing showed the failure before the way out: the first save fails as the project closes.
fn the_first_failure_comes_at_the_exit(
    cx: &mut TestAppContext,
    test: &str,
    way: fn(&Ui, &mut TestAppContext),
) {
    let ui = open_sports(cx, test);
    ui.full.store(true, Ordering::SeqCst);
    ui.edit();
    way(&ui, cx);
    ui.asked(cx, "give-up", "Your changes could not be saved.");
    ui.keep_open(cx);
    ui.full.store(false, Ordering::SeqCst);
    ui.wait(cx, "the red line to go", |window| {
        window.try_find("save-failed").is_none()
    });
    way(&ui, cx);
    ui.wait(cx, "the close", |window| {
        window.try_find("give-up").is_none() && window.try_find("start").is_some()
    });
    assert!(!ui.has_project(cx), "the project stayed open");
}

#[gpui_kit::test]
fn quit_asks_when_the_first_failure_comes_at_the_exit(cx: &mut TestAppContext) {
    the_first_failure_comes_at_the_exit(cx, "ui-saves-exit-quit", Ui::quit);
}

#[gpui_kit::test]
fn close_asks_when_the_first_failure_comes_at_the_exit(cx: &mut TestAppContext) {
    the_first_failure_comes_at_the_exit(cx, "ui-saves-exit-close", Ui::close);
}

#[gpui_kit::test]
fn a_repaired_project_says_so_when_it_opens(cx: &mut TestAppContext) {
    let folder = folder("ui-saves-repaired");
    let project = folder.join("sports.oxs");
    let df = folder.join("sports.df");
    std::fs::write(&df, SP2K).unwrap_or_else(|error| panic!("the schema: {error}"));
    let full: Full = Arc::new(AtomicBool::new(false));
    let made = client_in(&folder, &full);
    let create = Command::CreateProject {
        path: project.to_string_lossy().into_owned(),
        df: Some(df.to_string_lossy().into_owned()),
    };
    let commit = Command::Commit {
        message: "Second".into(),
        tag: None,
    };
    for command in [create, relabel(), commit] {
        made.call(command)
            .unwrap_or_else(|failure| panic!("{failure}"));
    }
    made.call(Command::CloseProject)
        .unwrap_or_else(|failure| panic!("{failure}"));
    let mut bytes = std::fs::read(&project).unwrap_or_default();
    let len = bytes.len();
    bytes[len - 40..].fill(0);
    std::fs::write(&project, bytes).unwrap_or_else(|error| panic!("a torn file: {error}"));

    let ui = open(cx, folder, &project);
    let said = ui.failures.borrow().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("The project file was damaged."),
        "{said:?}"
    );
}

#[gpui_kit::test]
fn a_project_that_an_assistant_opens_and_repairs_says_so_in_the_window(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-repaired-by-assistant");
    let other = ui.folder.join("other.oxs");
    let df = ui.folder.join("sports.df");
    let full: Full = Arc::new(AtomicBool::new(false));
    let made = client_in(&ui.folder, &full);
    let create = Command::CreateProject {
        path: other.to_string_lossy().into_owned(),
        df: Some(df.to_string_lossy().into_owned()),
    };
    let commit = Command::Commit {
        message: "Second".into(),
        tag: None,
    };
    for command in [create, relabel(), commit, Command::CloseProject] {
        made.call(command)
            .unwrap_or_else(|failure| panic!("{failure}"));
    }
    let mut bytes = std::fs::read(&other).unwrap_or_default();
    let len = bytes.len();
    bytes[len - 40..].fill(0);
    std::fs::write(&other, bytes).unwrap_or_else(|error| panic!("a torn file: {error}"));
    assert!(ui.failures.borrow().is_empty());

    ui.call(Command::OpenProject {
        path: other.to_string_lossy().into_owned(),
    });
    let heard = Rc::clone(&ui.failures);
    ui.wait(cx, "the notice", move |_| !heard.borrow().is_empty());
    let said = ui.failures.borrow().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("The project file was damaged."),
        "{said:?}"
    );
}

#[gpui_kit::test]
fn the_diagram_and_the_review_never_replace_the_open_project(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-files");
    let project = ui.folder.join("sports.oxs");
    let before = std::fs::read(&project).unwrap_or_default();
    assert!(!before.is_empty(), "the project is a file");

    ui.act(cx, |window, cx| window.click("go-diagram", cx));
    ui.wait(cx, "the diagram", |window| {
        window.try_find("diagram-svg").is_some()
    });
    ui.act(cx, |window, cx| window.click("diagram-svg", cx));
    answer(cx, &project);
    ui.wait(cx, "the refusal of the diagram", |window| {
        Ui::label(window, "diagram-note").contains("is a project file")
    });
    assert_eq!(std::fs::read(&project).unwrap_or_default(), before);

    ui.call(Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: Vec::new(),
    });
    ui.edit();
    ui.act(cx, |window, cx| window.click("go-changes", cx));
    ui.wait(cx, "the changes", |window| {
        window
            .try_find("changes-save-review")
            .is_some_and(|e| e.disabled() != Some(true))
    });
    ui.act(cx, |window, cx| window.click("changes-save-review", cx));
    answer(cx, &project);
    ui.wait(cx, "the refusal of the review", |window| {
        Ui::label(window, "changes-notice").contains("is a project file")
    });
    assert_eq!(std::fs::read(&project).unwrap_or_default(), before);
}

fn relabel() -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Customer".into()),
                name: "Name".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Buyer".into()),
            },
        }],
    }
}

/// Answers the question where to save, after the actions that asked it ran.
fn answer(cx: &mut TestAppContext, to: &Path) {
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    let to = to.to_path_buf();
    cx.simulate_new_path_selection(move |_| Some(to));
}

#[gpui_kit::test]
fn a_project_that_cannot_be_saved_closes_only_after_the_person_agrees(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-close");
    ui.save_fails(cx);
    ui.act(cx, |window, cx| {
        window.click("find", cx);
        let entry = oxabl_schema_app::actions::PALETTE
            .iter()
            .find(|entry| entry.label == "Close project")
            .unwrap_or_else(|| panic!("the palette has Close project"));
        window.dispatch_action((entry.action)(), cx);
    });
    ui.asked(cx, "give-up", "Your changes could not be saved.");
    ui.keep_open(cx);
    assert!(ui.has_project(cx), "the project closed with no question");

    ui.act(cx, |window, cx| {
        let entry = oxabl_schema_app::actions::PALETTE
            .iter()
            .find(|entry| entry.label == "Close project")
            .unwrap_or_else(|| panic!("the palette has Close project"));
        window.dispatch_action((entry.action)(), cx);
    });
    ui.asked(cx, "give-up", "Your changes could not be saved.");
    ui.act(cx, |window, cx| window.click("give-up", cx));
    ui.wait(cx, "the project to close", |window| {
        window.try_find("start").is_some()
    });
    assert!(!ui.has_project(cx));
}

#[gpui_kit::test]
fn two_quits_in_a_row_ask_once_and_never_agree_for_the_person(cx: &mut TestAppContext) {
    let ui = open_sports(cx, "ui-saves-twice");
    ui.full.store(true, Ordering::SeqCst);
    ui.edit();
    ui.quit(cx);
    ui.quit(cx);
    ui.asked(cx, "give-up", "Your changes could not be saved.");
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    ui.act(cx, |window, _| {
        assert_eq!(window.find_all("give-up").len(), 1, "one question");
    });
    assert!(ui.has_project(cx), "the second quit agreed for the person");
}
