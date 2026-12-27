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
        let line = format!("cFile = \"{file}\".");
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
    assert!(abl.contains("cFile = \"T-a_b_c.d\"."), "{abl}");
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

/// The clients write the old field until they stop, so the copy runs again once they have.
#[test]
fn a_copy_runs_again_as_the_first_step_after_the_clients_stop() {
    let build = |kind: &str| [table("T", ""), field("T", "f", kind, 10, "")].concat();
    let migration = planned(&build(CHARACTER), &build(INTEGER), &[]);
    let names: Vec<&str> = migration.steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Load the pre-deploy section",
            "Run copy-t-f",
            "Run copy-t-f again",
            "Load the offline section"
        ]
    );
    let files = bundle(&migration);
    let readme = &files[0].text;
    let at = |text: &str| {
        readme
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {readme}"))
    };
    assert!(at("Run `during/01-copy-t-f.p`.") < at("Deploy the new programs."));
    assert!(at("Deploy the new programs.") < at("Stop the clients."));
    assert!(at("Stop the clients.") < at("Run `during/01-copy-t-f.p` again."));
    assert!(at("again.") < at("Load `4-offline.df`"));
    assert_eq!(readme.matches("Stop the clients.").count(), 1, "{readme}");
}

/// A table that the post-deploy section drops has its export run again as the last step before
/// that load, with the clients still running.
#[test]
fn the_export_of_a_table_that_is_dropped_online_runs_again_before_the_post_deploy_load() {
    let from = [
        table("Gone", ""),
        field("Gone", "f", CHARACTER, 10, ""),
        table("T", ""),
        field("T", "f", CHARACTER, 10, ""),
    ]
    .concat();
    let to = [table("T", ""), field("T", "f", CHARACTER, 10, "")].concat();
    let migration = planned(&from, &to, &[]);
    let names: Vec<&str> = migration.steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Run export-gone",
            "Run export-gone again",
            "Load the post-deploy section"
        ]
    );
    let readme = &bundle(&migration)[0].text;
    let at = |text: &str| {
        readme
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {readme}"))
    };
    assert!(at("Run `before/01-export-gone.p`.") < at("Deploy the new programs."));
    assert!(at("Deploy the new programs.") < at("Run `before/01-export-gone.p` again."));
    assert!(at("again.") < at("Load `3-post-deploy.df`"));
    assert!(!readme.contains("Stop the clients"), "{readme}");
}

#[test]
fn a_plan_with_no_copy_has_no_second_run() {
    let build = |extra: &str| [table("T", ""), field("T", "f", CHARACTER, 10, extra)].concat();
    let migration = planned(&build(""), &build("  MANDATORY\n"), &[]);
    assert!(migration.steps.iter().all(|s| !s.name.ends_with(" again")));
    let readme = &bundle(&migration)[0].text;
    assert!(!readme.contains("again"), "{readme}");
}

/// The copy of a changed field is written for every name of both sides, so a
/// name that OpenEdge refuses on the old side of a rename reaches no script.
#[test]
fn a_bad_name_on_the_old_side_of_a_renamed_table_is_a_blocker_and_in_no_script() {
    let bad = "ItemNum. MESSAGE 'injected'. MESSAGE 1";
    let from = [
        table("Item", ""),
        field("Item", "Key", INTEGER, 10, ""),
        field("Item", bad, CHARACTER, 20, ""),
    ]
    .concat();
    let to = [table("Thing", ""), field("Thing", "Key", INTEGER, 10, "")].concat();
    let hint = rename(ObjectKind::Table, None, "Item", "Thing");
    let migration = plan_of(&load(&from), &load(&to), &[hint]);
    assert!(
        migration.blockers.iter().any(|b| b.contains("injected")),
        "{:?}",
        migration.blockers
    );
    for script in &migration.scripts {
        assert!(!script.abl.contains("injected"), "{}", script.abl);
    }
}

#[test]
fn a_bad_name_on_the_old_side_of_a_renamed_sequence_or_field_is_a_blocker() {
    let bad = "S. QUIT";
    let seq = |name: &str| format!("ADD SEQUENCE \"{name}\"\n  INITIAL 1\n  INCREMENT 1\n\n");
    let hint = rename(ObjectKind::Sequence, None, bad, "s");
    let migration = plan_of(&load(&seq(bad)), &load(&seq("s")), &[hint]);
    assert!(
        migration.blockers.iter().any(|b| b.contains("QUIT")),
        "{:?}",
        migration.blockers
    );
    let from = [table("T", ""), field("T", bad, CHARACTER, 10, "")].concat();
    let to = [table("T", ""), field("T", "f", CHARACTER, 10, "")].concat();
    let hint = renamed(ObjectKind::Field, bad, "f");
    let migration = plan_of(&load(&from), &load(&to), &[hint]);
    assert!(
        migration.blockers.iter().any(|b| b.contains("QUIT")),
        "{:?}",
        migration.blockers
    );
}

/// A script reads the rows of one tenant, so a table with tenants gets no script.
#[test]
fn a_table_with_tenants_blocks_a_plan_that_needs_a_script_on_it() {
    let build = |kind: &str, tenants: &str| {
        let head = format!("ADD TABLE \"T\"\n  AREA \"Data\"\n{tenants}\n");
        [head, field("T", "f", kind, 10, "")].concat()
    };
    let tenants = "  MULTITENANT yes\n";
    let blocked = plan_of(
        &load(&build(CHARACTER, tenants)),
        &load(&build(INTEGER, tenants)),
        &[],
    );
    assert!(
        blocked.blockers.iter().any(|b| b.contains("tenants")),
        "{:?}",
        blocked.blockers
    );
    let free = plan_of(
        &load(&build(CHARACTER, "")),
        &load(&build(INTEGER, "")),
        &[],
    );
    assert!(free.blockers.is_empty(), "{:?}", free.blockers);
    let plain = plan_of(
        &load(&build(CHARACTER, tenants)),
        &load(&build(CHARACTER, tenants)),
        &[],
    );
    assert!(plain.blockers.is_empty(), "{:?}", plain.blockers);
}

/// The guard that stops a copy before it changes a value, for each type that text can become.
#[test]
fn a_copy_of_text_stops_at_a_value_that_the_new_type_would_change() {
    let build = |kind: &str| [table("T", ""), field("T", "f", kind, 10, "")].concat();
    let copy = |kind: &str| {
        let migration = planned(&build(CHARACTER), &build(kind), &[]);
        script(&migration, "copy-t-f").to_string()
    };
    let places = |abl: &str, rule: &str| {
        abl.contains(&format!(
            ", SESSION:NUMERIC-DECIMAL-POINT) {rule} AND groupsOk("
        ))
    };
    for kind in [INTEGER, "int64"] {
        let abl = copy(kind);
        assert!(places(&abl, "= 0"), "{kind}: {abl}");
        assert!(!places(&abl, "<= iPlaces"), "{kind}: {abl}");
    }
    let decimal = copy("decimal");
    assert!(places(&decimal, "<= iPlaces"), "{decimal}");
    // A second run knows a copied row by the value that the field keeps, not by the text.
    assert!(decimal.contains("ROUND(vNew, iPlaces) = "), "{decimal}");
    let one_word = |abl: &str| abl.contains("NUM-ENTRIES(cText, \" \") = 1");
    assert!(one_word(&copy("date")));
    assert!(!one_word(&copy("datetime")));
    // The day that the text says is the day that is kept, whatever the conversion makes of it.
    for kind in ["date", "datetime", "datetime-tz"] {
        let abl = copy(kind);
        assert!(
            abl.contains("dayOf(cText, cDateFormat) = "),
            "{kind}: {abl}"
        );
        assert!(abl.contains("FUNCTION dayOf"), "{kind}: {abl}");
    }
    let stops_at_a_zone = |kind: &str| copy(kind).contains("NOT hasZone(cText)");
    assert!(stops_at_a_zone("datetime") && !stops_at_a_zone("datetime-tz"));
    assert!(!copy(INTEGER).contains("dayOf"));
}
