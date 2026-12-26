//! The link over the fake runtime. The test program starts itself as the
//! fake: its test `fake_avm` serves when its arguments name the fake.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{
    Access, Connection, FilterOp, PageDirection, RowFilter, RowQuery, SearchQuery,
};
use oxabl_schema_link::{AblDialer, Cancel, Dialer, Link, LinkError, Suggestion, suggest};

const FAKE: &str = "OXSFAKE=";
/// How long a test lets a runtime stay silent: a link that waits for ever fails the test instead.
const DEADLINE: Duration = Duration::from_secs(10);

fn dialer() -> AblDialer {
    AblDialer::new().waiting_at_most(DEADLINE)
}
const SEPARATOR: char = '\u{1f}';

/// The words that start this program as the fake with `args`.
fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe()
        .must("the test program")
        .display()
        .to_string();
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe,
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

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

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    path.display().to_string()
}

/// An empty folder for the test.
fn directory(test: &str) -> String {
    let path = directory_of(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).must("a test folder");
    }
    std::fs::create_dir_all(&path).must("a test folder");
    path.display().to_string()
}

fn directory_of(test: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("link")
        .join(test)
}

fn connection(test: &str, extra: &[&str]) -> Connection {
    let mut command: Vec<String> = extra.iter().map(|word| (*word).to_string()).collect();
    command.extend([
        "--df".into(),
        fixture("shop.df"),
        "--rows".into(),
        fixture("shop.rows"),
    ]);
    command.extend(["--state".into(), "{directory}/state".into()]);
    command.extend(["-p".into(), "{program}".into()]);
    Connection {
        name: test.into(),
        command: fake(&command),
        directory: Some(directory(test)),
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: fake(&["-p".into(), "{program}".into()]),
    }
}

fn dial(connection: &Connection) -> Box<dyn Link> {
    dialer()
        .dial(connection, &Cancel::default())
        .must("the link starts")
}

fn query(table: &str, index: Option<&str>, cursor: Option<String>, back: bool) -> RowQuery {
    RowQuery {
        table: table.into(),
        fields: Vec::new(),
        index: index.map(str::to_string),
        cursor,
        direction: if back {
            PageDirection::Previous
        } else {
            PageDirection::Next
        },
        limit: 5,
        ..RowQuery::default()
    }
}

fn names(link: &mut dyn Link, query: &RowQuery) -> (Vec<String>, Option<String>, Option<String>) {
    let page = link.rows(query, &Cancel::default()).must("a page");
    let at = page
        .fields
        .iter()
        .position(|field| field == "Name")
        .must("the column is there");
    let names = page
        .rows
        .iter()
        .map(|row| row.values[at].clone().unwrap_or_default())
        .collect();
    (names, page.next, page.previous)
}

#[test]
fn pages_go_forward_and_back_by_position() {
    let mut link = dial(&connection("pages", &[]));
    assert_eq!(link.facts().logical_name, "fake");
    let first = names(link.as_mut(), &query("Item", Some("Name"), None, false));
    assert_eq!(first.0, ["Anvil", "Bucket", "Chisel", "Drill", "Easel"]);
    assert!(first.2.is_none());
    let second = names(
        link.as_mut(),
        &query("Item", Some("Name"), first.1.clone(), false),
    );
    assert_eq!(second.0, ["File", "Gauge", "Hammer", "Iron", "Jack"]);
    let third = names(
        link.as_mut(),
        &query("item", Some("name"), second.1.clone(), false),
    );
    assert_eq!(third.0, ["Knife", "Ladder", "Mallet"]);
    assert!(third.1.is_none());
    let back = names(
        link.as_mut(),
        &query("Item", Some("Name"), third.2.clone(), true),
    );
    assert_eq!(back.0, second.0);
    let start = names(
        link.as_mut(),
        &query("Item", Some("Name"), back.2.clone(), true),
    );
    assert_eq!(start.0, first.0);
    assert!(start.2.is_none());
    let last = names(link.as_mut(), &query("Item", None, None, true));
    assert_eq!(last.0, ["Iron", "Jack", "Knife", "Ladder", "Mallet"]);
    assert!(last.1.is_none());
}

#[test]
fn values_are_plain_text() {
    let mut link = dial(&connection("values", &[]));
    let mut visits = query("Visit", None, None, false);
    visits.limit = 10_000;
    let page = link.rows(&visits, &Cancel::default()).unwrap();
    assert_eq!(
        page.fields,
        ["Day", "Who", "Score[1]", "Score[2]", "Score[3]", "Photo"]
    );
    let days: Vec<_> = page.rows.iter().map(|row| row.values[0].clone()).collect();
    assert_eq!(days[0].as_deref(), Some("2024-01-15"));
    assert_eq!(days[4], None, "the unknown value sorts last");
    assert_eq!(page.rows[0].values[3].as_deref(), Some("7"));
    assert_eq!(page.rows[0].values[5].as_deref(), Some("4 bytes"));
    let mut items = query("Item", None, None, false);
    items.fields = vec!["Note".into()];
    let page = link.rows(&items, &Cancel::default()).unwrap();
    assert_eq!(
        page.rows[2].values[0].as_deref(),
        Some("long\ttext with a tab")
    );
    let missing = link.rows(&query("Nope", None, None, false), &Cancel::default());
    assert!(matches!(missing, Err(LinkError::Refused(_))));
    let word = link.rows(
        &query("Item", Some("Note"), None, false),
        &Cancel::default(),
    );
    assert!(matches!(word, Err(LinkError::Refused(_))));
    assert!(
        link.rows(&query("Item", None, None, false), &Cancel::default())
            .is_ok()
    );
}

#[test]
fn search_uses_word_indexes_and_scans_the_rest() {
    let mut link = dial(&connection("search", &[]));
    let search = |text: &str, limit: u32| SearchQuery {
        text: text.into(),
        tables: Vec::new(),
        limit,
    };
    let found = link
        .search(&search("red", 100), &Cancel::default())
        .unwrap();
    assert_eq!(found.indexed, ["Item"]);
    assert_eq!(found.scanned, ["Visit"]);
    let fields: Vec<_> = found
        .hits
        .iter()
        .map(|hit| (hit.table.as_str(), hit.field.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            ("Item", "Note"),
            ("Item", "Note"),
            ("Item", "Note"),
            ("Visit", "Who")
        ]
    );
    assert!(!found.partial);
    let few = link
        .search(&search("paint", 2), &Cancel::default())
        .unwrap();
    assert_eq!(few.hits.len(), 2);
    assert!(few.partial);
    let empty = link.search(&search(" -- ", 2), &Cancel::default());
    assert!(matches!(empty, Err(LinkError::Refused(_))));
}

#[test]
fn measure_counts_grow_and_unmeasured_tables_are_none() {
    let mut link = dial(&connection("measure", &["--table-range", "1"]));
    assert_eq!(link.facts().table_range, Some(1));
    let before = link.measure(&Cancel::default()).unwrap();
    link.rows(&query("Item", None, None, false), &Cancel::default())
        .unwrap();
    let after = link.measure(&Cancel::default()).unwrap();
    assert!(after.activity.record_reads > before.activity.record_reads);
    let item = after
        .tables
        .iter()
        .find(|table| table.table == "Item")
        .unwrap();
    assert_eq!(item.reads, Some(5));
    let visit = after
        .tables
        .iter()
        .find(|table| table.table == "Visit")
        .unwrap();
    assert_eq!(visit.reads, None);
    assert_eq!(after.sequences, [("NextItem".to_string(), 100)]);
    assert!(after.taken_ms > 0);
}

#[test]
fn a_read_only_link_sends_no_change() {
    let mut link = dial(&connection(
        "read-only",
        &["--fault", "crash@LOAD", "--fault", "crash@RUN"],
    ));
    assert_eq!(link.load("", &Cancel::default()), Err(LinkError::ReadOnly));
    assert_eq!(
        link.run("", &Cancel::default()).map(|run| run.passed),
        Err(LinkError::ReadOnly)
    );
    assert!(link.measure(&Cancel::default()).is_ok());
}

#[test]
fn a_load_changes_the_schema_and_old_rows_take_the_initial_value() {
    let mut develop = connection("load", &[]);
    develop.access = Access::Develop;
    let mut link = dial(&develop);
    let delta = "ADD FIELD \"Size\" OF \"Item\" AS character\n  FORMAT \"x(4)\"\n  INITIAL \"M\"\n  ORDER 50\n";
    link.load(delta, &Cancel::default()).unwrap();
    assert!(
        link.dump(&Cancel::default())
            .unwrap()
            .contains("ADD FIELD \"Size\" OF \"Item\"")
    );
    let mut sizes = query("Item", None, None, false);
    sizes.fields = vec!["Size".into()];
    let page = link.rows(&sizes, &Cancel::default()).unwrap();
    assert_eq!(page.rows[0].values[0].as_deref(), Some("M"));
    let broken = link.load(
        "ADD FIELD \"X\" OF \"Nope\" AS character\n",
        &Cancel::default(),
    );
    assert!(matches!(broken, Err(LinkError::Refused(_))), "{broken:?}");
    let run = link
        .run("CREATE Item ItemNum=99 Name=Zed\n", &Cancel::default())
        .unwrap();
    assert!(run.passed, "{}", run.output);
    let ended = link
        .run(
            "CREATE Item.\nCREATE Item ItemNum=98 Name=Yan.\n",
            &Cancel::default(),
        )
        .must("the run answers");
    assert!(ended.passed, "{}", ended.output);
    let failed = link.run("RETURN ERROR.\n", &Cancel::default()).unwrap();
    assert!(!failed.passed);
}

#[test]
fn a_load_in_iso8859_1_refuses_a_character_that_the_code_page_lacks() {
    let mut develop = connection("latin1", &[]);
    develop.access = Access::Develop;
    let mut link = dial(&develop);
    let delta = "ADD FIELD \"Size\" OF \"Item\" AS character\n  FORMAT \"x(4)\"\n  INITIAL \"M\"\n  LABEL \"Price \u{20ac}\"\n  ORDER 50\n\n.\nPSC\ncpstream=ISO8859-1\n.\n0000000000\n";
    match link.load(delta, &Cancel::default()) {
        Err(LinkError::Refused(message)) => assert!(message.contains("U+20AC"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_scratch_database_starts_empty() {
    let mut link = dialer()
        .dial_scratch(&connection("scratch", &[]), &Cancel::default())
        .unwrap();
    assert_eq!(link.facts().logical_name, "scratch");
    assert!(!link.dump(&Cancel::default()).unwrap().contains("ADD TABLE"));
    link.load(
        &std::fs::read_to_string(fixture("shop.df")).unwrap(),
        &Cancel::default(),
    )
    .unwrap();
    assert!(
        link.dump(&Cancel::default())
            .unwrap()
            .contains("ADD TABLE \"Visit\"")
    );
    drop(link);
    let left = std::fs::read_dir(directory_of("scratch")).unwrap().count();
    assert_eq!(left, 0, "nothing is left, not even the program file");
}

#[test]
fn a_cancel_ends_a_slow_request_and_the_next_one_starts_again() {
    let mut link = dial(&connection("cancel", &["--fault", "slow@SEARCH"]));
    let cancel = Cancel::default();
    let later = cancel.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        later.cancel();
    });
    let start = Instant::now();
    let search = SearchQuery {
        text: "red".into(),
        tables: Vec::new(),
        limit: 5,
    };
    assert_eq!(
        link.search(&search, &cancel).map(|found| found.partial),
        Err(LinkError::Cancelled)
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    canceller.join().unwrap();
    assert!(
        link.rows(&query("Item", None, None, false), &Cancel::default())
            .is_ok()
    );
}

#[test]
fn faults_lose_the_link() {
    for (fault, expect_start) in [
        ("crash@ROWS", false),
        ("garbage@ROWS", false),
        ("half@ROWS", false),
        ("huge@ROWS", false),
        ("crash@START", true),
        ("garbage@HELLO", true),
    ] {
        let found = dialer().dial(
            &connection("faults", &["--fault", fault]),
            &Cancel::default(),
        );
        let mut link = match found {
            Err(LinkError::Start(_)) if expect_start => continue,
            Err(error) => panic!("{fault}: {error:?}"),
            Ok(_) if expect_start => panic!("{fault}: the link started"),
            Ok(link) => link,
        };
        let first = link.rows(&query("Item", None, None, false), &Cancel::default());
        assert!(
            matches!(first, Err(LinkError::Lost(_))),
            "{fault}: {first:?}"
        );
        let again = link.rows(&query("Item", None, None, false), &Cancel::default());
        assert!(
            matches!(again, Err(LinkError::Lost(_))),
            "{fault}: {again:?}"
        );
    }
}

#[test]
fn a_password_never_shows_in_an_error() {
    let secret = "s3cret-Pa55";
    let extra = [
        "-U",
        "ana",
        "-P",
        "{env:OXS_TEST_PASSWORD}",
        "--fault",
        "crash@START",
    ];
    let words = connection("secret", &extra);
    let dialer = AblDialer::with_variables(move |name| {
        (name == "OXS_TEST_PASSWORD").then(|| secret.to_string())
    })
    .waiting_at_most(DEADLINE);
    let error = dialer
        .dial(&words, &Cancel::default())
        .map(|_| ())
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("The runtime ended") && text.contains("-U ana"),
        "{text}"
    );
    assert!(!text.contains(secret), "{text}");
    let missing = AblDialer::with_variables(|_| None)
        .waiting_at_most(DEADLINE)
        .dial(&words, &Cancel::default());
    assert!(matches!(missing, Err(LinkError::Start(text)) if text.contains("OXS_TEST_PASSWORD")));
}

#[test]
fn the_program_can_come_over_standard_input() {
    let mut piped = connection("stdin", &["--program-bytes", "{program_bytes}"]);
    piped.directory = None;
    piped.runtime_directory = Some("/nowhere".into());
    let mut link = dial(&piped);
    assert!(
        link.rows(&query("Item", None, None, false), &Cancel::default())
            .is_ok()
    );
    let missing = dialer().dial(
        &Connection {
            runtime_directory: Some("/nowhere".into()),
            directory: None,
            ..connection("stdin", &[])
        },
        &Cancel::default(),
    );
    assert!(matches!(missing, Err(LinkError::Start(_))));
}

#[test]
fn a_suggestion_names_the_password_variable_only() {
    let local = suggest(&Suggestion {
        name: "shop".into(),
        dlc: "/opt/dlc".into(),
        database: "/db/shop".into(),
        user: Some("ana".into()),
        password_variable: Some("SHOP_PASSWORD".into()),
        ..Suggestion::default()
    });
    assert_eq!(local.command[0], "/opt/dlc/bin/_progres");
    assert!(local.command.contains(&"{env:SHOP_PASSWORD}".to_string()));
    assert!(local.command.contains(&"{program}".to_string()));
    assert!(!local.scratch_command.contains(&"-db".to_string()));
    let remote = suggest(&Suggestion {
        name: "shop".into(),
        dlc: "/opt/dlc".into(),
        database: "shop".into(),
        host: Some("db1".into()),
        port: Some("20000".into()),
        password_variable: Some("SHOP_PASSWORD".into()),
        container: Some("runtime".into()),
        ..Suggestion::default()
    });
    assert!(
        remote.command.iter().all(|word| !word.contains("{env:")),
        "{:?}",
        remote.command
    );
    assert!(remote.command.contains(&"SHOP_PASSWORD".to_string()));
    assert_eq!(remote.access, Access::ReadOnly);
}

/// The answers of the fake to every request, read as the link reads them.
/// `OXS_WRITE_SEEDS=1` keeps them as the seeds of the fuzz target `agent`.
#[test]
fn the_answers_of_the_fake_decode() {
    let requests = [
        (
            "facts",
            "OXS1\tHELLO\tabcdef0123456789\tdevelop\nOXS1\tFACTS\n",
        ),
        (
            "rows",
            "OXS1\tHELLO\tabcdef0123456789\tread_only\nOXS1\tROWS\tVisit\t\t\t\tnext\t10\nOXS1\tROWS\tItem\tName\tName,Note\t\tprevious\t3\n",
        ),
        (
            "search",
            "OXS1\tHELLO\tabcdef0123456789\tread_only\nOXS1\tSEARCH\tred\t\t50\t1000\t5000\n",
        ),
        (
            "measure",
            "OXS1\tHELLO\tabcdef0123456789\tread_only\nOXS1\tMEASURE\n",
        ),
        (
            "dump",
            "OXS1\tHELLO\tabcdef0123456789\tread_only\nOXS1\tDUMP\n",
        ),
        (
            "change",
            "OXS1\tHELLO\tabcdef0123456789\tdevelop\nOXS1\tRUN\nOXS1\tTEXT\tCREATE Item ItemNum=50.\nOXS1\tEND\nOXS1\tLOAD\nOXS1\tTEXT\tADD FIELD \"X\" OF \"Nope\" AS character\nOXS1\tEND\nOXS1\tROWS\tNope\t\t\t\tnext\t1\nOXS1\tQUIT\n",
        ),
    ];
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/agent");
    let write = std::env::var("OXS_WRITE_SEEDS").is_ok_and(|value| value == "1");
    for (name, input) in requests {
        let args = [
            "--df".to_string(),
            fixture("shop.df"),
            "--rows".into(),
            fixture("shop.rows"),
        ];
        let mut output = Vec::new();
        oxabl_schema_fake_avm::serve(&args, input.as_bytes(), &mut output);
        let decoded = oxabl_schema_link::decode_output(&output);
        assert!(
            decoded.replies > 0 && decoded.broken == 0,
            "{name}: {decoded:?}"
        );
        if write {
            std::fs::create_dir_all(&folder).must("a seed folder");
            std::fs::write(folder.join(name), &output).must("a seed");
        }
    }
    let decoded =
        oxabl_schema_link::decode_output(b"OXS1\tFIELD\tha\nOXS1\tok\t%zz\nnoise\nOXS1\tOK\t\t\n");
    assert_eq!((decoded.frames, decoded.broken, decoded.replies), (2, 1, 1));
    assert!(oxabl_schema_link::line_round_trip("tab\there %41 é\r\n"));
}

fn filtered(table: &str, filters: &[(&str, FilterOp, Option<&str>)]) -> RowQuery {
    RowQuery {
        table: table.into(),
        limit: 50,
        filters: filters
            .iter()
            .map(|(field, op, value)| RowFilter {
                field: (*field).into(),
                op: *op,
                value: value.map(str::to_string),
            })
            .collect(),
        ..RowQuery::default()
    }
}

/// The values of one column of a filtered page, and whether it was a scan.
fn column_of(link: &mut dyn Link, query: &RowQuery, column: &str) -> (Vec<String>, bool) {
    let page = link.rows(query, &Cancel::default()).must("a page");
    let at = page
        .fields
        .iter()
        .position(|f| f == column)
        .must("the column");
    let values = page
        .rows
        .iter()
        .map(|row| row.values[at].clone().unwrap_or_else(|| "?".into()))
        .collect();
    (values, page.scan)
}

#[test]
fn filters_use_an_index_when_one_answers_and_scan_the_rest() {
    use FilterOp::{Begins, Contains, Equals, Greater, Less, Unknown};
    let mut link = dial(&connection("filters", &[]));
    let mut check = |table: &str, filters: &[(&str, FilterOp, Option<&str>)], column: &str| {
        column_of(link.as_mut(), &filtered(table, filters), column)
    };
    let begins = check("Item", &[("Name", Begins, Some("b"))], "Name");
    assert_eq!(begins, (vec!["Bucket".to_string()], false));
    let words = check("Item", &[("Note", Contains, Some("red"))], "Name");
    assert_eq!(words.0, ["Drill", "Hammer", "Ladder"]);
    assert!(!words.1, "a word index answers contains");
    let price = check("Item", &[("Price", Greater, Some("10"))], "Name");
    assert_eq!(
        price,
        (vec!["Jack".into(), "Knife".into(), "Ladder".into()], true)
    );
    let both = check(
        "Item",
        &[("Note", Contains, Some("red")), ("Price", Less, Some("5"))],
        "Name",
    );
    assert_eq!(both.0, ["Drill"]);
    assert_eq!(
        check("Item", &[("Note", Unknown, None)], "Name").0,
        ["Mallet"]
    );
    let day = check("Visit", &[("Day", Equals, Some("2024-01-15"))], "Who");
    assert_eq!(day, (vec!["Bo".into(), "Cy".into()], false));
    assert_eq!(check("Visit", &[("Day", Unknown, None)], "Who").0, ["Eve"]);
    let element = check("Visit", &[("Score[2]", Equals, Some("7"))], "Who");
    assert_eq!(element.0.len(), 4);
    for (table, filter, why) in [
        (
            "Visit",
            ("Score", Equals, Some("7")),
            "Pick one element of Score",
        ),
        ("Item", ("Price", Begins, Some("1")), "Price is not text"),
        ("Visit", ("Day", Equals, Some("soon")), "Day holds dates"),
        (
            "Item",
            ("Nope", Equals, Some("1")),
            "There is no field Nope",
        ),
    ] {
        let refused = link.rows(&filtered(table, &[filter]), &Cancel::default());
        let text = format!("{refused:?}");
        assert!(text.contains(why), "{why}: {text}");
    }
}

#[test]
fn a_page_starts_at_a_row() {
    let mut link = dial(&connection("start", &[]));
    let all = link
        .rows(&query("Item", None, None, false), &Cancel::default())
        .must("a page");
    let chisel = all.rows[2].rowid.clone();
    let mut from = query("Item", None, None, false);
    from.start = Some(chisel.clone());
    from.limit = 2;
    let (names_from, next, previous) = names(link.as_mut(), &from);
    assert_eq!(names_from, ["Chisel", "Drill"]);
    assert!(next.is_some());
    assert_eq!(previous.as_deref(), Some(chisel.as_str()));
    let before = names(link.as_mut(), &query("Item", None, previous, true));
    assert_eq!(before.0, ["Anvil", "Bucket"]);
}

/// The connection of `connection`, run by a shell that writes `marker.starts` each time
/// the runtime starts and `marker.term` when a TERM reaches it before a KILL.
#[cfg(unix)]
fn watched(test: &str, extra: &[&str]) -> (Connection, PathBuf) {
    let mut watched = connection(test, extra);
    let marker = directory_of(test).join("marker");
    let script = "echo start >> \"$0.starts\"; trap 'sleep 0.2; echo TERM > \"$0.term\"; exit 0' TERM; \"$@\"";
    let mut command = vec!["sh".to_string(), "-c".into(), script.into()];
    command.push(marker.display().to_string());
    command.extend(watched.command);
    watched.command = command;
    (watched, marker)
}

#[cfg(unix)]
fn marked(marker: &std::path::Path, suffix: &str) -> String {
    let path = format!("{}.{suffix}", marker.display());
    std::fs::read_to_string(path).unwrap_or_default()
}

#[cfg(unix)]
fn cancel_after(cancel: &Cancel, wait: Duration) -> std::thread::JoinHandle<()> {
    let later = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        later.cancel();
    })
}

/// A runtime that is killed in the middle of a read can take the database down
/// with it, so it is asked to end first.
#[cfg(unix)]
#[test]
fn a_runtime_that_does_not_answer_a_cancel_is_asked_to_end_before_it_is_killed() {
    let (watched, marker) = watched("term", &["--fault", "slow@ROWS"]);
    let mut link = dial(&watched);
    let cancel = Cancel::default();
    let canceller = cancel_after(&cancel, Duration::from_millis(200));
    let asked = link.rows(&query("Item", None, None, false), &cancel);
    canceller.join().must("the canceller");
    assert_eq!(asked.map(|page| page.rows.len()), Err(LinkError::Cancelled));
    drop(link);
    assert_eq!(marked(&marker, "term").trim(), "TERM");
}

/// A page that is nearly done is let finish and its answer is dropped, so that no
/// runtime is ended and no new one starts for the next page.
#[cfg(unix)]
#[test]
fn a_cancelled_page_that_finishes_soon_keeps_the_runtime() {
    let (watched, marker) = watched("grace", &["--line-delay", "40"]);
    let mut link = dial(&watched);
    let cancel = Cancel::default();
    let canceller = cancel_after(&cancel, Duration::from_millis(100));
    let asked = link.rows(&query("Item", None, None, false), &cancel);
    canceller.join().must("the canceller");
    assert_eq!(asked.map(|page| page.rows.len()), Err(LinkError::Cancelled));
    let next = link.rows(&query("Item", None, None, false), &Cancel::default());
    assert!(next.is_ok(), "{next:?}");
    drop(link);
    assert_eq!(marked(&marker, "starts").lines().count(), 1);
    assert_eq!(marked(&marker, "term"), "");
}

/// A search has no short end to wait for: its runtime ends, so that no late answer reaches the
/// next request.
#[cfg(unix)]
#[test]
fn a_cancelled_search_ends_its_runtime_at_once() {
    let (watched, marker) = watched("search-end", &["--fault", "slow@SEARCH"]);
    let mut link = dial(&watched);
    let cancel = Cancel::default();
    let canceller = cancel_after(&cancel, Duration::from_millis(200));
    let search = SearchQuery {
        text: "red".into(),
        tables: Vec::new(),
        limit: 5,
    };
    let asked = link.search(&search, &cancel).map(|found| found.partial);
    canceller.join().must("the canceller");
    assert_eq!(asked, Err(LinkError::Cancelled));
    assert_eq!(marked(&marker, "term").trim(), "TERM");
}
