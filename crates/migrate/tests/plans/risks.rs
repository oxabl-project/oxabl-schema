use oxabl_schema_api::{ChangeKind, Migration, ObjectKind, SectionKind, StepAction};
use oxabl_schema_migrate::changes;

use super::*;

fn sequence(name: &str, lines: &str) -> String {
    format!("ADD SEQUENCE \"{name}\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n{lines}\n")
}

fn count(migration: &Migration, code: &str) -> usize {
    codes(migration).iter().filter(|c| **c == code).count()
}

#[test]
fn a_range_of_a_sequence_is_a_risk_only_when_it_gets_narrower() {
    let ranges = |from: &str, to: &str| {
        let migration = planned(&sequence("s", from), &sequence("s", to), &[]);
        count(&migration, "MG031")
    };
    assert_eq!(ranges("  MAX-VAL 100\n", "  MAX-VAL 200\n"), 0);
    assert_eq!(ranges("  MAX-VAL 200\n", "  MAX-VAL 100\n"), 1);
    assert_eq!(ranges("", "  MAX-VAL 100\n"), 1);
    assert_eq!(ranges("  MIN-VAL 1\n", "  MIN-VAL 5\n"), 1);
    assert_eq!(ranges("  MIN-VAL 5\n", "  MIN-VAL 1\n"), 0);
    let both = ranges(
        "  MIN-VAL 1\n  MAX-VAL 200\n",
        "  MIN-VAL 5\n  MAX-VAL 100\n",
    );
    assert_eq!(both, 1);
    let rename = [rename(ObjectKind::Sequence, None, "s", "t")];
    let migration = planned(
        &sequence("s", "  MAX-VAL 200\n"),
        &sequence("t", "  MAX-VAL 100\n"),
        &rename,
    );
    assert_eq!(codes(&migration), ["MG010", "MG031"]);
    let pre = section(&migration, SectionKind::PreDeploy);
    assert!(pre.contains("MAX-VAL 100"), "{}", migration.up);
    assert!(!pre.contains("RENAME"), "{pre}");
}

#[test]
fn a_decimal_field_warns_of_fewer_places_also_when_it_gets_narrower() {
    let decimals = |from: &str, to: &str| {
        let build = |extra: &str| [table("T", ""), field("T", "f", "decimal", 10, extra)].concat();
        let migration = planned(&build(from), &build(to), &[]);
        count(&migration, "MG030")
    };
    assert_eq!(decimals("", "  DECIMALS 10\n"), 0);
    assert_eq!(
        decimals("", "  DECIMALS 5\n"),
        0,
        "a field with no DECIMALS has none"
    );
    assert_eq!(decimals("", "  DECIMALS 0\n"), 0);
    let wide = "  MAX-WIDTH 30\n  DECIMALS 4\n";
    let narrow = "  MAX-WIDTH 20\n  DECIMALS 2\n";
    assert_eq!(decimals(wide, narrow), 1);
}

#[test]
fn a_narrower_width_is_a_risk() {
    let build = |width: u32| {
        let extra = format!("  MAX-WIDTH {width}\n");
        [table("T", ""), field("T", "f", CHARACTER, 10, &extra)].concat()
    };
    assert!(codes(&planned(&build(40), &build(20), &[])).contains(&"MG026"));
    assert!(!codes(&planned(&build(20), &build(40), &[])).contains(&"MG026"));
}

/// The title of the storage risk of `object`, of a change from `from` to `to`.
fn storage(from: &str, to: &str, object: &str) -> String {
    let migration = plan_of(&load(from), &load(to), &[]);
    let found = migration.risks.iter();
    let titles: Vec<&str> = found
        .filter(|r| r.code == "MG025" && r.object.name == object)
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(titles.len(), 1, "{:?}", migration.risks);
    titles[0].to_string()
}

fn lob(extra: &str) -> String {
    [table("T", ""), field("T", "f", "blob", 10, extra)].concat()
}

#[test]
fn a_change_of_storage_says_how_to_move_the_data() {
    let from = [
        table("T", ""),
        field("T", "f", INTEGER, 10, ""),
        index("T", "i", &[], &["f"]),
    ]
    .concat();
    let moved = from.replace("AREA \"Index\"", "AREA \"Other\"");
    let title = storage(&from, &moved, "i");
    assert!(title.contains("idxmove T.i Other"), "{title}");
    let pooled = [
        table("T", "  BUFFER-POOL \"Alternate\"\n"),
        field("T", "f", INTEGER, 10, ""),
        index("T", "i", &[], &["f"]),
    ]
    .concat();
    let sized = storage(
        &lob("  LOB-AREA \"Lobs\"\n  LOB-BYTES 100\n"),
        &lob("  LOB-AREA \"Lobs\"\n  LOB-BYTES 200\n"),
        "f",
    );
    for title in [storage(&from, &pooled, "T"), sized] {
        assert!(title.starts_with("The storage changes."), "{title}");
    }
}

#[test]
fn every_table_that_changes_its_area_gets_a_move() {
    let from = [
        table("A", ""),
        field("A", "f", INTEGER, 10, ""),
        table("B", ""),
        field("B", "f", INTEGER, 10, ""),
    ]
    .concat();
    let to = from.replace("AREA \"Data\"", "AREA \"Other\"");
    let migration = plan_of(&load(&from), &load(&to), &[]);
    let moved: Vec<&str> = (migration.steps.iter())
        .filter_map(|step| match &step.action {
            StepAction::Move { table, .. } => Some(table.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(moved, ["A", "B"]);
}

/// A side that says nothing about areas takes no part in them.
#[test]
fn a_target_with_no_areas_is_planned_without_storage() {
    let from = [table("T", ""), field("T", "f", INTEGER, 10, "")].concat();
    let to = [from.clone(), field("T", "g", INTEGER, 20, "")]
        .concat()
        .replace("  AREA \"Data\"\n", "");
    let migration = plan_of(&load(&from), &load(&to), &[]);
    assert!(migration.blockers.is_empty(), "{:?}", migration.blockers);
    assert!(migration.up.contains("ADD FIELD \"g\""), "{}", migration.up);
    assert!(!migration.up.contains("AREA"), "{}", migration.up);
}

#[test]
fn an_index_build_names_the_index_as_it_is_before_the_offline_step() {
    let build = |names: [&str; 2], flags: &[&str]| {
        [
            table("T", ""),
            field("T", "Id", INTEGER, 10, ""),
            field("T", "f", INTEGER, 20, ""),
            index("T", "p", &["PRIMARY"], &["Id"]),
            index("T", names[0], flags, &["f"]),
            index("T", names[1], flags, &["f", "Id"]),
        ]
        .concat()
    };
    let renames = [
        renamed(ObjectKind::Index, "a", "c"),
        renamed(ObjectKind::Index, "b", "d"),
    ];
    let from = build(["a", "b"], &["INACTIVE"]);
    let to = build(["c", "d"], &[]);
    let migration = planned(&from, &to, &renames);
    for (before, after) in [("a", "c"), ("b", "d")] {
        let risk = (migration.risks.iter())
            .find(|r| r.code == "MG005" && r.object.name == after)
            .unwrap_or_else(|| panic!("{after}: {:?}", migration.risks));
        let line = format!("idxactivate T.{before}.");
        assert!(risk.title.contains(&line), "{}", risk.title);
    }
}

const TRAILER: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

#[test]
fn a_delta_has_a_trailer_of_the_code_page_only_when_it_has_text() {
    let from = [table("T", ""), field("T", "f", INTEGER, 10, "")].concat();
    let to = [from.clone(), field("T", "g", INTEGER, 20, "")].concat();
    let (from, to) = (format!("{from}{TRAILER}"), format!("{to}{TRAILER}"));
    let migration = planned(&from, &to, &[]);
    for text in [&migration.up, &migration.sections[0].df] {
        assert!(text.contains("\nPSC\ncpstream=UTF-8\n"), "{text}");
    }
    let same = plan_of(&load(&from), &load(&from), &[]);
    assert_eq!(same.up, "");
}

#[test]
fn changes_say_what_each_object_was_and_is() {
    let from = [
        sequence("gone", ""),
        sequence("kept", ""),
        table("T", ""),
        field("T", "f", INTEGER, 10, ""),
    ]
    .concat();
    let to = [
        sequence("kept", "  MAX-VAL 9\n"),
        sequence("new", ""),
        table("T", "  BUFFER-POOL \"Alternate\"\n  LABEL \"Things\"\n"),
        field("T", "f", INTEGER, 10, ""),
    ]
    .concat();
    let found = changes(&load(&from), &load(&to), &[]);
    let of = |name: &str| {
        let object = found.objects.iter().find(|o| o.object.name == name);
        object.unwrap_or_else(|| panic!("{name}: {found:#?}"))
    };
    let texts = |name: &str| (of(name).old_df.is_some(), of(name).new_df.is_some());
    assert_eq!(texts("gone"), (true, false));
    assert_eq!(texts("new"), (false, true));
    assert_eq!(texts("kept"), (true, true));
    assert_eq!(of("kept").kind, Some(ChangeKind::Changed));
    let attributes: Vec<(&str, Option<&str>, bool)> = (of("T").attributes.iter())
        .map(|a| (a.keyword.as_str(), a.new.as_deref(), a.physical))
        .collect();
    assert_eq!(
        attributes,
        [
            ("LABEL", Some("\"Things\""), false),
            ("BUFFER-POOL", Some("\"Alternate\""), true)
        ]
    );
}

#[test]
fn a_rename_that_cannot_apply_is_named_by_its_place_in_the_list() {
    let from = [table("T", ""), field("T", "a", INTEGER, 10, "")].concat();
    let renames = [
        renamed(ObjectKind::Field, "a", "b"),
        renamed(ObjectKind::Field, "nope", "c"),
    ];
    let to = [table("T", ""), field("T", "b", INTEGER, 10, "")].concat();
    let problems = changes(&load(&from), &load(&to), &renames).problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("line 2:"), "{problems:?}");
}

/// OpenEdge refuses these names, so they must not reach a script or a step.
#[test]
fn a_name_that_openedge_refuses_is_a_blocker() {
    let blockers = |name: &str| {
        let from = [table("T", ""), field("T", "f", INTEGER, 10, "")].concat();
        let to = [from.clone(), field("T", name, INTEGER, 20, "")].concat();
        let found = plan_of(&load(&from), &load(&to), &[]).blockers;
        let refused = format!("OpenEdge does not allow the name {name:?}");
        found.contains(&refused)
    };
    let longest = "n".repeat(32);
    for name in ["a1#$%&-_", longest.as_str()] {
        assert!(!blockers(name), "{name}");
    }
    let long = "n".repeat(33);
    for name in ["1a", "_a", "a.b", "a/b", long.as_str()] {
        assert!(blockers(name), "{name}");
    }
    let from = sequence("s", "");
    let to = [from.clone(), sequence("1s", "")].concat();
    let found = plan_of(&load(&from), &load(&to), &[]).blockers;
    assert_eq!(found, ["OpenEdge does not allow the name \"1s\""]);
}

/// The widths that OpenEdge gives, as a dump spells them out; `openedge.rs` checks the rule
/// against a runtime. Each row: the type, the lines of its field, and the width.
const WIDTHS: &[(&str, &str, u32)] = &[
    ("character", "", 16),
    ("character", "  EXTENT 3\n", 54),
    ("raw", "", 16),
    ("integer", "", 4),
    ("integer", "  EXTENT 3\n", 42),
    ("integer", "  EXTENT 0\n", 4),
    ("int64", "", 8),
    ("int64", "  EXTENT 2\n", 28),
    ("decimal", "  DECIMALS 2\n", 17),
    ("decimal", "  DECIMALS 2\n  EXTENT 2\n", 32),
    ("logical", "", 1),
    ("logical", "  EXTENT 2\n", 16),
    ("date", "", 4),
    ("date", "  EXTENT 2\n", 36),
    ("datetime", "", 8),
    ("datetime", "  EXTENT 2\n", 20),
    ("datetime-tz", "", 12),
    ("recid", "", 8),
];

fn widths(table_name: &str, extra: impl Fn(usize) -> String) -> String {
    let mut text = table(table_name, "");
    for (at, (kind, lines, _)) in WIDTHS.iter().enumerate() {
        let order = u32::try_from(at).map_or(0, |at| (at + 1) * 10);
        let format = match *kind {
            "raw" => "  FORMAT \"x(8)\"\n",
            "recid" => "  FORMAT \">>>>>>9\"\n",
            "datetime" => "  FORMAT \"99/99/9999 HH:MM:SS.SSS\"\n",
            "datetime-tz" => "  FORMAT \"99/99/9999 HH:MM:SS.SSS+HH:MM\"\n",
            _ => "",
        };
        let name = format!("f{at}");
        let lines = format!("{format}{lines}{}", extra(at));
        text.push_str(&field(table_name, &name, kind, order, &lines));
    }
    text
}

#[test]
fn a_width_that_openedge_gives_is_no_change_in_either_direction() {
    let bare = load(&widths("T", |_| String::new()));
    let spelled = load(&widths("U", |at| format!("  MAX-WIDTH {}\n", WIDTHS[at].2)));
    let renames = [rename(ObjectKind::Table, None, "U", "T")];
    let found = changes(&spelled, &bare, &renames).objects;
    assert!(found.iter().all(|o| o.members.is_empty()), "{found:#?}");
    let renames = [rename(ObjectKind::Table, None, "T", "U")];
    let found = changes(&bare, &spelled, &renames).objects;
    assert!(found.iter().all(|o| o.members.is_empty()), "{found:#?}");
}

#[test]
fn a_renamed_field_keeps_the_width_that_openedge_gave_it() {
    let from = [
        table("T", ""),
        field("T", "a", INTEGER, 10, "  MAX-WIDTH 4\n"),
    ]
    .concat();
    let to = [table("T", ""), field("T", "b", INTEGER, 10, "")].concat();
    let renames = [renamed(ObjectKind::Field, "a", "b")];
    let migration = plan_of(&load(&from), &load(&to), &renames);
    assert!(!migration.up.contains("MAX-WIDTH"), "{}", migration.up);
}

#[test]
fn a_field_that_loses_the_settings_of_a_large_object_gets_its_own_width_back() {
    let build = |extra: &str| [table("T", ""), field("T", "f", CHARACTER, 10, extra)].concat();
    let large =
        build("  MAX-WIDTH 20\n  LOB-AREA \"Data\"\n  LOB-BYTES 104857600\n  LOB-SIZE 100M\n");
    let migration = plan_of(&load(&large), &load(&build("  MAX-WIDTH 20\n")), &[]);
    assert_eq!(migration.blockers, Vec::<String>::new());
    assert!(
        migration.up.contains("  MAX-WIDTH 20\n"),
        "{}",
        migration.up
    );
    assert!(!migration.up.contains("LOB-"), "{}", migration.up);
}

#[test]
fn another_width_or_format_is_a_change() {
    let changed = |from: &str, to: &str| {
        let build = |extra: &str| [table("T", ""), field("T", "f", CHARACTER, 10, extra)].concat();
        let found = changes(&load(&build(from)), &load(&build(to)), &[]);
        let members = found.objects.iter().flat_map(|o| &o.members);
        let keywords = members.flat_map(|m| &m.attributes);
        keywords.map(|a| a.keyword.clone()).collect::<Vec<_>>()
    };
    assert_eq!(changed("", "  MAX-WIDTH 40\n"), ["MAX-WIDTH"]);
    assert_eq!(changed("  MAX-WIDTH 40\n", ""), ["MAX-WIDTH"]);
    assert_eq!(changed("  LABEL \"A\"\n", "  LABEL \"B\"\n"), ["LABEL"]);
}

/// A table `T` with the field `f` in the type and the extent that `extra` gives.
fn typed(kind: &str, extra: &str) -> String {
    [table("T", ""), field("T", "f", kind, 10, extra)].concat()
}

/// A copy that the new field cannot hold whole is data loss, and the old values go to a file first.
#[test]
fn a_copy_that_keeps_less_than_the_old_field_holds_is_data_loss() {
    let lossy = |from: String, to: String| {
        let migration = planned(&from, &to, &[]);
        let risk = migration.risks.iter().find(|risk| risk.code == "MG032");
        let title = risk.map(|risk| risk.title.clone());
        (title, script_names(&migration).contains(&"export-t-f"))
    };
    let extent = |count: u32| format!("  EXTENT {count}\n");
    let (title, exported) = lossy(typed("decimal", &extent(10)), typed("decimal", &extent(3)));
    assert!(exported);
    assert!(title.is_some_and(|t| t.contains("the elements 4 to 10")));
    let (title, exported) = lossy(typed("decimal", &extent(10)), typed("decimal", ""));
    assert!(exported);
    assert!(title.is_some_and(|t| t.contains("the elements 2 to 10")));
    let (title, exported) = lossy(typed("decimal", ""), typed(INTEGER, ""));
    assert!(exported);
    assert!(title.is_some_and(|t| t.contains("the decimal places")));
    let places = |count: u32, extent: u32| format!("  DECIMALS {count}\n  EXTENT {extent}\n");
    let (title, exported) = lossy(
        typed("decimal", &places(10, 3)),
        typed("decimal", &places(2, 5)),
    );
    assert!(exported);
    assert!(title.is_some_and(|t| t.contains("the decimal places beyond 2")));
    let (title, exported) = lossy(
        typed("decimal", "  DECIMALS 3\n"),
        typed("decimal", "  DECIMALS 1\n"),
    );
    assert!(
        !exported && title.is_none(),
        "a change in place has no copy"
    );
    let (title, exported) = lossy(typed("datetime", ""), typed("date", ""));
    assert!(exported);
    assert!(title.is_some_and(|t| t.contains("the time")));
}

#[test]
fn a_copy_that_keeps_everything_is_a_caution() {
    let extent = |count: u32| format!("  EXTENT {count}\n");
    let pairs = [
        (typed(INTEGER, ""), typed("decimal", "")),
        (typed(CHARACTER, &extent(3)), typed(CHARACTER, &extent(5))),
        (typed(CHARACTER, ""), typed(INTEGER, "")),
        (typed("decimal", ""), typed(CHARACTER, "")),
        (typed("date", ""), typed("datetime", "")),
        (typed(CHARACTER, ""), typed(CHARACTER, &extent(2))),
        (typed(CHARACTER, &extent(1)), typed(CHARACTER, "")),
        (typed(INTEGER, &extent(3)), typed("decimal", &extent(3))),
        (
            typed("decimal", "  DECIMALS 2\n"),
            typed("decimal", "  DECIMALS 2\n  EXTENT 2\n"),
        ),
    ];
    for (from, to) in pairs {
        let migration = planned(&from, &to, &[]);
        let found = codes(&migration);
        assert!(!found.contains(&"MG032"), "{found:?}");
        assert!(
            found.contains(&"MG015") || found.contains(&"MG018"),
            "{found:?}"
        );
        assert_eq!(script_names(&migration), ["copy-t-f"]);
    }
}

#[test]
fn a_copy_of_text_names_the_format_that_it_reads() {
    let risk = |to: &str| {
        let migration = planned(&typed(CHARACTER, ""), &typed(to, ""), &[]);
        let abl = script(&migration, "copy-t-f").to_string();
        let title = migration.risks.iter().find(|r| r.code == "MG015");
        (abl, title.map(|r| r.title.clone()).unwrap_or_default())
    };
    let (abl, title) = risk("date");
    assert!(abl.contains("INITIAL \"mdy\""), "{abl}");
    assert!(title.contains("month, day, year"), "{title}");
    assert!(title.contains("fewer than four digits"), "{title}");
    assert!(title.contains("stops at a date with a time"), "{title}");
    let (_, title) = risk("datetime");
    assert!(title.contains("fewer than four digits"), "{title}");
    assert!(!title.contains("with a time"), "{title}");
    assert!(title.contains("stops at a time zone"), "{title}");
    let (_, title) = risk("datetime-tz");
    assert!(!title.contains("time zone"), "{title}");
    let (abl, title) = risk("decimal");
    assert!(abl.contains("INITIAL \"AMERICAN\""), "{abl}");
    assert!(
        title.contains("1,234.5") && title.contains("1.5 for an integer"),
        "{title}"
    );
    let migration = planned(&typed("decimal", ""), &typed(CHARACTER, ""), &[]);
    let abl = script(&migration, "copy-t-f");
    assert!(!abl.contains("cNumberFormat") && !abl.contains("cDateFormat"));
}
