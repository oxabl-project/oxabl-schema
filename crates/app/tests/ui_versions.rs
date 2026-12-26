//! The Changes, Versions and Migration screens, driven through real input
//! events in headless windows.

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, Role, TestAppContext, Window,
    base::Root, px, size,
};
use oxabl_schema_api::{
    Command, Edit, MigrationScript, ObjectKind, ObjectName, Reply, RiskLevel, VersionId, VersionRef,
};
use oxabl_schema_app::screens::Screen;
use oxabl_schema_app::session::{Session, Show};
use oxabl_schema_app::widgets::review;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

struct Ui {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    client: Client,
}

fn open(cx: &mut TestAppContext) -> Ui {
    open_with(cx, &[("/work/sp2k.df", SP2K)], "Customer")
}

/// Opens a window on a project made from the first file, with the other
/// files in the world. Waits for `shown` in the list of tables.
fn open_with(cx: &mut TestAppContext, files: &[(&str, &str)], shown: &str) -> Ui {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    for (path, text) in files {
        world.put(path, text.as_bytes());
    }
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
    options.file = files.first().map(|(path, _)| (*path).into());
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
    };
    let shown = shown.to_string();
    ui.wait(cx, "the project", move |window, _| {
        window.try_find_by_label(&shown).is_some()
    });
    ui
}

impl Ui {
    /// Waits for the engine, which runs on threads of its own in real time.
    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        mut ready: impl FnMut(&mut Window, &mut App) -> bool,
    ) {
        let started = std::time::Instant::now();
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
            assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.handle, |_, window, cx| f(window, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    /// Waits until the window has every answer. The buttons of a plan are off while it loads.
    fn settle(&self, cx: &mut TestAppContext) {
        let session = self.session(cx);
        self.wait(cx, "the answers", move |_, cx| !session.read(cx).is_busy());
    }

    fn session(&self, cx: &mut TestAppContext) -> Entity<Session> {
        cx.update(|cx| self.shell.read(cx).session().clone())
    }

    fn edit(&self, cx: &mut TestAppContext, edits: Vec<Edit>) {
        let session = self.session(cx);
        let before = cx.update(|cx| session.read(cx).project.as_ref().map(|p| p.revision));
        cx.update(|cx| session.update(cx, |s, cx| s.edit(edits, cx)));
        self.wait(cx, "the edit", move |_, cx| {
            session.read(cx).project.as_ref().map(|p| p.revision) != before
        });
    }

    fn commit(&self, cx: &mut TestAppContext, message: &str) {
        let session = self.session(cx);
        let message = message.to_string();
        cx.update(|cx| session.update(cx, |s, cx| s.commit(message, None, cx)));
        self.wait(cx, "the commit", move |_, cx| {
            session
                .read(cx)
                .project
                .as_ref()
                .is_some_and(|p| p.changed_objects == 0)
        });
        self.act(cx, |window, cx| window.clear_notifications(cx));
    }

    fn label_of(window: &Window, id: impl Into<ElementId>) -> String {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default()
    }

    fn click_label(window: &mut Window, label: &str, cx: &mut App) {
        let path = window.find_by_label(label).path().to_vec();
        let id = path
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("an element has an id"));
        window.click(id, cx);
    }

    /// Fails when a control on screen has no name for a screen reader.
    fn check_names(&self, cx: &mut TestAppContext, place: &str) {
        self.act(cx, |window, cx| {
            window.render_frame(cx);
            for element in window.elements() {
                let named = element.label().is_some_and(|l| !l.trim().is_empty());
                let control = matches!(
                    element.role(),
                    Some(
                        Role::Button
                            | Role::CheckBox
                            | Role::ListItem
                            | Role::TreeItem
                            | Role::Row
                            | Role::Tab
                    )
                );
                let id = element.path().last().cloned();
                let projected = id.is_some_and(|id| {
                    window.find_all(id).iter().any(|other| {
                        other.path() == element.path()
                            && other.label().is_some_and(|l| !l.trim().is_empty())
                    })
                });
                assert!(
                    !control || !element.visible() || named || projected,
                    "{place}: {:?} has no name",
                    element.path()
                );
            }
        });
    }

    fn send(&self, command: Command) -> Reply {
        self.client
            .send(command)
            .wait()
            .unwrap_or_else(|failure| panic!("the engine answers: {failure}"))
    }
}

fn table(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Table,
        table: None,
        name: name.into(),
    }
}

fn field(table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some(table.into()),
        name: name.into(),
    }
}

fn change_row(window: &Window, label: &str) -> Option<ElementId> {
    (0..200_u64)
        .map(|at| ElementId::NamedInteger("change".into(), at))
        .find(|id| Ui::label_of(window, id.clone()) == label)
}

#[gpui_kit::test]
fn changes_accepts_a_rename_discards_a_change_and_commits(cx: &mut TestAppContext) {
    let ui = open(cx);
    accept_a_rename(&ui, cx);
    filter_and_copy(&ui, cx);
    browse_a_change(&ui, cx);
    discard_and_commit(&ui, cx);
    let Reply::Changes(changes) = ui.send(Command::Compare {
        from: VersionRef::Version(VersionId(1)),
        to: VersionRef::Version(VersionId(2)),
        renames: Vec::new(),
    }) else {
        panic!("the engine compares");
    };
    let names: Vec<&str> = (changes.objects.iter())
        .map(|o| o.object.name.as_str())
        .collect();
    assert!(names.contains(&"Province"), "{names:?}");
    let customer = changes.objects.iter().find(|o| o.object.name == "Customer");
    let members: Vec<&str> = customer
        .map(|c| c.members.iter().map(|m| m.object.name.as_str()).collect())
        .unwrap_or_default();
    assert_eq!(members, ["Fax"], "{changes:?}");
}

fn accept_a_rename(ui: &Ui, cx: &mut TestAppContext) {
    ui.edit(
        cx,
        vec![
            Edit::Rename {
                object: table("State"),
                new_name: "Province".into(),
            },
            Edit::Unset {
                object: field("Customer", "Name"),
                keyword: "LABEL".into(),
            },
            Edit::Remove {
                object: field("Customer", "Fax"),
            },
        ],
    );
    ui.act(cx, |window, cx| window.click("go-changes", cx));
    let question = "Same table? State → Province Yes";
    ui.wait(cx, "the suggestion", |window, _| {
        window.try_find_by_label(question).is_some()
    });
    ui.act(cx, |window, cx| Ui::click_label(window, question, cx));
    ui.wait(cx, "the rename", |window, _| {
        change_row(window, "State → Province, renamed").is_some()
            && window.try_find_by_label(question).is_none()
    });
    ui.check_names(cx, "Changes");
}

fn filter_and_copy(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| {
        window.click("changes-filter", cx);
        window.input("fax", cx);
    });
    ui.wait(cx, "the filter", |window, _| {
        change_row(window, "Fax, removed").is_some()
            && change_row(window, "Name, changed").is_none()
            && change_row(window, "State → Province, renamed").is_none()
    });
    ui.act(cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.click("changes-review", cx);
    });
    ui.wait(cx, "all rows", |window, _| {
        change_row(window, "Name, changed").is_some()
    });
    let text = cx.read_from_clipboard().and_then(|item| item.text());
    let text = text.unwrap_or_default();
    assert!(
        text.starts_with("## Schema changes: Newest version → Working copy")
            && text.contains("- **Fax** field (removed)")
            && text.contains("- LABEL: `Name` → _none_"),
        "{text}"
    );
    ui.act(cx, |window, cx| window.click("changes-delta", cx));
    ui.wait(cx, "the delta", |window, _| {
        window.try_find_by_label("Copied the .df delta.").is_some()
    });
    let delta = cx.read_from_clipboard().and_then(|item| item.text());
    let delta = delta.unwrap_or_default();
    assert!(
        delta.contains("RENAME TABLE \"State\" TO \"Province\"") && delta.contains("\"Fax\""),
        "{delta}"
    );
}

fn browse_a_change(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| {
        let row = change_row(window, "Customer, changed");
        window.click(row.unwrap_or_else(|| panic!("Customer is in the tree")), cx);
    });
    ui.wait(cx, "the attributes", |window, _| {
        window.try_find("change-fields").is_some()
            && Ui::label_of(window, ElementId::NamedInteger("attribute".into(), 0))
                == "LABEL: Name → none"
    });
    ui.act(cx, |window, cx| Ui::click_label(window, "Text", cx));
    ui.wait(cx, "the text", |window, _| {
        window.try_find("change-text").is_some()
    });
    ui.act(cx, |window, cx| window.press("f8", cx));
    ui.wait(cx, "the next change", |window, _| {
        Ui::label_of(window, "change-title") == "field Fax"
    });
    ui.act(cx, |window, cx| window.press("shift-f8", cx));
    ui.wait(cx, "the previous change", |window, _| {
        Ui::label_of(window, "change-title") == "table Customer"
    });
    ui.check_names(cx, "The text of a change");
}

fn discard_and_commit(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| {
        let row = change_row(window, "Name, changed");
        window.click(row.unwrap_or_else(|| panic!("Name is in the tree")), cx);
    });
    ui.wait(cx, "the field", |window, _| {
        Ui::label_of(window, "change-title") == "field Name"
    });
    ui.act(cx, |window, cx| window.click("change-discard", cx));
    ui.wait(cx, "the discard", |window, _| {
        change_row(window, "Name, changed").is_none()
            && change_row(window, "Fax, removed").is_some()
            && change_row(window, "State → Province, renamed").is_some()
    });

    ui.act(cx, |window, cx| window.click("commit", cx));
    ui.wait(cx, "the commit dialog", |window, _| {
        window.try_find("commit-message").is_some()
    });
    ui.act(cx, |window, cx| {
        window.click("commit-message", cx);
        window.input("Rename State", cx);
        window.click("commit-ok", cx);
    });
    let session = ui.session(cx);
    ui.wait(cx, "the empty list", move |window, cx| {
        let clean = (session.read(cx).project.as_ref()).is_some_and(|p| p.changed_objects == 0);
        clean && change_row(window, "State → Province, renamed").is_none()
    });
    let Reply::Versions(versions) = ui.send(Command::Versions) else {
        panic!("the engine lists versions");
    };
    assert_eq!(versions.len(), 2);
}

fn version_label(window: &Window, at: u64) -> String {
    Ui::label_of(window, ElementId::NamedInteger("version".into(), at))
}

#[gpui_kit::test]
fn versions_tags_compares_and_restores(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![Edit::Remove {
            object: field("Customer", "Fax"),
        }],
    );
    ui.commit(cx, "Drop the comments");
    ui.act(cx, |window, cx| window.click("go-versions", cx));
    ui.wait(cx, "the timeline", |window, _| {
        version_label(window, 0).starts_with("Version 2, Drop the comments")
            && version_label(window, 1).starts_with("Version 1,")
            && window.try_find("store-stats").is_some()
    });

    ui.act(cx, |window, cx| window.click("version-tag", cx));
    ui.wait(cx, "the tag dialog", |window, _| {
        window.try_find("tag-input").is_some()
    });
    ui.act(cx, |window, cx| {
        window.click("tag-input", cx);
        window.input("release-1", cx);
        window.click("tag-ok", cx);
    });
    ui.wait(cx, "the tag", |window, _| {
        version_label(window, 0).ends_with("tags release-1")
    });
    ui.check_names(cx, "Versions");

    ui.act(cx, |window, cx| window.click("version-compare", cx));
    let shell = ui.shell.clone();
    ui.wait(cx, "the comparison", move |window, cx| {
        shell.read(cx).screen() == Screen::Changes
            && change_row(window, "Customer, changed").is_some()
            && change_row(window, "Fax, removed").is_some()
    });

    ui.act(cx, |window, cx| {
        window.click("go-versions", cx);
        window.click(ElementId::NamedInteger("version".into(), 1), cx);
        window.click("version-restore", cx);
    });
    ui.wait(cx, "the restore dialog", |window, _| {
        window.try_find("restore-ok").is_some()
    });
    ui.act(cx, |window, cx| window.click("restore-ok", cx));
    let session = ui.session(cx);
    ui.wait(cx, "the restore", move |_, cx| {
        session
            .read(cx)
            .project
            .as_ref()
            .is_some_and(|p| p.changed_objects == 1)
    });
}

#[gpui_kit::test]
fn migration_shows_risks_saves_an_edited_script_and_reports_a_test_run(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![Edit::Remove {
            object: field("Customer", "Fax"),
        }],
    );
    ui.commit(cx, "Drop the comments");
    ui.act(cx, |window, cx| {
        window.click("go-versions", cx);
    });
    ui.wait(cx, "the timeline", |window, _| {
        version_label(window, 0).starts_with("Version 2")
    });
    ui.act(cx, |window, cx| window.click("version-migration", cx));
    ui.wait(cx, "the plan", |window, _| {
        window.try_find("migration-risks").is_some()
            && window
                .try_find(ElementId::NamedInteger("step".into(), 0))
                .is_some()
    });
    let Reply::Migration(migration) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        migration
            .risks
            .iter()
            .any(|r| r.level == RiskLevel::DataLoss),
        "{:?}",
        migration.risks
    );
    let script = migration.scripts.first().map(|s| s.name.clone());
    let script = script.unwrap_or_else(|| panic!("a dropped field gets an export script"));
    ui.check_names(cx, "Migration");
    edit_and_save(&ui, cx, &script);
    run_and_ask(&ui, cx);
}

/// Types into the script until its step says Edited, and saves nothing.
fn step_of(ui: &Ui, cx: &mut TestAppContext, script: &str) -> u64 {
    (0..64_u64)
        .find(|at| {
            let label = cx
                .update_window(ui.handle, |_, window, _| {
                    Ui::label_of(window, ElementId::NamedInteger("step".into(), *at))
                })
                .unwrap_or_default();
            label.contains(script)
        })
        .unwrap_or_else(|| panic!("the script is a step"))
}

fn edit_script(ui: &Ui, cx: &mut TestAppContext, script: &str) {
    let at = step_of(ui, cx, script);
    ui.act(cx, |window, cx| {
        window.click(ElementId::NamedInteger("step".into(), at), cx);
        window.press("enter", cx);
        window.input("/* checked */\n", cx);
    });
    ui.wait(cx, "the edit", move |window, _| {
        Ui::label_of(window, ElementId::NamedInteger("step".into(), at)).ends_with("Edited")
    });
}

fn edit_and_save(ui: &Ui, cx: &mut TestAppContext, script: &str) {
    edit_script(ui, cx, script);
    ui.act(cx, |window, cx| window.click("migration-save", cx));
    ui.wait(cx, "the save", |window, _| {
        window.try_find_by_label("Saved with version 2.").is_some()
    });
    let Reply::Migration(saved) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    let edited = saved.scripts.iter().find(|s| s.name == script);
    assert!(
        edited.is_some_and(|s| !s.generated && s.abl.contains("/* checked */")),
        "{edited:?}"
    );
}

fn run_and_ask(ui: &Ui, cx: &mut TestAppContext) {
    ui.settle(cx);
    ui.act(cx, |window, cx| window.click("migration-simulate", cx));
    ui.wait(cx, "the test run", |window, _| {
        Ui::label_of(window, "run-refused") == "Connect to a database first."
    });

    ui.settle(cx);
    ui.act(cx, |window, cx| window.click("migration-ask", cx));
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        copied
            .as_deref()
            .is_some_and(|text| text.contains("plan_migration") && text.contains("\"2\"")),
        "{copied:?}"
    );
}

#[gpui_kit::test]
fn a_review_page_is_self_contained_and_follows_the_theme(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![
            Edit::Set {
                object: field("Customer", "Name"),
                attribute: oxabl_schema_api::AttributeEdit {
                    keyword: "LABEL".into(),
                    value: Some("<b>Name</b> & \"co\"".into()),
                },
            },
            Edit::Remove {
                object: field("Customer", "Fax"),
            },
        ],
    );
    let Reply::Changes(changes) = ui.send(Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: Vec::new(),
    }) else {
        panic!("the engine compares");
    };
    let page = review::html(&changes, "Newest version", "Working copy");
    let lower = page.to_lowercase();
    for refused in [
        "<script", "http:", "https:", "src=", "href=", "@import", "url(",
    ] {
        assert!(!lower.contains(refused), "the page holds {refused}");
    }
    assert!(page.contains("prefers-color-scheme:dark"));
    assert!(
        page.contains("&lt;b&gt;Name&lt;/b&gt; &amp; &quot;co&quot;"),
        "{page}"
    );
    assert!(!page.contains("<b>Name</b>"));
    assert!(page.contains(">D</span> Fax"), "{page}");
    let text = review::markdown(&changes, "Newest version", "Working copy");
    assert!(text.contains("- **Fax** field (removed)"), "{text}");
}

fn history_label(window: &Window, at: u64) -> String {
    Ui::label_of(window, ElementId::NamedInteger("history".into(), at))
}

#[gpui_kit::test]
fn the_history_of_a_changed_field_lists_its_versions(cx: &mut TestAppContext) {
    let ui = open(cx);
    let label = |text: &str| Edit::Set {
        object: field("Customer", "Name"),
        attribute: oxabl_schema_api::AttributeEdit {
            keyword: "LABEL".into(),
            value: Some(text.into()),
        },
    };
    ui.edit(cx, vec![label("Who")]);
    ui.commit(cx, "Name the label");
    ui.edit(cx, vec![label("Client")]);
    ui.act(cx, |window, cx| window.click("go-changes", cx));
    ui.wait(cx, "the change", |window, _| {
        change_row(window, "Name, changed").is_some()
    });
    ui.act(cx, |window, cx| {
        let row = change_row(window, "Name, changed");
        window.click(row.unwrap_or_else(|| panic!("Name is in the tree")), cx);
    });
    ui.wait(cx, "the field", |window, _| {
        Ui::label_of(window, "change-title") == "field Name"
    });
    ui.act(cx, |window, cx| Ui::click_label(window, "History", cx));
    ui.wait(cx, "the history", |window, _| {
        history_label(window, 0) == "Version 2, changed, 1 attribute changed, Name the label"
            && history_label(window, 1).starts_with("Version 1, added, Added")
            && history_label(window, 2).is_empty()
    });
    ui.check_names(cx, "History");
}

#[gpui_kit::test]
fn the_schema_screen_shows_the_history_of_a_table(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![Edit::Remove {
            object: field("Customer", "Fax"),
        }],
    );
    ui.commit(cx, "Drop the fax");
    ui.act(cx, |window, cx| Ui::click_label(window, "Customer", cx));
    ui.wait(cx, "the table", |window, _| {
        window.try_find("table-name").is_some()
    });
    ui.act(cx, |window, cx| Ui::click_label(window, "History", cx));
    ui.wait(cx, "the history", |window, _| {
        history_label(window, 0) == "Version 2, changed, 1 field or index changed, Drop the fax"
            && history_label(window, 1).starts_with("Version 1, added, Added")
    });
    ui.check_names(cx, "The history of a table");
}

const LOB_FROM: &str = include_str!("../../migrate/tests/cases/lob-area.from.df");

/// A version that adds a unique index, moves a table and the LOB field of
/// another to the area Notes.
fn every_kind_of_step() -> String {
    LOB_FROM
        .replace("LOB-AREA \"Data\"", "LOB-AREA \"Notes\"")
        .replace(
            "ADD TABLE \"Note\"\n  AREA \"Data\"",
            "ADD INDEX \"Code\" ON \"Item\"\n  AREA \"Index\"\n  UNIQUE\n  INDEX-FIELD \"Code\" ASCENDING\n\n\
             ADD TABLE \"Note\"\n  AREA \"Notes\"",
        )
}

fn step_label(window: &Window, at: u64) -> String {
    Ui::label_of(window, ElementId::NamedInteger("step".into(), at))
}

#[gpui_kit::test]
fn the_migration_screen_shows_the_steps_of_the_engine_in_their_order(cx: &mut TestAppContext) {
    use oxabl_schema_api::StepAction as A;
    let to = every_kind_of_step();
    let files = [("/work/from.df", LOB_FROM), ("/work/to.df", to.as_str())];
    let ui = open_with(cx, &files, "Item");
    ui.send(Command::ImportDf {
        path: "/work/to.df".into(),
        mode: oxabl_schema_api::ImportMode::Ask,
    });
    ui.commit(cx, "Index, move and LOB");
    let Reply::Migration(migration) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    let kinds = |f: fn(&A) -> bool| migration.steps.iter().filter(|s| f(&s.action)).count();
    assert_eq!(
        kinds(|a| matches!(a, A::ActivateIndex { .. })),
        1,
        "{:?}",
        migration.steps
    );
    assert_eq!(
        kinds(|a| matches!(a, A::Move { .. })),
        1,
        "{:?}",
        migration.steps
    );
    assert_eq!(
        kinds(|a| matches!(a, A::ForPerson { .. })),
        1,
        "{:?}",
        migration.steps
    );
    let session = ui.session(cx);
    cx.update(|cx| {
        session.update(cx, |s, cx| {
            s.show(oxabl_schema_app::session::Show::Migration(VersionId(2)), cx)
        })
    });
    let expected: Vec<String> = migration.steps.iter().map(|s| s.name.clone()).collect();
    ui.wait(cx, "the steps", move |window, _| {
        let all = (0..expected.len()).all(|at| {
            step_label(window, at as u64).starts_with(&format!(
                "Step {}: {},",
                at + 1,
                expected[at]
            ))
        });
        all && step_label(window, expected.len() as u64).is_empty()
    });
    person_step(&ui, cx, &migration);
}

/// The step for the person shows its text, copies it, and offers no
/// "I did it" without a connection to apply with.
fn person_step(ui: &Ui, cx: &mut TestAppContext, migration: &oxabl_schema_api::Migration) {
    use oxabl_schema_api::StepAction as A;
    let at = (migration.steps.iter())
        .position(|s| matches!(s.action, A::ForPerson { .. }))
        .unwrap_or_else(|| panic!("a step for the person"));
    let Some(A::ForPerson { text }) = migration.steps.get(at).map(|s| s.action.clone()) else {
        panic!("a step for the person");
    };
    let row = ElementId::NamedInteger("step".into(), at as u64);
    ui.act(cx, |window, cx| window.click(row, cx));
    let wanted = text.clone();
    ui.wait(cx, "the text for the person", move |window, _| {
        Ui::label_of(window, "step-todo") == wanted
    });
    ui.act(cx, |window, cx| {
        assert!(step_label(window, at as u64).ends_with("For you"));
        assert!(window.try_find("step-done-by-me").is_none());
        window.click("step-copy", cx);
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(text.as_str()));
    ui.check_names(cx, "A step for the person");
    let build = (migration.steps.iter())
        .position(|s| matches!(s.action, A::ActivateIndex { .. }))
        .unwrap_or_else(|| panic!("an index build"));
    let row = ElementId::NamedInteger("step".into(), build as u64);
    ui.act(cx, |window, cx| window.click(row, cx));
    ui.wait(cx, "the index build", |window, _| {
        Ui::label_of(window, "step-explain").starts_with("Builds index Code of Item.")
    });
}

#[gpui_kit::test]
fn a_failed_comparison_says_why_in_a_sentence_and_offers_to_retry(cx: &mut TestAppContext) {
    let ui = open(cx);
    let session = ui.session(cx);
    cx.update(|cx| {
        session.update(cx, |s, cx| {
            s.show(
                oxabl_schema_app::session::Show::Compare {
                    from: VersionRef::Database,
                    to: VersionRef::Draft,
                },
                cx,
            )
        })
    });
    ui.wait(cx, "the failure", |window, _| {
        window.try_find("changes-retry").is_some()
    });
    ui.act(cx, |window, cx| {
        let said = Ui::label_of(window, "changes-failed");
        assert!(!said.is_empty() && !said.contains('\n'), "{said:?}");
        window.click("changes-retry", cx);
    });
    ui.wait(cx, "the failure again", |window, _| {
        window.try_find("changes-retry").is_some()
    });
}

/// A project whose version 2 drops a field, with the Migration screen on it.
fn on_the_migration_of_version_2(cx: &mut TestAppContext) -> (Ui, String) {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![Edit::Remove {
            object: field("Customer", "Fax"),
        }],
    );
    ui.commit(cx, "Drop the comments");
    ui.act(cx, |window, cx| window.click("go-versions", cx));
    ui.wait(cx, "the timeline", |window, _| {
        version_label(window, 0).starts_with("Version 2")
    });
    ui.act(cx, |window, cx| window.click("version-migration", cx));
    ui.wait(cx, "the plan", |window, _| {
        window
            .try_find(ElementId::NamedInteger("step".into(), 0))
            .is_some()
    });
    let Reply::Migration(migration) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    let script = migration.scripts.first().map(|s| s.name.clone());
    let script = script.unwrap_or_else(|| panic!("a dropped field gets an export script"));
    (ui, script)
}

fn ask_to_leave(ui: &Ui, cx: &mut TestAppContext, how: impl FnOnce(&Ui, &mut TestAppContext)) {
    how(ui, cx);
    ui.wait(cx, "the question of the scripts", |window, _| {
        window.try_find("scripts-leave").is_some()
            && Ui::label_of(window, "scripts-unsaved-text").contains("not saved")
    });
}

fn keep_open(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| window.close_dialog(cx));
    ui.wait(cx, "the question to go", |window, _| {
        window.try_find("scripts-leave").is_none()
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
    let closed = gpui_kit::VisualTestContext::from_window(ui.handle, cx).simulate_close();
    assert!(!closed, "the window closed with scripts not saved");
}

fn close_project(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| {
        window.click("find", cx);
        window.dispatch_action(Box::new(oxabl_schema_app::actions::CloseProject), cx);
    });
}

fn open_another(ui: &Ui, cx: &mut TestAppContext) {
    let shell = ui.shell.clone();
    ui.act(cx, move |window, cx| {
        let path = std::path::Path::new("/work/other.oxs");
        shell.update(cx, |shell, cx| shell.open_path(path, window, cx));
    });
}

fn visible(window: &Window, label: &str) -> Option<ElementId> {
    window
        .elements()
        .into_iter()
        .find(|e| e.visible() && e.label() == Some(label))
        .and_then(|e| e.path().last().cloned())
}

fn pick_another_from(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| window.click("migration-from", cx));
    ui.wait(cx, "the versions to pick", |window, _| {
        visible(window, "Empty").is_some()
    });
    ui.act(cx, |window, cx| {
        if let Some(id) = visible(window, "Empty") {
            window.click(id, cx);
        }
    });
}

fn show_version_1(ui: &Ui, cx: &mut TestAppContext) {
    let session = ui.session(cx);
    cx.update(|cx| {
        session.update(cx, |s, cx| s.show(Show::Migration(VersionId(1)), cx));
    });
}

#[gpui_kit::test]
fn scripts_that_are_not_saved_are_asked_about_before_they_are_lost(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    edit_script(&ui, cx, &script);

    for way in [
        quit,
        close,
        show_version_1,
        close_project,
        open_another,
        pick_another_from,
    ] {
        ask_to_leave(&ui, cx, way);
        keep_open(&ui, cx);
    }
    let Reply::Migration(kept) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        kept.scripts
            .iter()
            .all(|s| !s.abl.contains("/* checked */")),
        "nothing was saved"
    );

    ask_to_leave(&ui, cx, show_version_1);
    ui.act(cx, |window, cx| window.click("scripts-save", cx));
    ui.wait(cx, "the other version", |window, _| {
        window.try_find("scripts-leave").is_none()
            && window.try_find_by_label("To: Version 1").is_some()
    });
    let Reply::Migration(saved) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        saved
            .scripts
            .iter()
            .any(|s| s.abl.contains("/* checked */")),
        "Save keeps the script with its version"
    );
}

#[gpui_kit::test]
fn close_project_with_scripts_not_saved_leaves_them_when_asked(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    edit_script(&ui, cx, &script);
    ask_to_leave(&ui, cx, close_project);
    ui.act(cx, |window, cx| window.click("scripts-leave", cx));
    ui.wait(cx, "the close", |window, _| {
        window.try_find("start").is_some()
    });
    ui.send(Command::OpenProject {
        path: "/work/sp2k.oxs".into(),
    });
    let Reply::Migration(left) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        left.scripts
            .iter()
            .all(|s| !s.abl.contains("/* checked */"))
    );
}

#[gpui_kit::test]
fn another_project_that_an_assistant_opens_never_gets_the_edited_scripts(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    edit_script(&ui, cx, &script);
    ui.send(Command::CreateProject {
        path: "/work/other.oxs".into(),
        df: Some("/work/sp2k.df".into()),
    });
    ui.wait(cx, "the notice", |window, _| {
        Ui::label_of(window, "migration-notice").contains("were not saved")
    });
    quit(&ui, cx);
    ui.wait(cx, "the quit with no question", |window, _| {
        window.try_find("start").is_some()
    });
    assert!(cx.update(|cx| ui.shell.read(cx).session().read(cx).project.is_none()));
    ui.send(Command::OpenProject {
        path: "/work/sp2k.oxs".into(),
    });
    let Reply::Migration(left) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        left.scripts
            .iter()
            .all(|s| !s.abl.contains("/* checked */"))
    );
}

#[gpui_kit::test]
fn quit_with_scripts_not_saved_saves_them_when_asked(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    edit_script(&ui, cx, &script);
    ask_to_leave(&ui, cx, quit);
    ui.act(cx, |window, cx| window.click("scripts-save", cx));
    ui.wait(cx, "the quit", |window, _| {
        window.try_find("start").is_some()
    });
    ui.send(Command::OpenProject {
        path: "/work/sp2k.oxs".into(),
    });
    let Reply::Migration(saved) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    assert!(
        saved
            .scripts
            .iter()
            .any(|s| s.abl.contains("/* checked */"))
    );
}

#[gpui_kit::test]
fn a_close_by_an_assistant_during_a_command_of_the_window_is_shown(cx: &mut TestAppContext) {
    let ui = open(cx);
    let session = ui.session(cx);
    cx.update(|cx| {
        session.update(cx, |s, cx| {
            s.try_send(Command::Project, cx, |_, _, _| {});
            ui.send(Command::CloseProject);
            s.poll_events(cx);
        });
    });
    ui.wait(cx, "the start page", |window, _| {
        window.try_find("start").is_some()
    });
}

/// Types into the script in view before any answer of the engine reaches the window.
fn type_at_once(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    cx.update_window(ui.handle, |_, window, cx| window.input(text, cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
}

fn stored_scripts(ui: &Ui) -> Vec<MigrationScript> {
    let Reply::Migration(migration) = ui.send(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("the engine gives the migration");
    };
    migration.scripts
}

#[gpui_kit::test]
fn what_is_typed_while_a_new_plan_is_on_its_way_stays(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    let at = step_of(&ui, cx, &script);
    ui.act(cx, |window, cx| {
        window.click(ElementId::NamedInteger("step".into(), at), cx);
        window.press("enter", cx);
    });
    let mut scripts = stored_scripts(&ui);
    for script in &mut scripts {
        script.abl.push_str("/* by the assistant */\n");
        script.generated = false;
    }
    ui.send(Command::SaveMigration {
        version: VersionId(2),
        scripts: Some(scripts),
        renames: Some(Vec::new()),
    });
    let session = ui.session(cx);
    cx.update(|cx| {
        session.update(cx, |s, cx| s.show(Show::Migration(VersionId(2)), cx));
    });
    type_at_once(&ui, cx, "/* checked */\n");
    cx.run_until_parked();
    ask_to_leave(&ui, cx, show_version_1);
    ui.act(cx, |window, cx| window.click("scripts-save", cx));
    ui.wait(cx, "the other version", |window, _| {
        window.try_find_by_label("To: Version 1").is_some()
    });
    let kept = |s: &MigrationScript| s.name == script && s.abl.contains("/* checked */");
    assert!(stored_scripts(&ui).iter().any(kept));
}

#[gpui_kit::test]
fn what_is_typed_while_a_save_runs_is_still_not_saved(cx: &mut TestAppContext) {
    let (ui, script) = on_the_migration_of_version_2(cx);
    edit_script(&ui, cx, &script);
    let at = step_of(&ui, cx, &script);
    cx.update_window(ui.handle, |_, window, cx| {
        window.click("migration-save", cx);
        window.click(ElementId::NamedInteger("step".into(), at), cx);
        window.press("enter", cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    type_at_once(&ui, cx, "/* later */\n");
    cx.run_until_parked();
    ask_to_leave(&ui, cx, show_version_1);
    ui.act(cx, |window, cx| window.click("scripts-save", cx));
    ui.wait(cx, "the other version", |window, _| {
        window.try_find_by_label("To: Version 1").is_some()
    });
    let kept = |s: &MigrationScript| s.name == script && s.abl.contains("/* later */");
    assert!(stored_scripts(&ui).iter().any(kept));
}

/// Opens `/work/sp2k.df` again after its project was closed, and answers the question with `button`.
fn open_the_df_again(cx: &mut TestAppContext, button: &'static str) -> Ui {
    let ui = open(cx);
    ui.edit(
        cx,
        vec![Edit::Remove {
            object: field("Customer", "Fax"),
        }],
    );
    ui.commit(cx, "Drop the fax");
    close_project(&ui, cx);
    ui.wait(cx, "the start page", |window, _| {
        window.try_find("start").is_some()
    });
    let shell = ui.shell.clone();
    ui.act(cx, move |window, cx| {
        let path = std::path::Path::new("/work/sp2k.df");
        shell.update(cx, |shell, cx| shell.open_path(path, window, cx));
    });
    ui.wait(cx, "the question", |window, _| {
        Ui::label_of(window, "existing-text") == "Load sp2k.df into its working copy?"
    });
    ui.act(cx, |window, cx| window.click(button, cx));
    ui.wait(cx, "the project", |window, _| {
        window.try_find("existing-text").is_none()
            && window.try_find_by_label("Department").is_some()
    });
    ui.settle(cx);
    ui
}

fn changed_objects(ui: &Ui, cx: &mut TestAppContext) -> u32 {
    let session = ui.session(cx);
    cx.update(|cx| {
        let project = session.read(cx).project.clone();
        project.map_or(0, |p| p.changed_objects)
    })
}

#[gpui_kit::test]
fn a_df_file_opened_again_goes_into_the_project_that_it_made(cx: &mut TestAppContext) {
    let ui = open_the_df_again(cx, "existing-load");
    assert_eq!(changed_objects(&ui, cx), 1, "the file has the fax still");
}

#[gpui_kit::test]
fn a_df_file_opened_again_can_only_open_its_project(cx: &mut TestAppContext) {
    let ui = open_the_df_again(cx, "existing-open");
    assert_eq!(changed_objects(&ui, cx), 0);
}

const ONE_TABLE: &str = "ADD TABLE \"Lonely\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Id\" OF \"Lonely\" AS integer\n  FORMAT \">>9\"\n  INITIAL 0\n\n";

fn table_count(ui: &Ui, cx: &mut TestAppContext) -> u32 {
    let session = ui.session(cx);
    cx.update(|cx| {
        session
            .read(cx)
            .project
            .as_ref()
            .map_or(0, |p| p.table_count)
    })
}

/// Opens a file with one table on a window whose project has many, and answers the question with
/// `button`. Gives the number of tables of the project before and after.
fn import_a_small_file(cx: &mut TestAppContext, button: &'static str) -> (u32, u32) {
    let files = [("/work/sp2k.df", SP2K), ("/work/one.df", ONE_TABLE)];
    let ui = open_with(cx, &files, "Customer");
    let before = table_count(&ui, cx);
    let shell = ui.shell.clone();
    ui.act(cx, move |window, cx| {
        let path = std::path::Path::new("/work/one.df");
        shell.update(cx, |shell, cx| shell.open_path(path, window, cx));
    });
    ui.wait(cx, "the question", |window, _| {
        Ui::label_of(window, "import-text").contains("would remove")
    });
    assert_eq!(
        table_count(&ui, cx),
        before,
        "nothing changed before the answer"
    );
    ui.act(cx, |window, cx| window.click(button, cx));
    ui.wait(cx, "the dialog to close", |window, _| {
        window.try_find("import-text").is_none()
    });
    ui.settle(cx);
    (before, table_count(&ui, cx))
}

#[gpui_kit::test]
fn a_df_file_that_would_remove_tables_can_be_added(cx: &mut TestAppContext) {
    let (before, after) = import_a_small_file(cx, "import-add");
    assert_eq!(after, before + 1);
}

#[gpui_kit::test]
fn a_df_file_that_would_remove_tables_can_replace_them(cx: &mut TestAppContext) {
    let (before, after) = import_a_small_file(cx, "import-replace");
    assert!(before > 20);
    assert_eq!(after, 1);
}
