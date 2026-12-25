//! The window, driven through real input events in headless windows.

use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Role, TestAppContext, Window, base::Root,
    px, size,
};
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName};
use oxabl_schema_app::screens::Screen;
use oxabl_schema_app::session::Session;
use oxabl_schema_app::{Options, Shell, theme};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const WAIT: Duration = Duration::from_secs(10);

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Shell>) {
    open_with(cx, Some("/work/sp2k.df"))
}

fn open_with(cx: &mut TestAppContext, file: Option<&str>) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let mut options = Options::ephemeral();
    options.file = file.map(Into::into);
    let mut shell = None;
    let handle = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    (
        handle.into(),
        shell.unwrap_or_else(|| panic!("the window ran its builder")),
    )
}

fn has_label(window: &Window, label: &str) -> bool {
    window.try_find_by_label(label).is_some()
}

/// Waits for the engine, which runs on threads of its own in real time.
fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut gpui_kit::App) -> bool,
) {
    let started = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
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

fn wait_label(cx: &mut TestAppContext, handle: AnyWindowHandle, label: &str) {
    wait_until(cx, handle, label, |window, _| has_label(window, label));
}

fn cell(column: usize, row: u64) -> ElementId {
    ElementId::NamedInteger(format!("cell-{column}").into(), row)
}

fn cell_label(window: &Window, column: usize, row: u64) -> String {
    let id = ElementId::NamedInteger(format!("cell-{column}").into(), row);
    window
        .try_find(id)
        .and_then(|c| c.label().map(str::to_string))
        .unwrap_or_default()
}

fn click_label(window: &mut Window, label: &str, cx: &mut gpui_kit::App) {
    let path = window.find_by_label(label).path().to_vec();
    let id = path
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("an element has an id"));
    window.click(id, cx);
}

#[gpui_kit::test]
fn edits_a_field_then_undoes_redoes_and_commits(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_label(cx, handle, "Customer");
    cx.update_window(handle, |_, window, cx| click_label(window, "Customer", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        window.try_find("table-name").is_some() && !cell_label(window, 3, 1).is_empty()
    });

    let before = cx
        .update_window(handle, |_, window, _| cell_label(window, 3, 1))
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click(cell(3, 1), cx);
        window.click(cell(3, 1), cx);
        assert_eq!(window.find("cell-editor").focused(), Some(true));
        window.press("ctrl-a", cx);
        window.input("Client name", cx);
        window.press("enter", cx);
    })
    .ok();
    wait_until(cx, handle, "a step", |window, _| {
        cell_label(window, 3, 1) == "Label Client name, Country"
    });

    cx.update_window(handle, |_, window, cx| window.press("ctrl-z", cx))
        .ok();
    let undone = before.clone();
    wait_until(cx, handle, "a step", move |window, _| {
        cell_label(window, 3, 1) == undone
    });

    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-z", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        cell_label(window, 3, 1) == "Label Client name, Country"
    });

    let head_before = cx.update(|cx| {
        let project = shell.read(cx).session().read(cx).project.clone();
        project.and_then(|p| p.head)
    });
    cx.update_window(handle, |_, window, cx| window.press("ctrl-s", cx))
        .ok();
    wait_until(cx, handle, "a step", |window, _| {
        window.try_find("commit-message").is_some()
    });
    cx.update_window(handle, |_, window, cx| {
        window.click("commit-message", cx);
        window.input("Rename a label", cx);
        window.click("commit-ok", cx);
    })
    .ok();
    let session = cx.update(|cx| shell.read(cx).session().clone());
    wait_until(cx, handle, "the commit", move |_, cx| {
        let project = session.read(cx).project.clone();
        project.is_some_and(|p| p.head != head_before && p.changed_objects == 0)
    });
}

fn check(cx: &mut TestAppContext, handle: AnyWindowHandle, place: &str) {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_named(window, place);
    })
    .unwrap_or_else(|error| panic!("the window is open: {error}"));
}

fn act(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap_or_else(|error| panic!("the window is open: {error}"));
}

#[gpui_kit::test]
fn every_focusable_control_has_a_name(cx: &mut TestAppContext) {
    let (handle, shell) = open_with(cx, None);
    check(cx, handle, "Start");
    act(cx, handle, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_path(std::path::Path::new("/work/sp2k.df"), window, cx);
        });
    });
    wait_label(cx, handle, "Customer");
    act(cx, handle, |window, cx| click_label(window, "Customer", cx));
    wait_until(cx, handle, "the table", |window, _| {
        !cell_label(window, 3, 1).is_empty()
    });
    for tab in ["Indexes", "Triggers", "Text", "Fields"] {
        act(cx, handle, |window, cx| click_label(window, tab, cx));
        check(cx, handle, tab);
    }
    act(cx, handle, |window, cx| {
        window.click(cell(3, 1), cx);
        window.click(cell(3, 1), cx);
    });
    check(cx, handle, "Editing a cell");
    act(cx, handle, |window, cx| {
        window.press("escape", cx);
        window.click(cell(1, 1), cx);
        window.press("enter", cx);
    });
    check(cx, handle, "The type menu");
    act(cx, handle, |window, cx| {
        window.press("escape", cx);
        window.press("ctrl-k", cx);
    });
    check(cx, handle, "The palette");
    act(cx, handle, |window, cx| window.press("escape", cx));
    for screen in Screen::ALL {
        let id = gpui_kit::SharedString::from(format!("go-{}", screen.name().to_lowercase()));
        act(cx, handle, |window, cx| window.click(id, cx));
        check(cx, handle, screen.name());
    }
}

/// A part of a kit component, whose containers without a role are not shown
/// to a screen reader.
fn is_kit_part(id: &ElementId) -> bool {
    matches!(id, ElementId::Name(name) if name.starts_with("gpui_component::") || name.starts_with("gpui_base::"))
}

fn assert_named(window: &Window, place: &str) {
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
            .unwrap_or_else(|| panic!("an element has an id"));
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

#[test]
fn high_contrast_text_meets_aaa_contrast() {
    for p in [theme::Palette::high_light(), theme::Palette::high_dark()] {
        let surfaces = [p.background, p.surface, p.raised, p.hover, p.selection];
        for (name, text, back) in p.text_pairs() {
            let ratio = theme::contrast(text, back);
            let least = if surfaces.contains(&back) { 7.0 } else { 4.5 };
            assert!(
                ratio >= least,
                "{name} #{text:06x} on #{back:06x} is {ratio:.2}:1"
            );
        }
    }
}

#[test]
fn every_text_color_meets_aa_contrast() {
    for palette in [theme::Palette::light(), theme::Palette::dark()] {
        for (name, text, back) in palette.text_pairs() {
            let ratio = theme::contrast(text, back);
            assert!(
                ratio >= 4.5,
                "{name} #{text:06x} on #{back:06x} is {ratio:.2}:1 (dark: {})",
                palette.dark
            );
        }
    }
}

#[gpui_kit::test]
fn typing_on_a_cell_starts_its_edit(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    wait_label(cx, handle, "Customer");
    act(cx, handle, |window, cx| click_label(window, "Customer", cx));
    wait_until(cx, handle, "the table", |window, _| {
        !cell_label(window, 3, 2).is_empty()
    });
    act(cx, handle, |window, cx| {
        window.click(cell(3, 2), cx);
        window.input("Street", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the new label", |window, _| {
        cell_label(window, 3, 2) == "Label Street, Name"
    });
}

#[gpui_kit::test]
fn pastes_fields_duplicates_and_copies_a_table(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_label(cx, handle, "Customer");
    act(cx, handle, |window, cx| click_label(window, "Customer", cx));
    wait_until(cx, handle, "the table", |window, _| {
        !cell_label(window, 3, 1).is_empty()
    });
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
        "Loyalty\tinteger\t>>>9\tLoyalty points\nNickname\n".into(),
    ));
    act(cx, handle, |window, cx| {
        window.click(cell(0, 1), cx);
        window.press("ctrl-v", cx);
    });
    wait_until(cx, handle, "the pasted fields", |window, _| {
        window.try_find_by_label("Loyalty").is_some()
            && window.try_find_by_label("Nickname").is_some()
    });
    act(cx, handle, |window, cx| {
        window.dispatch_action(Box::new(oxabl_schema_app::actions::CopyTempTable), cx)
    });
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert!(
        copied.starts_with("DEFINE TEMP-TABLE ttCustomer NO-UNDO"),
        "{copied}"
    );
    assert!(
        copied.contains("FIELD Loyalty AS INTEGER FORMAT \">>>9\" LABEL \"Loyalty points\""),
        "{copied}"
    );
    act(cx, handle, |window, cx| window.press("ctrl-d", cx));
    let session = cx.update(|cx| shell.read(cx).session().clone());
    wait_until(cx, handle, "the copy", move |_, cx| {
        let session = session.read(cx);
        session
            .table
            .as_ref()
            .is_some_and(|t| t.name == "Customer-copy" && t.fields.len() == 20)
    });
    act(cx, handle, |window, cx| window.press("ctrl-k", cx));
    act(cx, handle, |window, _| {
        let options: Vec<_> = window
            .find_all_by_role(gpui_kit::Role::ListBoxOption)
            .iter()
            .map(|e| e.label().map(str::to_string))
            .collect();
        assert_eq!(
            options.first(),
            Some(&Some("Customer".to_string())),
            "{options:?}"
        );
    });
}

fn chosen_rows(window: &Window) -> Vec<u64> {
    (0..30)
        .filter(|row| {
            window
                .try_find(ElementId::NamedInteger("field".into(), *row))
                .and_then(|r| r.selected())
                == Some(true)
        })
        .collect()
}

fn names(window: &Window, rows: std::ops::Range<u64>) -> Vec<String> {
    rows.map(|row| cell_label(window, 0, row).replace("Name ", ""))
        .collect()
}

fn can_undo(shell: &Entity<Shell>, cx: &gpui_kit::App) -> bool {
    let session = shell.read(cx).session().read(cx);
    session.project.as_ref().is_some_and(|p| p.can_undo)
}

fn labels_of(shell: &Entity<Shell>, cx: &gpui_kit::App, fields: &[&str]) -> Vec<String> {
    let session = shell.read(cx).session().read(cx);
    let table = session.table.clone().unwrap_or_else(|| panic!("a table"));
    fields
        .iter()
        .map(|name| {
            table
                .fields
                .iter()
                .find(|f| f.name == *name)
                .and_then(|f| f.label.clone())
                .unwrap_or_default()
        })
        .collect()
}

#[gpui_kit::test]
fn chooses_several_fields_and_edits_moves_copies_and_removes_them(cx: &mut TestAppContext) {
    let (handle, shell) = open(cx);
    wait_label(cx, handle, "Customer");
    act(cx, handle, |window, cx| click_label(window, "Customer", cx));
    wait_until(cx, handle, "the table", |window, _| {
        !cell_label(window, 3, 4).is_empty()
    });
    act(cx, handle, |window, cx| {
        window.click(cell(3, 3), cx);
        window.press("shift-down", cx);
        window.press("shift-down", cx);
        window.press("ctrl-down", cx);
        window.press("ctrl-down", cx);
        window.press("ctrl-space", cx);
        window.click_with_modifiers(cell(3, 6), gpui_kit::Modifiers::control(), cx);
        assert_eq!(chosen_rows(window), vec![3, 4, 5, 6, 7]);
        window.click_with_modifiers(cell(3, 6), gpui_kit::Modifiers::control(), cx);
        assert_eq!(chosen_rows(window), vec![3, 4, 5, 7]);
        window.press("ctrl-down", cx);
        window.press("enter", cx);
        window.press("ctrl-a", cx);
        window.input("Where", cx);
        window.press("enter", cx);
    });
    edited_together(cx, handle, &shell);
    moved_together(cx, handle);
    copied_and_removed_together(cx, handle, &shell);
}

fn edited_together(cx: &mut TestAppContext, handle: AnyWindowHandle, shell: &Entity<Shell>) {
    let edited = ["Address", "Address2", "City", "PostalCode"];
    let shell2 = shell.clone();
    wait_until(cx, handle, "the label on four fields", move |_, cx| {
        labels_of(&shell2, cx, &edited) == ["Where"; 4] && can_undo(&shell2, cx)
    });
    act(cx, handle, |window, cx| window.press("ctrl-z", cx));
    let shell2 = shell.clone();
    wait_until(cx, handle, "one undo for all four", move |_, cx| {
        labels_of(&shell2, cx, &edited)
            .iter()
            .all(|label| label != "Where")
    });
}

fn moved_together(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| {
        window.click(cell(0, 3), cx);
        window.click_with_modifiers(cell(0, 4), gpui_kit::Modifiers::shift(), cx);
        window.press("alt-up", cx);
    });
    wait_until(cx, handle, "the move up", |window, _| {
        names(window, 0..5) == ["CustNum", "Country", "Address", "Address2", "Name"]
    });
    act(cx, handle, |window, cx| {
        assert_eq!(chosen_rows(window), vec![2, 3]);
        window.press("alt-down", cx);
        window.press("alt-down", cx);
    });
    wait_until(cx, handle, "two moves down", |window, _| {
        names(window, 0..6) == ["CustNum", "Country", "Name", "City", "Address", "Address2"]
    });
    act(cx, handle, |window, cx| {
        window.press("ctrl-z", cx);
        window.press("ctrl-z", cx);
        window.press("ctrl-z", cx);
    });
    wait_until(cx, handle, "the first order again", |window, _| {
        names(window, 0..5) == ["CustNum", "Country", "Name", "Address", "Address2"]
    });
}

fn copied_and_removed_together(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    shell: &Entity<Shell>,
) {
    act(cx, handle, |window, cx| {
        window.click(cell(0, 3), cx);
        window.press("shift-down", cx);
        window.press("ctrl-c", cx);
    });
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert!(
        copied.starts_with("Address\tcharacter\tx(35)\t"),
        "{copied}"
    );
    assert_eq!(copied.lines().count(), 2, "{copied}");
    act(cx, handle, |window, cx| window.press("ctrl-v", cx));
    wait_until(cx, handle, "the copies", |window, _| {
        window.try_find_by_label("Address-2").is_some()
            && window.try_find_by_label("Address2-2").is_some()
    });

    act(cx, handle, |window, cx| {
        window.click(cell(0, 3), cx);
        window.press("shift-down", cx);
        window.press("delete", cx);
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    let fields = move |cx: &gpui_kit::App| {
        session
            .read(cx)
            .table
            .as_ref()
            .map(|t| t.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let gone = fields.clone();
    wait_until(cx, handle, "both removed", move |_, cx| {
        let names = gone(cx);
        !names.iter().any(|n| n == "Address" || n == "Address2") && names.len() == 18
    });
    act(cx, handle, |window, cx| window.press("ctrl-z", cx));
    wait_until(cx, handle, "both back in one undo", move |_, cx| {
        fields(cx).len() == 20
    });
    act(cx, handle, |window, cx| {
        window.dispatch_action(Box::new(oxabl_schema_app::actions::CopyTableJson), cx);
    });
    let json = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    let table: serde_json::Value =
        serde_json::from_str(&json).unwrap_or_else(|error| panic!("{error}: {json}"));
    assert_eq!(table["name"], "Customer");
    assert_eq!(table["fields"].as_array().map(Vec::len), Some(20));
}

fn label_edit(text: &str) -> Vec<Edit> {
    let object = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: "Country".into(),
    };
    vec![Edit::Set {
        object,
        attribute: AttributeEdit {
            keyword: "LABEL".into(),
            value: Some(text.into()),
        },
    }]
}

fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle, session: &Entity<Session>) {
    let session = session.clone();
    wait_until(cx, handle, "the answers", move |_, cx| {
        !session.read(cx).is_busy()
    });
}

fn open_customer(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Session>) {
    let (handle, shell) = open(cx);
    wait_label(cx, handle, "Customer");
    cx.update_window(handle, |_, window, cx| click_label(window, "Customer", cx))
        .ok();
    wait_until(cx, handle, "the table", |window, _| {
        !cell_label(window, 3, 1).is_empty()
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    (handle, session)
}

#[gpui_kit::test]
fn an_undo_right_behind_an_edit_is_not_lost(cx: &mut TestAppContext) {
    let (handle, session) = open_customer(cx);
    let before = cx
        .update_window(handle, |_, window, _| cell_label(window, 3, 1))
        .unwrap();
    cx.update(|cx| {
        session.update(cx, |session, cx| {
            session.edit(label_edit("Client name"), cx);
            session.undo(cx);
        });
    });
    settle(cx, handle, &session);
    let after = cx
        .update_window(handle, |_, window, _| cell_label(window, 3, 1))
        .unwrap();
    assert_eq!(after, before);
    cx.update(|cx| {
        let project = session.read(cx).project.clone();
        assert!(project.is_some_and(|p| p.can_redo && !p.can_undo));
        session.update(cx, |session, cx| session.redo(cx));
    });
    wait_until(cx, handle, "the edit again", |window, _| {
        cell_label(window, 3, 1).contains("Client name")
    });
}

/// The label of `Country` that the window holds.
fn country_label(session: &Session) -> String {
    let field = session
        .table
        .as_ref()
        .and_then(|table| table.fields.iter().find(|field| field.name == "Country"));
    field
        .and_then(|field| field.label.clone())
        .unwrap_or_default()
}

#[gpui_kit::test]
fn an_older_answer_that_arrives_late_does_not_replace_a_newer_one(cx: &mut TestAppContext) {
    let (handle, session) = open_customer(cx);
    settle(cx, handle, &session);
    let client = cx.update(|cx| session.read(cx).client().clone());
    let label = |text: &str| Command::Edit {
        edits: label_edit(text),
    };
    let step = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(5));
        cx.run_until_parked();
    };
    // The engine is busy, so both questions wait while the clock moves. The window looks for the
    // answer to the first one at 0, 10 and 20 ms, and to the second one at 5 and 15 ms.
    for busy in 0..40 {
        drop(client.send(label(&format!("Busy {busy}"))));
    }
    cx.update(|cx| session.update(cx, |session, cx| session.refresh(cx)));
    cx.run_until_parked();
    step(cx);
    drop(client.send(label("Last")));
    cx.update(|cx| session.update(cx, |session, cx| session.refresh(cx)));
    cx.run_until_parked();
    step(cx);
    let held = cx.update(|cx| country_label(session.read(cx)));
    assert_eq!(held, "Country", "no answer came yet");
    client
        .call(Command::Project)
        .unwrap_or_else(|failure| panic!("the engine answers: {failure:?}"));
    for _ in 0..4 {
        step(cx);
    }
    assert!(!cx.update(|cx| session.read(cx).is_busy()));
    assert_eq!(cx.update(|cx| country_label(session.read(cx))), "Last");
}
