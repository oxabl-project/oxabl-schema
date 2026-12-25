use oxabl_schema_api::{MigrationScript, ObjectKind, ScriptPhase, VersionRef};
use oxabl_schema_migrate::{Side, bundle, plan};

use super::*;

/// The `WHERE`-free lines of a check that order the rows and build their key.
fn lines<'a>(abl: &'a str, starts: &str) -> Vec<&'a str> {
    let found = abl.lines().map(str::trim);
    found.filter(|line| line.starts_with(starts)).collect()
}

/// A unique check orders text with no case by `CAPS`, and every other value as it is.
#[test]
fn a_unique_check_reads_each_part_of_the_key_under_its_name_of_the_moment() {
    let kept = [
        table("T", ""),
        field("T", "Num", INTEGER, 10, ""),
        field("T", "Tag", CHARACTER, 20, "  CASE-SENSITIVE\n"),
    ]
    .concat();
    let to = [
        kept.clone(),
        field("T", "First", CHARACTER, 30, ""),
        field("T", "Second", CHARACTER, 40, ""),
        index("T", "u", &["UNIQUE"], &["Second", "Num", "Tag"]),
    ]
    .concat();
    let migration = planned(&kept, &to, &[]);
    let abl = script(&migration, "check-t-u");
    assert_eq!(
        lines(abl, "FOR EACH T"),
        ["FOR EACH T NO-LOCK BY CAPS(T.Second) BY T.Num BY T.Tag:"]
    );
    assert_eq!(
        lines(abl, "cKey = "),
        ["cKey = CAPS(T.Second) + CHR(1) + STRING(T.Num) + CHR(1) + STRING(T.Tag)."]
    );
}

#[test]
fn a_unique_check_is_not_written_over_data_that_no_script_can_read_yet() {
    let from = [table("T", ""), field("T", "Day", "date", 10, "")].concat();
    let to = [
        table("T", ""),
        field("T", "Day", INTEGER, 10, ""),
        index("T", "u", &["UNIQUE"], &["Day"]),
    ]
    .concat();
    let migration = planned(&from, &to, &[]);
    assert_eq!(script_names(&migration), ["export-t-day"]);
}

/// Two fields that swap names have no order of renames, so the plan has a blocker and no
/// steps: no script may name a field that no step adds.
#[test]
fn a_blocked_plan_names_no_field_that_is_not_there() {
    let from = [
        table("T", ""),
        field("T", "A", CHARACTER, 10, ""),
        field("T", "B", CHARACTER, 20, ""),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "B", CHARACTER, 10, ""),
        field("T", "A", CHARACTER, 20, ""),
        field("T", "N", CHARACTER, 30, ""),
        index("T", "u", &["UNIQUE"], &["N"]),
    ]
    .concat();
    let renames = [
        renamed(ObjectKind::Field, "A", "B"),
        renamed(ObjectKind::Field, "B", "A"),
    ];
    let migration = plan_of(&load(&from), &load(&to), &renames);
    assert!(!migration.blockers.is_empty());
    assert!(migration.sections.is_empty(), "{}", migration.up);
    assert_eq!(script_names(&migration), Vec::<&str>::new());
    assert!(
        !codes(&migration).contains(&"MG000"),
        "{:?}",
        migration.risks
    );
}

/// Each case: the field before and after, and the values that the width script finds.
#[test]
fn a_width_script_lists_the_values_that_a_narrower_field_refuses() {
    let width_of = |from: &str, to: &str| {
        let build = |extra: &str| [table("T", ""), field("T", "f", CHARACTER, 10, extra)].concat();
        let migration = planned(&build(from), &build(to), &[]);
        let found = migration.scripts.iter().find(|s| s.name == "width-t-f");
        found.map_or(Vec::new(), |s| {
            let tests = lines(&s.abl, "IF LENGTH");
            tests.iter().map(|line| line.to_string()).collect()
        })
    };
    let test = |limit: u32| vec![format!("IF LENGTH(T.f) > {limit} THEN")];
    let wide = "  MAX-WIDTH 40\n";
    let narrow = "  MAX-WIDTH 20\n";
    assert_eq!(width_of(wide, narrow), test(20));
    assert_eq!(width_of(narrow, wide), Vec::<String>::new());
    let labelled = format!("{wide}  LABEL \"F\"\n");
    assert_eq!(width_of(wide, &labelled), Vec::<String>::new());
    let long = "  FORMAT \"x(30)\"\n  MAX-WIDTH 40\n";
    let short = "  FORMAT \"x(12)\"\n  MAX-WIDTH 40\n";
    assert_eq!(width_of(long, short), test(12));
}

#[test]
fn an_extent_of_zero_is_no_extent() {
    let from = [
        table("T", ""),
        field("T", "f", CHARACTER, 10, "  EXTENT 0\n"),
    ]
    .concat();
    let to = [table("T", ""), field("T", "f", INTEGER, 10, "  EXTENT 0\n")].concat();
    let migration = planned(&from, &to, &[]);
    let abl = script(&migration, "copy-t-f");
    assert!(
        !abl.contains("extent") && !abl.contains("DO iElement"),
        "{abl}"
    );
    let risk = migration.risks.iter().find(|r| r.code == "MG015");
    let title = risk.map_or("", |r| r.title.as_str());
    assert!(title.starts_with("character to integer."), "{title}");
}

#[test]
fn a_mandatory_field_with_no_initial_value_is_filled_with_a_plain_one() {
    let values = [
        (CHARACTER, "\"\""),
        (INTEGER, "0"),
        ("int64", "0"),
        ("decimal", "0"),
        ("logical", "NO"),
    ];
    for (kind, value) in values {
        let build = |extra: &str| [table("T", ""), field("T", "f", kind, 10, extra)].concat();
        let migration = planned(
            &build("  INITIAL ?\n"),
            &build("  INITIAL ?\n  MANDATORY\n"),
            &[],
        );
        let abl = script(&migration, "fill-t-f");
        let line = format!("bWrite.f = {value}.");
        assert!(abl.contains(&line), "{kind}: {abl}");
    }
}

/// A dropped table: its name, and its `DUMP-NAME`.
fn dumped(name: &str, dump: &str) -> String {
    [
        table(name, &format!("  DUMP-NAME \"{dump}\"\n")),
        field(name, "Id", INTEGER, 10, ""),
    ]
    .concat()
}

#[test]
fn an_export_takes_the_dump_name_only_when_it_is_a_plain_file_name() {
    let long = "x".repeat(65);
    let just = "y".repeat(64);
    let cases = [
        ("A", "cust_hist-1", "cust_hist-1.d"),
        ("B", "", "B.d"),
        ("C", "two words", "C.d"),
        ("D", "name.ext", "D.d"),
        ("E", long.as_str(), "E.d"),
        ("F", just.as_str(), &format!("{just}.d")),
    ];
    let from: String = cases.iter().map(|(n, dump, _)| dumped(n, dump)).collect();
    let migration = planned(&from, "", &[]);
    for (name, _, file) in cases {
        let abl = script(&migration, &format!("export-{}", name.to_lowercase()));
        let line = format!("OUTPUT STREAM sOut TO VALUE(\"{file}\").");
        assert!(abl.contains(&line), "{name}: {abl}");
    }
}

#[test]
fn an_export_of_a_field_is_keyed_by_the_primary_index_in_a_plain_file() {
    let from = [
        table("T", ""),
        field("T", "Code", CHARACTER, 10, ""),
        field("T", "Id", INTEGER, 20, ""),
        field("T", "a_b$c", CHARACTER, 30, ""),
        index("T", "c", &[], &["Code"]),
        index("T", "p", &["PRIMARY"], &["Id"]),
    ]
    .concat();
    let to = from.replace(&field("T", "a_b$c", CHARACTER, 30, ""), "");
    let migration = planned(&from, &to, &[]);
    let abl = script(&migration, "export-t-a-b-c");
    assert!(abl.contains("TO VALUE(\"T-a_b_c.d\")."), "{abl}");
    assert!(abl.contains("EXPORT STREAM sOut T.Id T.a_b$c."), "{abl}");
}

/// The loader takes a word index that says `PRIMARY`, but its words name no row.
#[test]
fn an_export_is_keyed_by_the_row_when_the_primary_index_is_a_word_index() {
    let from = [
        table("T", ""),
        field("T", "Note", CHARACTER, 10, ""),
        field("T", "Gone", CHARACTER, 20, ""),
        index("T", "w", &["PRIMARY", "WORD"], &["Note"]),
    ]
    .concat();
    let to = from.replace(&field("T", "Gone", CHARACTER, 20, ""), "");
    let migration = planned(&from, &to, &[]);
    let abl = script(&migration, "export-t-gone");
    assert!(
        abl.contains("EXPORT STREAM sOut STRING(ROWID(T)) T.Gone."),
        "{abl}"
    );
}

/// A temporary name is free, also when the obvious one is a field or is the name itself.
#[test]
fn a_copy_goes_to_a_field_with_a_free_name() {
    let long = format!("{}-mig", "n".repeat(28));
    let taken = [("Price", "Price-mig"), (long.as_str(), "")];
    for (name, other) in taken {
        let build = |kind: &str| {
            let mut text = [table("T", ""), field("T", name, kind, 10, "")].concat();
            if !other.is_empty() {
                text.push_str(&field("T", other, CHARACTER, 20, ""));
            }
            text
        };
        let migration = planned(&build(INTEGER), &build(CHARACTER), &[]);
        let abl = script(&migration, &migration.scripts[0].name);
        let stem: String = name.chars().take(27).collect();
        assert!(abl.contains(&format!("bWrite.{stem}-mig2 = ")), "{abl}");
    }
}

#[test]
fn the_new_programs_go_out_ahead_of_a_script_that_runs_after_the_load() {
    let from = [table("T", ""), field("T", "f", INTEGER, 10, "")].concat();
    let to = [from.clone(), field("T", "g", INTEGER, 20, "")].concat();
    let mine = |name: &str, phase| MigrationScript {
        name: name.to_string(),
        phase,
        abl: "/* mine */".to_string(),
        generated: false,
    };
    let (a, b) = (load(&from), load(&to));
    let side = |image| Side {
        name: &VersionRef::Empty,
        image,
    };
    let given = [
        mine("first", ScriptPhase::Before),
        mine("last", ScriptPhase::After),
    ];
    let migration = plan(side(&a), side(&b), &[], &given);
    let files = bundle(&migration);
    let readme = &files[0].text;
    let at = |text: &str| {
        let found = readme.find(text);
        found.unwrap_or_else(|| panic!("{text}: {readme}"))
    };
    assert!(at("first.p") < at("Deploy the new programs."), "{readme}");
    assert!(at("Deploy the new programs.") < at("last.p"), "{readme}");
}
