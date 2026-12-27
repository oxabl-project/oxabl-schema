//! Keys and buttons change only the object that the person sees, in headless windows.

use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, TestAppContext, Window, base::Root,
    px, size,
};
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName};
use oxabl_schema_app::screens::Screen;
use oxabl_schema_app::screens::schema::draft::{DRAFTS_MAX, Typed};
use oxabl_schema_app::session::{Session, SessionEvent};
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

struct Ui {
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    session: Entity<Session>,
}

fn open(cx: &mut TestAppContext) -> Ui {
    open_sized(cx, 1440., 900., 100)
}

fn open_sized(cx: &mut TestAppContext, width: f32, height: f32, scale: u16) -> Ui {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
    options.file = Some("/work/sp2k.df".into());
    let mut shell = None;
    let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap_or_else(|| panic!("the window ran its builder"));
    let session = cx.update(|cx| shell.read(cx).session().clone());
    cx.update(|cx| {
        oxabl_schema_app::theme::apply(oxabl_schema_app::theme::Appearance::Light, scale, None, cx)
    });
    Ui {
        handle: handle.into(),
        shell,
        session,
    }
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
            assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.handle, |_, window, cx| f(window, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    /// Lets the engine answer what was sent before.
    fn settle(&self, cx: &mut TestAppContext) {
        let session = self.session.clone();
        self.wait(cx, "the engine to be idle", move |_, cx| {
            !session.read(cx).is_busy()
        });
    }

    fn fields(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let session = self.session.read(cx);
            let table = session.table.as_ref();
            table.map_or_else(Vec::new, |t| {
                t.fields.iter().map(|f| f.name.clone()).collect()
            })
        })
    }

    fn tables(&self, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| {
            let summary = self.session.read(cx).summary.clone();
            summary.map_or(0, |s| s.tables.len())
        })
    }

    fn has_table(&self, cx: &mut TestAppContext, name: &str) -> bool {
        let client = cx.update(|cx| self.session.read(cx).client().clone());
        let table = Command::Table {
            version: oxabl_schema_api::VersionRef::Draft,
            name: name.into(),
        };
        client.call(table).is_ok()
    }

    fn screen(&self, cx: &mut TestAppContext) -> Screen {
        cx.update(|cx| self.shell.read(cx).screen())
    }

    fn call(&self, cx: &mut TestAppContext, command: Command) {
        let client = cx.update(|cx| self.session.read(cx).client().clone());
        client
            .call(command.clone())
            .unwrap_or_else(|failure| panic!("{command:?}: {failure}"));
    }

    fn open_customer(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the project", |window, _| {
            window.try_find_by_label("Customer").is_some()
        });
        self.act(cx, |window, cx| {
            let path = window.find_by_label("Customer").path().to_vec();
            let id = path.last().cloned().unwrap_or_else(|| panic!("an id"));
            window.click(id, cx);
        });
        let session = self.session.clone();
        self.wait(cx, "the table", move |_, cx| {
            session.read(cx).table.is_some()
        });
    }

    fn go(&self, cx: &mut TestAppContext, screen: &str) {
        self.act(cx, |window, cx| window.click(format!("go-{screen}"), cx));
        self.settle(cx);
    }
}

fn field(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: name.into(),
    }
}

fn label(name: &str, text: &str) -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: field(name),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(text.into()),
            },
        }],
    }
}

fn commit(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    ui.call(cx, label("Country", text));
    ui.call(
        cx,
        Command::Commit {
            message: text.into(),
            tag: None,
        },
    );
    ui.settle(cx);
}

fn focus_and_press(ui: &Ui, cx: &mut TestAppContext, id: &'static str, key: &'static str) {
    ui.act(cx, |window, cx| {
        window.click(id, cx);
        window.press(key, cx);
    });
    ui.settle(cx);
}

#[gpui_kit::test]
fn delete_in_the_lists_of_other_screens_removes_nothing(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    commit(&ui, cx, "One");
    commit(&ui, cx, "Two");
    ui.call(cx, label("Country", "Three"));
    ui.settle(cx);
    let fields = ui.fields(cx);
    let tables = ui.tables(cx);
    for (screen, list, place) in [
        ("versions", "versions-timeline", Screen::Versions),
        ("changes", "changes-tree", Screen::Changes),
        ("migration", "migration-steps", Screen::Migration),
    ] {
        ui.go(cx, screen);
        ui.wait(cx, list, |window, _| window.try_find(list).is_some());
        for key in ["delete", "ctrl-v", "alt-up", "alt-down", "ctrl-a", "ctrl-d"] {
            focus_and_press(&ui, cx, list, key);
        }
        assert_eq!(ui.screen(cx), place, "{screen} stays in view");
        assert_eq!(ui.fields(cx), fields, "{screen} keeps the fields");
        assert_eq!(ui.tables(cx), tables, "{screen} keeps the tables");
        assert!(ui.has_table(cx, "Customer"), "{screen} keeps Customer");
    }
}

#[gpui_kit::test]
fn the_keys_that_change_the_schema_work_only_on_the_schema_screen(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    let tables = ui.tables(cx);
    ui.act(cx, |window, cx| window.press("ctrl-k", cx));
    ui.wait(cx, "the palette", |window, _| {
        window.try_find("palette").is_some()
    });
    ui.act(cx, |window, cx| {
        window.press("ctrl-d", cx);
        window.press("ctrl-shift-t", cx);
    });
    ui.settle(cx);
    assert_eq!(ui.tables(cx), tables, "nothing behind the palette changed");
    ui.act(cx, |window, cx| window.press("escape", cx));
    ui.go(cx, "diagram");
    ui.act(cx, |window, cx| {
        window.press("ctrl-d", cx);
        window.press("ctrl-shift-t", cx);
    });
    ui.settle(cx);
    assert_eq!(ui.tables(cx), tables, "nothing changed from the diagram");
    assert_eq!(ui.screen(cx), Screen::Diagram);
    ui.go(cx, "schema");
    ui.act(cx, |window, cx| window.press("ctrl-d", cx));
    ui.wait(cx, "the copy", |_, _| true);
    let session = ui.session.clone();
    let before = tables;
    ui.wait(cx, "one more table", move |_, cx| {
        let summary = session.read(cx).summary.clone();
        summary.is_some_and(|s| s.tables.len() == before + 1)
    });
}

#[gpui_kit::test]
fn the_buttons_of_a_table_name_it_and_remove_that_table(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.settle(cx);
    ui.act(cx, |window, cx| {
        let label = window.find("table-remove").label().map(str::to_string);
        assert_eq!(label.as_deref(), Some("Remove table Customer"));
        let label = window.find("table-rename").label().map(str::to_string);
        assert_eq!(label.as_deref(), Some("Rename table Customer"));
        window.click("table-remove", cx);
    });
    ui.settle(cx);
    assert!(!ui.has_table(cx, "Customer"), "Customer is gone");
}

#[gpui_kit::test]
fn remove_selected_from_the_palette_acts_on_the_focus_not_on_a_hidden_row(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.act(cx, |window, cx| {
        let path = window.find_by_label("Triggers").path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
        window.press("ctrl-k", cx);
    });
    ui.wait(cx, "the palette", |window, _| {
        window.try_find("palette").is_some()
    });
    ui.act(cx, |window, cx| {
        window.input("Remove selected", cx);
        window.press("enter", cx);
    });
    ui.settle(cx);
    assert!(ui.has_table(cx, "Customer"));
    assert!(!ui.fields(cx).is_empty());
}

#[gpui_kit::test]
fn a_cursor_stays_on_its_field_when_another_field_goes(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.settle(cx);
    let fields = ui.fields(cx);
    assert!(fields.iter().any(|f| f == "Address2"));
    ui.act(cx, |window, cx| {
        let path = window.find_by_label("Name Address2").path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
    });
    ui.call(
        cx,
        Command::Edit {
            edits: vec![Edit::Remove {
                object: field("Address"),
            }],
        },
    );
    ui.wait(cx, "the field to go", |_, _| true);
    let session = ui.session.clone();
    ui.wait(cx, "Address to go", move |_, cx| {
        let session = session.read(cx);
        let table = session.table.as_ref();
        table.is_some_and(|t| t.fields.iter().all(|f| f.name != "Address"))
    });
    ui.act(cx, |window, cx| window.press("delete", cx));
    ui.settle(cx);
    let left = ui.fields(cx);
    assert!(!left.iter().any(|f| f == "Address2"), "{left:?}");
    assert!(left.iter().any(|f| f == "City"), "{left:?}");
    assert_eq!(left.len(), fields.len() - 2);
}

fn label_of(ui: &Ui, cx: &mut TestAppContext, name: &str) -> String {
    cx.update(|cx| {
        let session = ui.session.read(cx);
        let table = session.table.as_ref();
        let field = table.and_then(|t| t.fields.iter().find(|f| f.name == name));
        field.and_then(|f| f.label.clone()).unwrap_or_default()
    })
}

fn title(ui: &Ui, cx: &mut TestAppContext) -> String {
    let mut text = String::new();
    ui.act(cx, |window, _| {
        text = window
            .try_find("change-title")
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default();
    });
    text
}

#[gpui_kit::test]
fn the_change_in_view_stays_the_one_that_discard_names(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    for name in ["Country", "Name", "Address"] {
        ui.call(cx, label(name, &format!("{name} changed")));
    }
    ui.settle(cx);
    ui.go(cx, "changes");
    ui.wait(cx, "the changes", |window, _| {
        window.try_find_by_label("Name, changed").is_some()
    });
    ui.act(cx, |window, cx| {
        let path = window.find_by_label("Name, changed").path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
    });
    assert_eq!(title(&ui, cx), "field Name");
    ui.call(cx, label("Country", "Country"));
    ui.wait(cx, "the new comparison", |window, _| {
        window.try_find_by_label("Country, changed").is_none()
    });
    assert_eq!(
        title(&ui, cx),
        "field Name",
        "the detail follows the object"
    );
    ui.act(cx, |window, cx| {
        window.click("change-discard", cx);
        window.click("change-discard", cx);
    });
    ui.settle(cx);
    ui.settle(cx);
    assert_eq!(label_of(&ui, cx, "Name"), "Name");
    assert_eq!(label_of(&ui, cx, "Address"), "Address changed");
}

fn click_label(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    ui.wait(cx, text, |window, _| {
        !window.find_all_by_label(text).is_empty()
    });
    ui.act(cx, |window, cx| {
        let path = window.find_by_label(text).path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
    });
}

fn project_is_open(ui: &Ui, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| ui.session.read(cx).project.is_some())
}

#[gpui_kit::test]
fn text_that_was_typed_stays_for_its_table_and_a_close_asks(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    click_label(&ui, cx, "Text");
    ui.wait(cx, "the editor", |window, _| {
        window.try_find_by_label("Text of the table").is_some()
    });
    ui.act(cx, |window, cx| {
        window
            .within("gpui_component::input::editor::Editor")
            .within("gpui_component::input::input::Input")
            .click("input-state", cx);
        window.input("-- typed ", cx);
    });
    ui.wait(cx, "Apply", |window, _| {
        window.try_find("text-apply").is_some()
    });
    click_label(&ui, cx, "Employee");
    let session = ui.session.clone();
    ui.wait(cx, "Employee", move |_, cx| {
        let session = session.read(cx);
        session.table.as_ref().is_some_and(|t| t.name == "Employee")
    });
    ui.wait(cx, "Employee text", |window, _| {
        window.try_find("text-apply").is_none()
    });
    click_label(&ui, cx, "Customer");
    ui.wait(cx, "the text again", |window, _| {
        window.try_find("text-apply").is_some()
    });
    ui.act(cx, |window, cx| {
        window.dispatch_action(Box::new(oxabl_schema_app::actions::CloseProject), cx);
    });
    ui.wait(cx, "the question", |window, _| {
        window.try_find("text-leave").is_some()
    });
    assert!(project_is_open(&ui, cx));
    ui.act(cx, |window, cx| window.click("text-leave", cx));
    ui.settle(cx);
    ui.wait(cx, "the project to close", |_, cx| {
        let _ = cx;
        true
    });
    assert!(!project_is_open(&ui, cx));
}

fn type_in_the_text(ui: &Ui, cx: &mut TestAppContext) {
    type_text(ui, cx, "-- typed ");
}

fn type_text(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    click_label(ui, cx, "Text");
    ui.wait(cx, "the editor", |window, _| {
        window.try_find_by_label("Text of the table").is_some()
    });
    ui.act(cx, |window, cx| {
        window
            .within("gpui_component::input::editor::Editor")
            .within("gpui_component::input::input::Input")
            .click("input-state", cx);
        window.input(text, cx);
    });
    ui.wait(cx, "Apply", |window, _| {
        window.try_find("text-apply").is_some()
    });
}

#[gpui_kit::test]
fn text_that_the_engine_refused_still_counts_as_typed(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    type_text(&ui, cx, " FORMAT . ");
    let refused = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = refused.clone();
    let _events = cx.update(|cx| {
        cx.subscribe(&ui.session, move |_, event: &SessionEvent, _| {
            if matches!(event, SessionEvent::Failed(_)) {
                seen.set(true);
            }
        })
    });
    ui.act(cx, |window, cx| window.click("text-apply", cx));
    ui.wait(cx, "the refusal", move |_, _| refused.get());
    ui.settle(cx);
    ui.act(cx, |window, cx| {
        window.dispatch_action(Box::new(oxabl_schema_app::actions::CloseProject), cx);
    });
    ui.wait(cx, "the question", |window, _| {
        window.try_find("text-leave").is_some()
    });
    assert!(project_is_open(&ui, cx));
}

#[gpui_kit::test]
fn a_revert_before_the_engine_answers_leaves_nothing_typed(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    type_in_the_text(&ui, cx);
    ui.act(cx, |window, cx| {
        window.click("text-apply", cx);
        window.click("text-revert", cx);
    });
    ui.settle(cx);
    let unsaved = cx.update(|cx| {
        let shell = ui.shell.read(cx);
        shell
            .schema()
            .map(|screen| screen.read(cx).text_unsaved(cx))
    });
    assert_eq!(unsaved, Some(false));
}

#[test]
fn typed_text_past_the_limit_is_let_go_with_a_word() {
    let mut typed = Typed::default();
    for at in 0..DRAFTS_MAX {
        assert_eq!(typed.keep(format!("T{at}"), "typed".into()), None);
    }
    let said = typed.keep("Last".into(), "typed".into());
    assert!(said.is_some_and(|said| said.contains("typed for Last was let go")));
    assert_eq!(typed.drafts.len(), DRAFTS_MAX);
}

fn engine_city_label(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    let client = cx.update(|cx| ui.session.read(cx).client().clone());
    let table = Command::Table {
        version: oxabl_schema_api::VersionRef::Draft,
        name: "Customer".into(),
    };
    match client.call(table) {
        Ok(oxabl_schema_api::Reply::Table(table)) => table
            .fields
            .iter()
            .find(|f| f.name == "City")?
            .label
            .clone(),
        other => panic!("{other:?}"),
    }
}

/// Another client changes the label of `Customer.City`, and the window shows it.
fn another_client_relabels_the_city(ui: &Ui, cx: &mut TestAppContext) {
    ui.call(cx, label("City", "Town of the assistant"));
    let session = ui.session.clone();
    ui.wait(cx, "the new label", move |_, cx| {
        let session = session.read(cx);
        let table = session.table.as_ref();
        let city = table.and_then(|t| t.fields.iter().find(|f| f.name == "City"));
        city.and_then(|f| f.label.as_deref()) == Some("Town of the assistant")
    });
}

fn the_text_tab_marks_a_newer_table(ui: &Ui, cx: &mut TestAppContext) {
    ui.wait(cx, "the mark", |window, _| {
        window.try_find_by_label("Text, table changed").is_some()
            && window.try_find("text-newer").is_some()
    });
}

fn asks_before_replacing(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| window.click("text-apply", cx));
    ui.wait(cx, "the question", |window, _| {
        window.try_find("text-replace").is_some()
    });
    ui.act(cx, |window, _| {
        let said = "Customer changed after you typed. Your text would undo that change.";
        assert!(window.try_find_by_label(said).is_some());
    });
    named(ui, cx, "the replace dialog");
    assert_eq!(
        engine_city_label(ui, cx).as_deref(),
        Some("Town of the assistant")
    );
}

fn the_text_stays(ui: &Ui, cx: &mut TestAppContext) {
    ui.wait(cx, "the question to go", |window, _| {
        window.try_find("text-replace").is_none()
    });
    ui.settle(cx);
    ui.act(cx, |window, _| {
        assert!(window.try_find("text-apply").is_some());
    });
    assert_eq!(
        engine_city_label(ui, cx).as_deref(),
        Some("Town of the assistant")
    );
}

#[gpui_kit::test]
fn apply_asks_when_another_client_changed_the_table_after_the_text_was_typed(
    cx: &mut TestAppContext,
) {
    let ui = open(cx);
    ui.open_customer(cx);
    type_in_the_text(&ui, cx);
    another_client_relabels_the_city(&ui, cx);
    the_text_tab_marks_a_newer_table(&ui, cx);
    named(&ui, cx, "the text tab of a newer table");

    asks_before_replacing(&ui, cx);
    ui.act(cx, |window, cx| window.click("text-cancel", cx));
    the_text_stays(&ui, cx);

    cx.update(|cx| {
        let dark = oxabl_schema_app::theme::Appearance::Dark;
        oxabl_schema_app::theme::apply(dark, 100, None, cx);
    });
    ui.act(cx, |window, cx| window.click("text-apply", cx));
    ui.wait(cx, "the question", |window, _| {
        window.try_find("text-replace").is_some()
    });
    ui.act(cx, |window, cx| window.press("escape", cx));
    the_text_stays(&ui, cx);

    ui.act(cx, |window, cx| window.click("text-apply", cx));
    ui.wait(cx, "the question", |window, _| {
        window.try_find("text-replace").is_some()
    });
    ui.act(cx, |window, cx| window.click("text-replace", cx));
    ui.wait(cx, "the question to go", |window, _| {
        window.try_find("text-replace").is_none()
    });
    ui.settle(cx);
    assert_eq!(engine_city_label(&ui, cx).as_deref(), Some("City"));
}

#[gpui_kit::test]
fn text_typed_for_another_table_asks_too_when_its_table_changed_meanwhile(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    type_in_the_text(&ui, cx);
    click_label(&ui, cx, "Employee");
    let session = ui.session.clone();
    ui.wait(cx, "Employee", move |_, cx| {
        let session = session.read(cx);
        session.table.as_ref().is_some_and(|t| t.name == "Employee")
    });
    ui.call(cx, label("City", "Town of the assistant"));
    ui.settle(cx);
    click_label(&ui, cx, "Customer, changed");
    ui.wait(cx, "the text again", |window, _| {
        window.try_find("text-apply").is_some()
    });
    the_text_tab_marks_a_newer_table(&ui, cx);
    asks_before_replacing(&ui, cx);
    ui.act(cx, |window, cx| window.click("text-cancel", cx));
    the_text_stays(&ui, cx);
}

#[gpui_kit::test]
fn an_edit_in_another_view_counts_as_a_change_after_the_text_was_typed(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    type_in_the_text(&ui, cx);
    click_label(&ui, cx, "Fields");
    ui.wait(cx, "the fields", |window, _| {
        window.try_find("text-apply").is_none()
    });
    another_client_relabels_the_city(&ui, cx);
    click_label(&ui, cx, "Text, table changed");
    ui.wait(cx, "Apply", |window, _| {
        window.try_find("text-apply").is_some()
    });
    the_text_tab_marks_a_newer_table(&ui, cx);
    asks_before_replacing(&ui, cx);
    ui.act(cx, |window, cx| window.click("text-cancel", cx));
    the_text_stays(&ui, cx);
}

fn text_for_a_table_that_goes(cx: &mut TestAppContext, rename: bool, on_screen: bool) {
    {
        let ui = open(cx);
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let told = std::rc::Rc::clone(&heard);
        cx.update(|cx| {
            cx.subscribe(&ui.session, move |_, event: &SessionEvent, _| {
                if let SessionEvent::Failed(failure) = event {
                    told.borrow_mut().push(failure.message.clone());
                }
            })
            .detach();
        });
        ui.open_customer(cx);
        type_in_the_text(&ui, cx);
        if !on_screen {
            click_label(&ui, cx, "Employee");
            let session = ui.session.clone();
            ui.wait(cx, "Employee", move |_, cx| {
                let session = session.read(cx);
                session.table.as_ref().is_some_and(|t| t.name == "Employee")
            });
        }
        let object = ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: "Customer".into(),
        };
        let edit = if rename {
            Edit::Rename {
                object,
                new_name: "Client".into(),
            }
        } else {
            Edit::Remove { object }
        };
        ui.call(cx, Command::Edit { edits: vec![edit] });
        let told = std::rc::Rc::clone(&heard);
        let words =
            "Customer is gone or has another name. The text that you typed was not applied.";
        ui.wait(cx, "the word", move |_, _| {
            told.borrow().iter().any(|said| said == words)
        });
        ui.settle(cx);
        let said = heard.borrow().clone();
        let words =
            "Customer is gone or has another name. The text that you typed was not applied.";
        assert!(
            said.contains(&words.to_string()),
            "{rename} {on_screen}: {said:?}"
        );
        assert!(!ui.has_table(cx, "Customer"), "Customer came back");
        ui.act(cx, |window, cx| {
            window.dispatch_action(Box::new(oxabl_schema_app::actions::CloseProject), cx);
        });
        ui.wait(cx, "the project to close", |window, _| {
            window.try_find("text-leave").is_some() || window.try_find("start").is_some()
        });
        ui.act(cx, |window, _| {
            assert!(window.try_find("text-leave").is_none());
        });
    }
}

#[gpui_kit::test]
fn text_for_a_removed_table_is_let_go_with_a_word(cx: &mut TestAppContext) {
    text_for_a_table_that_goes(cx, false, true);
}

#[gpui_kit::test]
fn text_for_a_renamed_table_is_let_go_with_a_word(cx: &mut TestAppContext) {
    text_for_a_table_that_goes(cx, true, true);
}

#[gpui_kit::test]
fn a_kept_text_for_a_removed_table_is_let_go_with_a_word(cx: &mut TestAppContext) {
    text_for_a_table_that_goes(cx, false, false);
}

#[gpui_kit::test]
fn a_kept_text_for_a_renamed_table_is_let_go_with_a_word(cx: &mut TestAppContext) {
    text_for_a_table_that_goes(cx, true, false);
}

fn index_flags(ui: &Ui, cx: &mut TestAppContext, name: &str) -> (bool, bool) {
    cx.update(|cx| {
        let session = ui.session.read(cx);
        let table = session.table.as_ref();
        let index = table.and_then(|t| t.indexes.iter().find(|i| i.name == name));
        index.map_or((false, false), |i| (i.unique, i.inactive))
    })
}

#[gpui_kit::test]
fn two_quick_index_switches_both_count(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    click_label(&ui, cx, "Indexes");
    ui.wait(cx, "the flags", |window, _| {
        window.try_find("index-unique").is_some()
    });
    let name = cx.update(|cx| {
        let session = ui.session.read(cx);
        let table = session.table.as_ref();
        let index = table.and_then(|t| t.indexes.iter().find(|i| !i.primary && !i.word));
        index.map(|i| i.name.clone()).unwrap_or_default()
    });
    ui.act(cx, |window, cx| {
        let path = window.find_by_label(&name).path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
    });
    let (unique, inactive) = index_flags(&ui, cx, &name);
    ui.act(cx, |window, cx| {
        window.click("index-unique", cx);
        window.click("index-inactive", cx);
    });
    ui.settle(cx);
    assert_eq!(index_flags(&ui, cx, &name), (!unique, !inactive));
}

#[gpui_kit::test]
fn alt_left_during_a_cell_edit_keeps_the_typed_text(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    click_label(&ui, cx, "Employee");
    let session = ui.session.clone();
    ui.wait(cx, "Employee", move |_, cx| {
        let session = session.read(cx);
        session.table.as_ref().is_some_and(|t| t.name == "Employee")
    });
    ui.wait(cx, "the cell", |window, _| {
        window
            .try_find(ElementId::NamedInteger("cell-3".into(), 1))
            .is_some()
    });
    ui.act(cx, |window, cx| {
        let cell = ElementId::NamedInteger("cell-3".into(), 1);
        window.click(cell.clone(), cx);
        window.click(cell, cx);
        window.press("ctrl-a", cx);
        window.input("Typed label", cx);
        window.press("alt-left", cx);
    });
    ui.settle(cx);
    let client = cx.update(|cx| ui.session.read(cx).client().clone());
    let table = Command::Table {
        version: oxabl_schema_api::VersionRef::Draft,
        name: "Employee".into(),
    };
    let Ok(oxabl_schema_api::Reply::Table(view)) = client.call(table) else {
        panic!("the table")
    };
    let labels: Vec<_> = view.fields.iter().filter_map(|f| f.label.clone()).collect();
    assert!(labels.iter().any(|l| l == "Typed label"), "{labels:?}");
}

#[gpui_kit::test]
fn the_details_follow_a_field_that_is_renamed(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.wait(cx, "the cell", |window, _| {
        window.try_find_by_label("Name Address2").is_some()
    });
    let cell = cx
        .update_window(ui.handle, |_, window, _| {
            let path = window.find_by_label("Name Address2").path().to_vec();
            path.last().cloned().unwrap_or_else(|| panic!("an id"))
        })
        .unwrap_or_else(|error| panic!("{error}"));
    ui.act(cx, |window, cx| window.click(cell.clone(), cx));
    ui.wait(cx, "the details", |window, _| {
        window.try_find("inspect-description").is_some()
    });
    ui.act(cx, |window, cx| {
        window.click(cell, cx);
        window.press("ctrl-a", cx);
        window.input("Nation", cx);
        window.press("enter", cx);
    });
    let session = ui.session.clone();
    ui.wait(cx, "the new name", move |_, cx| {
        let session = session.read(cx);
        let table = session.table.as_ref();
        table.is_some_and(|t| t.fields.iter().any(|f| f.name == "Nation"))
    });
    ui.settle(cx);
    ui.act(cx, |window, _| {
        assert!(
            window.try_find("inspect-description").is_some(),
            "the details stay"
        );
    });
    let session = ui.session.clone();
    ui.act(cx, |window, cx| window.press("delete", cx));
    ui.wait(cx, "the removal of the renamed field", move |_, cx| {
        let session = session.read(cx);
        let table = session.table.as_ref();
        table.is_some_and(|t| t.fields.iter().all(|f| f.name != "Nation"))
    });
}

#[gpui_kit::test]
fn the_diagram_shows_the_table_that_schema_picked_last(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.go(cx, "diagram");
    ui.wait(cx, "the neighbours of Customer", |window, _| {
        let status = window
            .try_find("diagram-status")
            .and_then(|e| e.label().map(str::to_string));
        status.is_some_and(|s| s.starts_with("Customer with"))
    });
    ui.go(cx, "schema");
    click_label(&ui, cx, "Employee");
    ui.settle(cx);
    ui.go(cx, "diagram");
    ui.wait(cx, "the neighbours of Employee", |window, _| {
        let status = window
            .try_find("diagram-status")
            .and_then(|e| e.label().map(str::to_string));
        status.is_some_and(|s| s.starts_with("Employee with"))
    });
}

#[gpui_kit::test]
fn a_refused_removal_is_not_announced_as_done(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = said.clone();
    let _listening = cx.update(|cx| {
        cx.subscribe(&ui.session, move |_, event: &SessionEvent, _| {
            if let SessionEvent::Announce(text) = event {
                log.borrow_mut().push(text.clone());
            }
        })
    });
    ui.wait(cx, "the cells", |window, _| {
        window.try_find_by_label("Name Country").is_some()
    });
    ui.act(cx, |window, cx| {
        let path = window.find_by_label("Name Country").path().to_vec();
        window.click(path.last().cloned().unwrap_or_else(|| panic!("an id")), cx);
        window.press("shift-down", cx);
        window.press("delete", cx);
    });
    ui.settle(cx);
    ui.settle(cx);
    assert!(
        ui.fields(cx).iter().any(|f| f == "Country"),
        "the index holds it"
    );
    let said = said.borrow().join(" | ");
    assert!(!said.contains("removed"), "{said}");
}

fn first_item(window: &Window) -> Option<u64> {
    window
        .elements()
        .into_iter()
        .filter_map(|e| match e.path().last() {
            Some(ElementId::NamedInteger(name, at)) if name.as_ref() == "health-item" => Some(*at),
            _ => None,
        })
        .min()
}

#[gpui_kit::test]
fn the_findings_keep_their_place_and_say_all_their_advice(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.go(cx, "health");
    ui.wait(cx, "the findings", |window, _| first_item(window).is_some());
    let client = cx.update(|cx| ui.session.read(cx).client().clone());
    let Ok(oxabl_schema_api::Reply::Findings(findings)) = client.call(Command::Findings) else {
        panic!("findings")
    };
    let advice = findings
        .first()
        .map(|f| f.advice.clone())
        .unwrap_or_default();
    assert!(!advice.is_empty());
    ui.act(cx, |window, _| {
        let said = window.elements().into_iter().any(|e| {
            e.role() == Some(gpui_kit::Role::ListItem)
                && e.label()
                    .is_some_and(|l| l.ends_with(&format!(". {advice}")))
        });
        assert!(said, "a finding says its advice to a screen reader");
    });
    ui.act(cx, |window, cx| {
        window.scroll(
            "health-finding-list",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-1500.))),
            cx,
        );
    });
    ui.wait(cx, "the scroll", |window, _| {
        first_item(window).is_some_and(|at| at > 3)
    });
    ui.call(cx, label("Country", "Pays"));
    ui.settle(cx);
    for _ in 0..6 {
        ui.wait(cx, "a frame", |_, _| true);
    }
    ui.act(cx, |window, _| {
        assert!(
            first_item(window).is_some_and(|at| at > 3),
            "the list stayed"
        );
    });
}

fn sides(ui: &Ui, cx: &mut TestAppContext) -> String {
    let mut text = String::new();
    ui.act(cx, |window, _| {
        let side = |id: &'static str| {
            window
                .try_find(id)
                .and_then(|e| e.label().map(str::to_string))
        };
        text = format!(
            "{} {}",
            side("changes-from").unwrap_or_default(),
            side("changes-to").unwrap_or_default()
        );
    });
    text
}

#[gpui_kit::test]
fn changes_forgets_the_sides_of_the_project_before(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    ui.go(cx, "changes");
    ui.wait(cx, "the sides", |window, _| {
        window.try_find("changes-swap").is_some()
    });
    let first = sides(&ui, cx);
    ui.act(cx, |window, cx| window.click("changes-swap", cx));
    ui.settle(cx);
    assert_ne!(sides(&ui, cx), first, "the swap shows");
    let client = cx.update(|cx| ui.session.read(cx).client().clone());
    client
        .call(Command::CloseProject)
        .unwrap_or_else(|f| panic!("{f}"));
    client
        .call(Command::CreateProject {
            path: "/work/other.oxs".into(),
            df: None,
        })
        .unwrap_or_else(|f| panic!("{f}"));
    ui.act(cx, |_, cx| ui.session.update(cx, |s, cx| s.refresh(cx)));
    ui.settle(cx);
    ui.wait(cx, "the sides again", |window, _| {
        window.try_find("changes-swap").is_some()
    });
    assert_eq!(sides(&ui, cx), first);
}

#[gpui_kit::test]
fn every_screen_is_reachable_in_a_small_window_at_the_largest_text(cx: &mut TestAppContext) {
    let ui = open_sized(cx, 800., 500., oxabl_schema_app::theme::SCALE_MAX);
    let session = ui.session.clone();
    ui.wait(cx, "the project", move |_, cx| {
        session.read(cx).project.is_some()
    });
    ui.settle(cx);
    ui.act(cx, |window, _| {
        let right = window.find("commit").bounds().right();
        assert!(
            right <= window.viewport_size().width,
            "Commit is in the window"
        );
    });
    for screen in Screen::ALL {
        let id = format!("go-{}", screen.name().to_lowercase());
        let roll = |ui: &Ui, cx: &mut TestAppContext, dy: f32| {
            ui.act(cx, |window, cx| {
                let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(dy),
                ));
                window.scroll("rail", delta, cx);
            });
        };
        roll(&ui, cx, 3000.);
        for _ in 0..80 {
            let shown = cx
                .update_window(ui.handle, |_, window, _| {
                    let rail = window.find("rail").bounds();
                    let button = window.try_find(id.clone()).map(|e| e.bounds());
                    button.is_some_and(|b| {
                        rail.contains(&b.origin) && rail.contains(&b.bottom_right())
                    })
                })
                .unwrap_or_default();
            if shown {
                break;
            }
            roll(&ui, cx, -30.);
        }
        let at = id.clone();
        ui.act(cx, |window, cx| window.click(at, cx));
        ui.settle(cx);
        assert_eq!(ui.screen(cx), screen, "{id} goes to its screen");
    }
}

/// A part of a kit component, whose containers without a role are not shown to a screen reader.
fn is_kit_part(id: &ElementId) -> bool {
    matches!(id, ElementId::Name(name) if name.starts_with("gpui_component::") || name.starts_with("gpui_base::"))
}

fn assert_named(window: &Window, place: &str) {
    use gpui_kit::Role;
    const NAMED: &[Role] = &[
        Role::Button,
        Role::CheckBox,
        Role::TextInput,
        Role::ListItem,
        Role::Tab,
        Role::Cell,
        Role::Row,
        Role::ListBoxOption,
        Role::Switch,
        Role::TreeItem,
    ];
    for element in window.elements() {
        let focusable = !matches!(element.try_focused(), Ok(None));
        let kit_container = element.role().is_none() && element.path().iter().any(is_kit_part);
        let needs =
            (focusable && !kit_container) || element.role().is_some_and(|r| NAMED.contains(&r));
        if !needs || !element.visible() {
            continue;
        }
        let own = element.label().is_some_and(|l| !l.trim().is_empty());
        let id = element
            .path()
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("an id"));
        let projected = window.find_all(id).iter().any(|other| {
            other.path() == element.path() && other.label().is_some_and(|l| !l.trim().is_empty())
        });
        assert!(
            own || projected,
            "{place}: {:?} has no name",
            element.path()
        );
    }
}

fn named(ui: &Ui, cx: &mut TestAppContext, place: &str) {
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_named(window, place);
    });
}

#[gpui_kit::test]
fn every_screen_with_content_and_each_dialog_names_its_controls(cx: &mut TestAppContext) {
    let ui = open(cx);
    ui.open_customer(cx);
    commit(&ui, cx, "One");
    ui.call(cx, label("Country", "Two"));
    ui.call(
        cx,
        Command::Edit {
            edits: vec![Edit::Remove {
                object: field("Address2"),
            }],
        },
    );
    ui.settle(cx);
    for screen in [
        "changes",
        "versions",
        "migration",
        "diagram",
        "health",
        "guide",
        "settings",
    ] {
        ui.go(cx, screen);
        ui.wait(cx, "a frame", |_, _| true);
        named(&ui, cx, screen);
    }
    ui.go(cx, "changes");
    ui.wait(cx, "the changes", |window, _| {
        window.try_find_by_label("Address2, removed").is_some()
    });
    click_label(&ui, cx, "Address2, removed");
    named(&ui, cx, "changes with a field");
    ui.go(cx, "schema");
    ui.act(cx, |window, cx| window.press("ctrl-s", cx));
    ui.wait(cx, "the commit dialog", |window, _| {
        window.try_find("commit-message").is_some()
    });
    named(&ui, cx, "the commit dialog");
    ui.act(cx, |window, cx| window.press("escape", cx));
    ui.act(cx, |window, cx| window.click("table-rename", cx));
    ui.wait(cx, "the rename dialog", |window, _| {
        window.try_find("rename-input").is_some()
    });
    named(&ui, cx, "the rename dialog");
    ui.act(cx, |window, cx| window.press("escape", cx));
}
