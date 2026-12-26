//! The Data, Health and Diagram screens, driven through real input in
//! headless windows, over the fake ABL runtime. The test program starts
//! itself as the fake: its test `fake_avm` serves when its arguments name it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Role, TestAppContext, Window, base::Root,
    px, size,
};
use oxabl_schema_api::{Access, Command, Connection, ConnectionState, Reply};
use oxabl_schema_app::session::Selected;
use oxabl_schema_app::{Options, Shell};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';
const WAIT: Duration = Duration::from_secs(20);
const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");
/// Rows of `Item` past the fixture's, enough for several pages.
const MORE_ITEMS: u32 = 1_500;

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
    let exe = std::env::current_exe().sure().display().to_string();
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe,
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../link/tests/fixtures")
        .join(name)
}

/// The fixture's rows and many more items, in a folder of the test's own.
fn rows_file(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if directory.exists() {
        std::fs::remove_dir_all(&directory).sure();
    }
    std::fs::create_dir_all(&directory).sure();
    let mut text = std::fs::read_to_string(fixture("shop.rows")).sure();
    for n in 0..MORE_ITEMS {
        let number = 100 + n;
        text.push_str(&format!(
            "Item\tItemNum={number}\tName=Part%20{number}\tNote=plain\tPrice=1\n"
        ));
    }
    let path = directory.join("shop.rows");
    std::fs::write(&path, text).sure();
    path
}

fn open(
    cx: &mut TestAppContext,
    file: &str,
    world: &MemoryWorld,
) -> (AnyWindowHandle, Entity<Shell>) {
    cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let parts = Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    };
    let client = Client::start(parts);
    let mut options = Options::ephemeral();
    options.file = Some(file.into());
    let mut shell = None;
    let handle = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(client, options, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    (handle.into(), shell.sure())
}

/// Connects the engine of the window to the fake, as a person would through
/// the Connect screen.
fn connect(cx: &mut TestAppContext, shell: &Entity<Shell>, rows: &Path, extra: &[&str]) {
    connect_as(cx, shell, "dev", rows, extra);
}

fn connect_as(
    cx: &mut TestAppContext,
    shell: &Entity<Shell>,
    name: &str,
    rows: &Path,
    extra: &[&str],
) {
    let mut words: Vec<String> = vec![
        "--df".into(),
        fixture("shop.df").display().to_string(),
        "--rows".into(),
        rows.display().to_string(),
    ];
    words.extend(extra.iter().map(|w| (*w).to_string()));
    words.extend(["-p".into(), "{program}".into()]);
    let directory = rows.parent().sure().display().to_string();
    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    let save = Command::SaveConnection {
        connection: Connection {
            name: name.into(),
            command: fake(&words),
            directory: Some(directory),
            runtime_directory: None,
            access: Access::ReadOnly,
            scratch_command: Vec::new(),
        },
    };
    client.call(save).sure();
    let reply = client.call(Command::Connect { name: name.into() }).sure();
    assert!(matches!(
        reply,
        Reply::ConnectionState(ConnectionState::Connected { .. })
    ));
}

/// Waits for the engine, which runs on threads of its own in real time, and
/// moves the window's clock so that its timers fire.
fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut gpui_kit::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window, cx)
            })
            .sure();
        if done {
            return;
        }
        if started.elapsed() >= WAIT {
            let labels = cx
                .update_window(handle, |_, window, _| {
                    window
                        .elements()
                        .into_iter()
                        .filter_map(|e| e.label().map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            panic!("timed out waiting for {what}; the window shows {labels:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn act(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .sure();
}

fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window
        .try_find(id)
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

/// The labels of the cells of one column that are on the screen.
fn column(window: &Window, at: usize) -> Vec<String> {
    let prefix = format!("data-cell-{at}");
    window
        .elements()
        .into_iter()
        .filter(|e| {
            matches!(e.path().last(), Some(ElementId::NamedInteger(name, _)) if name.as_ref() == prefix)
        })
        .filter_map(|e| e.label().map(str::to_string))
        .collect()
}

fn number_of(cell: &str) -> u32 {
    cell.rsplit(' ')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Presses `key` until the grid has moved over every row; returns the lowest
/// and highest item number seen.
fn page_through(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) -> (u32, u32) {
    let (mut lowest, mut highest) = (u32::MAX, 0);
    for _ in 0..90 {
        act(cx, handle, |window, cx| window.press(key, cx));
        wait_until(cx, handle, "a page", |window, _| {
            !label(window, "data-status").starts_with("Loading")
        });
        act(cx, handle, |window, _| {
            let status = label(window, "data-status");
            let held: u32 = status
                .split(' ')
                .next()
                .map(|n| n.replace(',', ""))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            assert!(held <= 1_000, "at most five pages are in memory: {status}");
            for number in column(window, 0).iter().map(|c| number_of(c)) {
                lowest = lowest.min(number);
                highest = highest.max(number);
            }
        });
    }
    (lowest, highest)
}

#[gpui_kit::test]
fn data_pages_through_a_table_copies_and_searches(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file("ui-data");
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| window.click("go-data", cx));
    wait_until(cx, handle, "the empty state", |window, _| {
        label(window, "data-why") == "Not connected" || label(window, "data").contains("Data")
    });
    connect(cx, &shell, &rows, &[]);
    wait_until(cx, handle, "the toolbar", |window, _| {
        window.try_find("data-table").is_some()
    });

    act(cx, handle, |window, cx| window.click("data-table", cx));
    wait_until(cx, handle, "the tables", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| {
        let item = window.find_by_label_prefix("Item");
        window.click(item, cx);
    });
    wait_until(cx, handle, "the first page", |window, _| {
        column(window, 1).iter().any(|c| c == "Name Anvil")
    });
    act(cx, handle, |window, _| {
        let notes = column(window, 2);
        assert!(
            notes.iter().any(|n| n == "Note unknown"),
            "the unknown value is named: {notes:?}"
        );
    });

    act(cx, handle, |window, cx| {
        window.click(ElementId::NamedInteger("data-cell-1".into(), 0), cx);
        window.press("ctrl-c", cx);
    });
    act(cx, handle, |window, cx| {
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the row", |window, _| {
        window.try_find("data-row-view").is_some()
    });
    act(cx, handle, |window, _| assert_named(window, "Rows"));
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("Anvil"));

    let (_, deepest) = page_through(cx, handle, "pagedown");
    assert!(
        deepest >= 100 + MORE_ITEMS - 1,
        "the grid reached the last row: {deepest}"
    );
    let (first, _) = page_through(cx, handle, "pageup");
    assert_eq!(first, 1, "the grid came back to the first row");

    search_the_table(cx, handle);
    open_a_hit(cx, handle);
}

/// Hits are grouped by table.
fn search_the_table(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| {
        window.click("data-search", cx);
        window.input("red", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the hits", |window, _| {
        label(window, "data-search-head").contains("hits")
    });
    act(cx, handle, |window, _| {
        let head = window
            .elements()
            .into_iter()
            .filter_map(|e| e.label().map(str::to_string))
            .find(|l| l.starts_with("Item, "));
        assert!(head.is_some(), "the hits are grouped by table");
        assert_named(window, "Search");
    });
}

/// A hit names its record by its key; Enter opens that record with the
/// cursor on the field that holds the text.
fn open_a_hit(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    wait_until(cx, handle, "the keys of the hits", |window, _| {
        label(window, ElementId::NamedInteger("data-hit".into(), 2))
            .starts_with("ItemNum 8 Note: red paint")
    });
    act(cx, handle, |window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the record", |window, _| {
        column(window, 0).first().map(String::as_str) == Some("ItemNum 8")
    });
    act(cx, handle, |window, _| {
        let at = window
            .elements()
            .into_iter()
            .find(|e| e.role() == Some(Role::Cell) && e.selected() == Some(true))
            .and_then(|e| e.label().map(str::to_string));
        assert_eq!(at.as_deref(), Some("Note red paint"));
    });
}

#[gpui_kit::test]
fn health_shows_findings_measures_and_fixes(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file("ui-health");
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    connect(cx, &shell, &rows, &["--table-range", "1"]);
    act(cx, handle, |window, cx| window.click("go-health", cx));
    wait_until(cx, handle, "the findings", |window, _| {
        window.try_find("health-filter").is_some() && !label(window, "health-filter").is_empty()
    });
    filter_findings(cx, handle);

    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    for _ in 0..3 {
        client
            .call(Command::Rows {
                query: oxabl_schema_api::RowQuery {
                    table: "Item".into(),
                    limit: 50,
                    ..Default::default()
                },
            })
            .sure();
        client.call(Command::Measure).sure();
        std::thread::sleep(Duration::from_millis(1_100));
    }
    wait_until(cx, handle, "a measured finding", |window, _| {
        window
            .elements()
            .into_iter()
            .any(|e| e.label().is_some_and(|l| l.starts_with("US015:")))
    });
    wait_until(cx, handle, "the charts", |window, _| {
        let reads = label(window, "health-Reads");
        reads.starts_with("Record reads per second: ") && !reads.contains(": not measured")
    });
    act(cx, handle, |window, _| {
        let heat = label(window, "health-heat-strip");
        assert!(
            heat.contains("Busiest: Item") && heat.ends_with("1 not measured."),
            "a table out of the measured range is not counted as 0: {heat}"
        );
        let next = label(window, "health-next");
        assert!(
            next.contains("Raise -tablerangesize"),
            "the page says what to raise: {next}"
        );
    });
    act(cx, handle, |window, cx| {
        window.click("health-Reads", cx);
        window.press("left", cx);
    });
    wait_until(cx, handle, "a point", |window, _| {
        label(window, "health-Reads").contains(". At ")
    });
    act(cx, handle, |window, _| assert_named(window, "Health"));
    act(cx, handle, |window, cx| {
        window.click("health-as-table-Reads", cx)
    });
    wait_until(cx, handle, "the table view", |window, _| {
        window.try_find("table-Reads").is_some()
    });

    fix_and_undo(cx, handle, &shell, &client);
    fix_then_edit(cx, handle, &client);
}

/// The level filter keeps the findings of one level.
fn filter_findings(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    let heading = |window: &Window, prefix: &str| {
        window.elements().into_iter().any(|e| {
            e.role() == Some(Role::Heading) && e.label().is_some_and(|l| l.starts_with(prefix))
        })
    };
    wait_until(cx, handle, "both levels", |window, _| {
        heading(window, "Warnings, ") && heading(window, "Hints, ")
    });
    act(cx, handle, |window, cx| {
        window.click(("health-filter", 2_u64), cx)
    });
    wait_until(cx, handle, "the warnings alone", |window, _| {
        heading(window, "Warnings, ") && !heading(window, "Hints, ")
    });
    act(cx, handle, |window, cx| {
        window.click(("health-filter", 0_u64), cx)
    });
}

/// Adds a twin of an index, fixes the finding about it, then undoes the fix.
fn fix_and_undo(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    shell: &Entity<Shell>,
    client: &Client,
) {
    let twin = "ADD INDEX \"NameTwin\" ON \"Item\"\n  AREA \"Schema Area\"\n  INDEX-FIELD \"Name\" ASCENDING\n\n";
    client
        .call(Command::Edit {
            edits: vec![oxabl_schema_api::Edit::Add { df: twin.into() }],
        })
        .sure();
    wait_until(cx, handle, "a finding with a fix", |window, _| {
        window.elements().into_iter().any(|e| {
                matches!(e.path().last(), Some(ElementId::NamedInteger(name, _)) if name.as_ref() == "health-fix")
            })
    });
    let fix = fix_button(cx, handle);
    let session = cx.update(|cx| shell.read(cx).session().clone());
    let before = cx.update(|cx| session.read(cx).project.as_ref().map(|p| p.changed_objects));
    act(cx, handle, |window, cx| window.click(fix, cx));
    wait_until(cx, handle, "the fix", |window, _| {
        window.try_find("health-undo").is_some()
    });
    let changed = cx.update(|cx| session.read(cx).project.as_ref().map(|p| p.changed_objects));
    assert_ne!(changed, before, "the fix changed the draft");
    act(cx, handle, |window, cx| window.click("health-undo", cx));
    let after = session.clone();
    wait_until(cx, handle, "the undo", move |_, cx| {
        after.read(cx).project.as_ref().map(|p| p.changed_objects) == before
    });
}

/// The button of the first finding that has a fix.
fn fix_button(cx: &mut TestAppContext, handle: AnyWindowHandle) -> ElementId {
    let fix = cx.update_window(handle, |_, window, _| {
        window
            .elements()
            .into_iter()
            .find_map(|e| match e.path().last() {
                Some(id @ ElementId::NamedInteger(name, _)) if name.as_ref() == "health-fix" => {
                    Some(id.clone())
                }
                _ => None,
            })
    });
    fix.sure()
        .unwrap_or_else(|| panic!("the shop schema has a finding with a fix"))
}

/// Fixes the finding again, then edits something else: the note of the fix, and its Undo, go.
fn fix_then_edit(cx: &mut TestAppContext, handle: AnyWindowHandle, client: &Client) {
    wait_until(cx, handle, "the finding again", |window, _| {
        window.elements().into_iter().any(|e| {
                matches!(e.path().last(), Some(ElementId::NamedInteger(name, _)) if name.as_ref() == "health-fix")
            })
    });
    let fix = fix_button(cx, handle);
    act(cx, handle, |window, cx| window.click(fix, cx));
    wait_until(cx, handle, "the fix", |window, _| {
        window.try_find("health-undo").is_some()
    });
    let object = oxabl_schema_api::ObjectName {
        kind: oxabl_schema_api::ObjectKind::Field,
        table: Some("Item".into()),
        name: "Name".into(),
    };
    let label = oxabl_schema_api::Edit::Set {
        object,
        attribute: oxabl_schema_api::AttributeEdit {
            keyword: "LABEL".into(),
            value: Some("Later".into()),
        },
    };
    client.call(Command::Edit { edits: vec![label] }).sure();
    wait_until(cx, handle, "the note to go", |window, _| {
        window.try_find("health-undo").is_none()
    });
}

#[gpui_kit::test]
fn diagram_shows_neighbours_all_tables_finds_opens_and_saves(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/sp2k.df", SP2K.as_bytes());
    let (handle, shell) = open(cx, "/work/sp2k.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Customer").is_some()
    });
    act(cx, handle, |window, cx| window.click("go-diagram", cx));
    wait_until(cx, handle, "the neighbours", |window, _| {
        label(window, "diagram-status").contains("related tables")
    });
    act(cx, handle, |window, _| assert_named(window, "Diagram"));
    act(cx, handle, |window, cx| window.click("diagram-all", cx));
    wait_until(cx, handle, "all tables", |window, _| {
        label(window, "diagram-status").contains("relations")
    });
    let tables = cx.update(|cx| {
        shell
            .read(cx)
            .session()
            .read(cx)
            .summary
            .as_ref()
            .map_or(0, |s| s.tables.len())
    });
    act(cx, handle, |window, _| {
        assert!(
            label(window, "diagram-status").starts_with(&format!("{tables} tables")),
            "every table is in the diagram"
        );
    });

    act(cx, handle, |window, cx| {
        window.click("diagram-neighbours", cx);
        window.click("diagram-find", cx);
        window.input("order", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "the order table", |window, _| {
        label(window, "diagram-status").starts_with("Order with")
    });
    act(cx, handle, |window, cx| {
        let node = window.find_by_label_prefix("Order,");
        let label = window.find(node.clone()).label().map(str::to_string);
        assert!(
            label.is_some_and(|l| l.contains("joins Customer by")),
            "a table names the fields that join it"
        );
        let bounds = window.find(node).bounds();
        let edge = gpui_kit::point(bounds.origin.x - px(4.), bounds.center().y);
        window.simulate_mouse_move(edge, cx);
    });
    wait_until(cx, handle, "the join under the pointer", |window, _| {
        label(window, "diagram-join").contains(" to Order by ")
    });
    act(cx, handle, |window, cx| {
        let node = window.find_by_label_prefix("Order,");
        window.click(node, cx);
    });
    let session = cx.update(|cx| shell.read(cx).session().clone());
    wait_until(cx, handle, "the table to open", move |_, cx| {
        session.read(cx).selected == Some(Selected::Table("Order".into()))
    });

    save_svg(cx, handle);
}

/// Saves the diagram where the person points.
fn save_svg(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| window.click("go-diagram", cx));
    let svg = save(cx, handle, "diagram-svg", "ui-diagram.svg");
    assert!(svg.starts_with("<svg") && svg.contains(">Order<"));
    let dbml = save(cx, handle, "diagram-dbml", "ui-diagram.dbml");
    assert!(
        dbml.contains("Table \"Order\" {") && dbml.contains("Ref: \"Order\"."),
        "the tables and their joins are in the DBML"
    );
}

/// Clicks a button that asks where to save, answers with a file, and reads it.
fn save(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    button: &'static str,
    name: &str,
) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::remove_file(&path).ok();
    act(cx, handle, |window, cx| window.click(button, cx));
    cx.run_until_parked();
    cx.simulate_new_path_selection({
        let path = path.clone();
        move |_| Some(path)
    });
    let saved = path.clone();
    wait_until(cx, handle, "the file", move |_, _| saved.exists());
    std::fs::read_to_string(&path).sure()
}

trait FindPrefix {
    fn find_by_label_prefix(&self, prefix: &str) -> ElementId;
}

impl FindPrefix for Window {
    fn find_by_label_prefix(&self, prefix: &str) -> ElementId {
        self.elements()
            .into_iter()
            .find(|e| e.label().is_some_and(|l| l.starts_with(prefix)))
            .and_then(|e| e.path().last().cloned())
            .unwrap_or_else(|| panic!("an element is named {prefix}…"))
    }
}

/// Opens the Data screen over the fake, connected with `extra`, and picks Item.
fn data_at_item(
    cx: &mut TestAppContext,
    folder: &str,
    extra: &[&str],
) -> (AnyWindowHandle, Entity<Shell>) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file(folder);
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| window.click("go-data", cx));
    connect(cx, &shell, &rows, extra);
    wait_until(cx, handle, "the toolbar", |window, _| {
        window.try_find("data-table").is_some()
    });
    act(cx, handle, |window, cx| window.click("data-table", cx));
    pick(cx, handle, "Item");
    (handle, shell)
}

/// Chooses an option of the open list.
fn pick(cx: &mut TestAppContext, handle: AnyWindowHandle, option: &str) {
    let find = |window: &Window| {
        window
            .elements()
            .into_iter()
            .find(|e| {
                e.role() == Some(Role::ListItem)
                    && e.label() == Some(option)
                    && e.path().iter().any(|id| matches!(id, ElementId::NamedInteger(n, _) if n.as_ref() == "select-popup"))
            })
            .and_then(|e| e.path().last().cloned())
    };
    wait_until(cx, handle, option, |window, _| find(window).is_some());
    act(cx, handle, |window, cx| {
        let id = find(window).sure();
        window.click(id, cx);
    });
}

fn column_heads(window: &Window) -> Vec<String> {
    window
        .elements()
        .into_iter()
        .filter(|e| e.role() == Some(Role::ColumnHeader))
        .filter_map(|e| e.label().map(str::to_string))
        .collect()
}

#[gpui_kit::test]
fn data_filters_orders_and_hides_columns(cx: &mut TestAppContext) {
    let (handle, _shell) = data_at_item(cx, "ui-filter", &[]);
    wait_until(cx, handle, "the rows", |window, _| {
        !column(window, 1).is_empty()
    });
    act(cx, handle, |window, cx| {
        window.click("data-filter-toggle", cx)
    });
    act(cx, handle, |window, cx| {
        window.click(("data-filter-field", 0_u64), cx)
    });
    pick(cx, handle, "Name");
    act(cx, handle, |window, cx| {
        window.click(("data-filter-op", 0_u64), cx)
    });
    pick(cx, handle, "begins");
    act(cx, handle, |window, cx| {
        window.click(("data-filter-value", 0_u64), cx);
        window.input("Part 10", cx);
        window.click("data-filter-apply", cx);
    });
    wait_until(cx, handle, "the filtered rows", |window, _| {
        column(window, 1).first().map(String::as_str) == Some("Name Part 100")
    });
    act(cx, handle, |window, _| {
        let names = column(window, 1);
        assert_eq!(
            names.get(1).map(String::as_str),
            Some("Name Part 101"),
            "by ItemNum"
        );
        assert!(label(window, "data-status").contains("Where Name begins Part 10"));
    });
    act(cx, handle, |window, cx| window.click("data-order", cx));
    pick(cx, handle, "Name");
    wait_until(cx, handle, "the rows by name", |window, _| {
        column(window, 1).get(1).map(String::as_str) == Some("Name Part 1000")
    });
    act(cx, handle, |window, cx| {
        window.click("data-columns", cx);
        window.click(("data-column", 2_u64), cx);
    });
    wait_until(cx, handle, "the columns", |window, _| {
        let heads = column_heads(window);
        !heads.is_empty() && !heads.iter().any(|h| h == "Note")
    });
    filter_by_a_cell(cx, handle);
}

/// Ctrl Shift F on a cell keeps the rows with its value; a field with no index scans.
fn filter_by_a_cell(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| {
        window.click("data-columns", cx);
        window.click("data-filter-clear", cx);
    });
    wait_until(cx, handle, "the rows again", |window, _| {
        !label(window, "data-status").contains("Where")
            && column(window, 1).first().map(String::as_str) == Some("Name Anvil")
    });
    act(cx, handle, |window, cx| {
        window.click(ElementId::NamedInteger("data-cell-2".into(), 0), cx);
        window.press("ctrl-shift-f", cx);
    });
    wait_until(cx, handle, "the rows of one price", |window, _| {
        let status = label(window, "data-status");
        status.contains("Where Price = 1.50") && status.contains("No index answers")
    });
    act(cx, handle, |window, _| {
        assert_eq!(column(window, 1), ["Name Anvil"])
    });
    no_row_matches(cx, handle);
}

/// A filter that matches nothing says so, and not that the table is empty.
fn no_row_matches(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| {
        window.click(("data-filter-value", 0_u64), cx);
        window.press("ctrl-a", cx);
        window.input("9.99", cx);
        window.click("data-filter-apply", cx);
    });
    wait_until(cx, handle, "the empty answer", |window, _| {
        window
            .try_find_by_label("No row matches the filter.")
            .is_some()
    });
    act(cx, handle, |window, _| {
        assert!(
            window
                .try_find_by_label("This table has no rows.")
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn stop_ends_a_slow_page_and_a_slow_search(cx: &mut TestAppContext) {
    let slow = ["--fault", "slow@ROWS", "--fault", "slow@SEARCH"];
    let (handle, _shell) = data_at_item(cx, "ui-stop", &slow);
    wait_until(cx, handle, "a page that takes long", |window, _| {
        window.try_find("data-stop").is_some()
    });
    act(cx, handle, |window, cx| window.click("data-stop", cx));
    wait_until(cx, handle, "the stop", |window, _| {
        let status = label(window, "data-status");
        status.contains("Stopped") && !status.starts_with("Reading")
    });
    act(cx, handle, |window, cx| {
        window.click("data-search", cx);
        window.input("red", cx);
        window.press("enter", cx);
    });
    wait_until(cx, handle, "a search that takes long", |window, _| {
        window.try_find("data-search-stop").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click("data-search-stop", cx)
    });
    wait_until(cx, handle, "the stopped search", |window, _| {
        window.try_find("data-search-stop").is_none()
            && label(window, "data-search-head").ends_with("Stopped.")
    });
}

/// Every control and every cell in view has a name for a screen reader.
fn assert_named(window: &Window, place: &str) {
    const NAMED: &[Role] = &[
        Role::Button,
        Role::CheckBox,
        Role::TextInput,
        Role::ListItem,
        Role::Cell,
        Role::Row,
        Role::Heading,
        Role::ColumnHeader,
        Role::Figure,
        Role::Image,
    ];
    for element in window.elements() {
        if !element.visible() || !element.role().is_some_and(|r| NAMED.contains(&r)) {
            continue;
        }
        let named = element.label().is_some_and(|l| !l.trim().is_empty());
        assert!(named, "{place}: {:?} has no name", element.path());
    }
}

#[gpui_kit::test]
fn data_says_a_connection_is_lost_and_reconnects(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file("ui-data-lost");
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| window.click("go-data", cx));
    wait_until(cx, handle, "the empty state", |window, _| {
        label(window, "data-why") == "Not connected"
    });
    connect(cx, &shell, &rows, &["--fault", "crash@MEASURE"]);
    wait_until(cx, handle, "the toolbar", |window, _| {
        window.try_find("data-table").is_some()
    });
    let client = cx.update(|cx| shell.read(cx).session().read(cx).client().clone());
    assert!(client.call(Command::Measure).is_err());
    wait_until(cx, handle, "the lost state", |window, _| {
        label(window, "data-why") == "Lost the connection"
    });
    act(cx, handle, |window, cx| window.click("go-health", cx));
    wait_until(cx, handle, "Health to say it", |window, _| {
        label(window, "health-next").starts_with("Lost the connection.")
    });
    act(cx, handle, |window, cx| {
        let said = label(window, "health-next");
        assert!(!said.contains("was lost"), "{said}");
        window.click("go-data", cx);
    });
    act(cx, handle, |window, cx| window.click("data-connect", cx));
    wait_until(cx, handle, "the toolbar again", |window, _| {
        window.try_find("data-table").is_some()
    });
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

fn kept_filters(cx: &mut TestAppContext) -> Vec<(String, String)> {
    cx.update(|cx| {
        oxabl_schema_app::settings::Prefs::get(cx)
            .projects
            .iter()
            .flat_map(|project| project.filters.iter())
            .map(|saved| (saved.table.clone(), saved.name.clone()))
            .collect()
    })
}

fn apply_name_filter(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    act(cx, handle, |window, cx| {
        window.click("data-filter-toggle", cx)
    });
    act(cx, handle, |window, cx| {
        window.click(("data-filter-field", 0_u64), cx)
    });
    pick(cx, handle, "Name");
    act(cx, handle, |window, cx| {
        window.click(("data-filter-op", 0_u64), cx)
    });
    pick(cx, handle, "begins");
    act(cx, handle, |window, cx| {
        window.click(("data-filter-value", 0_u64), cx);
        window.input("Part 10", cx);
        window.click("data-filter-apply", cx);
    });
    wait_until(cx, handle, "the filtered rows", |window, _| {
        column(window, 1).first().map(String::as_str) == Some("Name Part 100")
    });
}

fn name_the_dialog(cx: &mut TestAppContext, handle: AnyWindowHandle, name: &str, replace: bool) {
    wait_until(cx, handle, "the name dialog", |window, _| {
        window.try_find("saved-filter-name").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click("saved-filter-name", cx);
        if replace {
            window.press("ctrl-a", cx);
        }
        window.input(name, cx);
        window.click("saved-filter-ok", cx);
    });
    wait_until(cx, handle, "the dialog to close", |window, _| {
        window.try_find("saved-filter-name").is_none()
    });
}

#[gpui_kit::test]
fn a_filter_is_saved_picked_renamed_and_removed(cx: &mut TestAppContext) {
    let (handle, _shell) = data_at_item(cx, "ui-saved", &[]);
    wait_until(cx, handle, "the rows", |window, _| {
        !column(window, 1).is_empty()
    });
    apply_name_filter(cx, handle);
    act(cx, handle, |window, cx| window.click("data-saved-save", cx));
    name_the_dialog(cx, handle, "Parts 10", false);
    assert_eq!(
        kept_filters(cx),
        [("Item".to_string(), "Parts 10".to_string())]
    );

    act(cx, handle, |window, cx| {
        window.click("data-filter-clear", cx)
    });
    wait_until(cx, handle, "every row again", |window, _| {
        !label(window, "data-status").contains("Where")
            && column(window, 1).first().map(String::as_str) == Some("Name Anvil")
    });
    act(cx, handle, |window, cx| {
        window.click("data-filter-toggle", cx)
    });
    act(cx, handle, |window, cx| window.click("data-saved", cx));
    pick(cx, handle, "Parts 10");
    wait_until(cx, handle, "the saved filter to apply", |window, _| {
        label(window, "data-status").contains("Where Name begins Part 10")
            && column(window, 1).first().map(String::as_str) == Some("Name Part 100")
    });

    act(cx, handle, |window, cx| {
        window.click("data-saved-rename", cx)
    });
    name_the_dialog(cx, handle, "Parts of ten", true);
    assert_eq!(
        kept_filters(cx),
        [("Item".to_string(), "Parts of ten".to_string())]
    );
    act(cx, handle, |window, cx| {
        window.click("data-saved-remove", cx)
    });
    assert!(kept_filters(cx).is_empty());
}

#[gpui_kit::test]
fn a_full_list_says_so_and_a_long_name_is_cut_in_the_field(cx: &mut TestAppContext) {
    let (handle, shell) = data_at_item(cx, "ui-saved-limits", &[]);
    wait_until(cx, handle, "the rows", |window, _| {
        !column(window, 1).is_empty()
    });
    apply_name_filter(cx, handle);
    act(cx, handle, |window, cx| window.click("data-saved-save", cx));
    let long = "a".repeat(oxabl_schema_app::settings::NAME_CHARS_MAX);
    name_the_dialog(cx, handle, &format!("{long}b"), false);
    assert_eq!(kept_filters(cx), [("Item".to_string(), long.clone())]);
    act(cx, handle, |window, cx| {
        window.click("data-saved-remove", cx)
    });
    assert!(kept_filters(cx).is_empty());

    let session = cx.update(|cx| shell.read(cx).session().clone());
    let project = cx.update(|cx| session.read(cx).project.as_ref().map(|p| p.path.clone()));
    let project = project.sure();
    cx.update(|cx| {
        oxabl_schema_app::settings::Prefs::update(cx, |settings| {
            let prefs = settings.project_mut(&project);
            for at in 0..oxabl_schema_app::settings::SAVED_MAX {
                prefs.save_filter("Item", &format!("Filter {at}"), &[name_condition()]);
            }
        })
    });
    act(cx, handle, |window, cx| window.click("data-saved-save", cx));
    wait_until(cx, handle, "the name dialog", |window, _| {
        window.try_find("saved-filter-name").is_some()
    });
    act(cx, handle, |window, cx| {
        window.click("saved-filter-name", cx);
        window.input("One too many", cx);
        window.click("saved-filter-ok", cx);
    });
    wait_until(cx, handle, "the limit", |window, _| {
        label(window, "saved-filter-problem") == "You can keep 32 filters for a project."
    });
    assert_eq!(kept_filters(cx).len(), 32);
}

fn name_condition() -> oxabl_schema_api::RowFilter {
    oxabl_schema_api::RowFilter {
        field: "Name".into(),
        op: oxabl_schema_api::FilterOp::Begins,
        value: Some("Part".into()),
    }
}

/// Whether the open list has an option of this label.
fn has_option(window: &Window, option: &str) -> bool {
    window.elements().into_iter().any(|e| {
        e.role() == Some(Role::ListItem)
            && e.label() == Some(option)
            && e.path().iter().any(
                |id| matches!(id, ElementId::NamedInteger(n, _) if n.as_ref() == "select-popup"),
            )
    })
}

#[gpui_kit::test]
fn the_order_names_the_index_that_a_filter_reads_by(cx: &mut TestAppContext) {
    let (handle, _shell) = data_at_item(cx, "ui-order-label", &["--index-by-filter"]);
    wait_until(cx, handle, "the rows", |window, _| {
        !column(window, 1).is_empty()
    });
    act(cx, handle, |window, cx| window.click("data-order", cx));
    wait_until(cx, handle, "the primary index", |window, _| {
        has_option(window, "Primary index")
    });
    act(cx, handle, |window, cx| window.press("escape", cx));
    apply_name_filter(cx, handle);
    wait_until(cx, handle, "the page by index", |window, _| {
        label(window, "data-status").contains("read by index Name")
    });
    act(cx, handle, |window, cx| window.click("data-order", cx));
    wait_until(cx, handle, "the index of the filter", |window, _| {
        has_option(window, "Read by Name") && !has_option(window, "Primary index")
    });
}

#[gpui_kit::test]
fn data_drops_the_rows_of_a_database_that_another_connection_replaces(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file("ui-data-first");
    let other = rows_file("ui-data-other");
    let text = std::fs::read_to_string(&other)
        .sure()
        .replace("Anvil", "Zebra");
    std::fs::write(&other, text).sure();
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    connect(cx, &shell, &rows, &[]);
    act(cx, handle, |window, cx| window.click("go-data", cx));
    wait_until(cx, handle, "the toolbar", |window, _| {
        window.try_find("data-table").is_some()
    });
    act(cx, handle, |window, cx| window.click("data-table", cx));
    wait_until(cx, handle, "the tables", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    act(cx, handle, |window, cx| {
        let item = window.find_by_label_prefix("Item");
        window.click(item, cx);
    });
    wait_until(cx, handle, "the first rows", |window, _| {
        column(window, 1).iter().any(|c| c == "Name Anvil")
    });
    connect_as(cx, &shell, "other", &other, &[]);
    wait_until(cx, handle, "the rows to go", |window, _| {
        column(window, 1).is_empty()
    });
    act(cx, handle, |window, cx| window.click("data-table", cx));
    act(cx, handle, |window, cx| {
        let item = window.find_by_label_prefix("Item");
        window.click(item, cx);
    });
    wait_until(cx, handle, "the rows of the other database", |window, _| {
        column(window, 1).iter().any(|c| c == "Name Zebra")
    });
    act(cx, handle, |window, _| {
        assert!(!column(window, 1).iter().any(|c| c == "Name Anvil"));
    });
}

#[gpui_kit::test]
fn stop_ends_a_slow_comparison_with_the_database(cx: &mut TestAppContext) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", &std::fs::read(fixture("shop.df")).sure());
    let rows = rows_file("ui-stop-compare");
    let (handle, shell) = open(cx, "/work/shop.df", &world);
    wait_until(cx, handle, "the project", |window, _| {
        window.try_find_by_label("Item").is_some()
    });
    connect(cx, &shell, &rows, &["--fault", "slow@DUMP"]);
    let session = cx.update(|cx| shell.read(cx).session().clone());
    cx.update(|cx| {
        session.update(cx, |session, cx| {
            let show = oxabl_schema_app::session::Show::Compare {
                from: oxabl_schema_api::VersionRef::Database,
                to: oxabl_schema_api::VersionRef::Draft,
            };
            session.show(show, cx);
        });
    });
    wait_until(cx, handle, "the Stop button", |window, _| {
        window.try_find("stop").is_some()
    });
    act(cx, handle, |window, cx| window.click("stop", cx));
    let watched = session.clone();
    wait_until(cx, handle, "the comparison to end", move |_, cx| {
        !watched.read(cx).is_busy()
    });
    act(cx, handle, |window, _| {
        assert!(window.try_find("stop").is_none());
    });
}
