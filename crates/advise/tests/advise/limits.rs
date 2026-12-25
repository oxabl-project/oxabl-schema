//! Each rule of the schema at its limit: one step below it says nothing, the limit itself speaks.

use oxabl_schema_api::{Edit, Finding, ObjectKind};

use crate::common::{Df, schema_findings};

const INT: &str = "  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  MAX-WIDTH 4";
const KEY: &str = "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY";

fn of_code(df: &Df, code: &str) -> Vec<Finding> {
    let found = schema_findings(&df.image());
    found
        .into_iter()
        .filter(|finding| finding.code == code)
        .collect()
}

/// The notes of the findings with `code`, one line each.
fn notes(df: &Df, code: &str) -> Vec<String> {
    let found = of_code(df, code);
    found
        .into_iter()
        .map(|finding| {
            let at = finding.object.map(|o| o.name).unwrap_or_default();
            format!("{at}: {}", finding.advice)
        })
        .collect()
}

fn table_of(fields: usize) -> Df {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    for number in 0..fields {
        df.field("T", &format!("F{number}"), "integer", INT);
    }
    df.index("T", "Pk", KEY, &["F0"]);
    df
}

#[test]
fn a_table_is_too_wide_past_500_fields_and_past_1000() {
    for (fields, code, note) in [
        (500, "", ""),
        (501, "FD002", "It has 501."),
        (1_000, "FD002", "It has 1000."),
        (1_001, "FD001", "It has 1001."),
    ] {
        let df = table_of(fields);
        for rule in ["FD001", "FD002"] {
            let found = notes(&df, rule);
            if rule == code {
                assert_eq!(found.len(), 1, "{fields} {rule}");
                assert!(found[0].contains(note), "{fields} {rule}: {found:?}");
            } else {
                assert!(found.is_empty(), "{fields} {rule}: {found:?}");
            }
        }
    }
}

fn indexed(real: usize, with_default: bool) -> Df {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    df.field("T", "A", "integer", INT);
    if with_default {
        df.index("T", "default", "  AREA \"Idx\"\n  PRIMARY", &["A"]);
    }
    for number in 0..real {
        let unique = if number == 0 { "\n  UNIQUE" } else { "" };
        df.index(
            "T",
            &format!("I{number}"),
            &format!("  AREA \"Idx\"{unique}"),
            &["A"],
        );
    }
    df
}

#[test]
fn a_table_has_too_many_indexes_past_twelve_and_the_default_one_does_not_count() {
    assert!(notes(&indexed(12, false), "IX002").is_empty());
    assert!(notes(&indexed(12, true), "IX002").is_empty());
    let found = notes(&indexed(13, true), "IX002");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("It has 13."), "{found:?}");
}

#[test]
fn a_table_with_only_the_default_index_has_no_index_and_no_unique_one() {
    let only_default = indexed(0, true);
    assert_eq!(notes(&only_default, "IX006").len(), 1);
    assert!(notes(&only_default, "IX004").is_empty());
    assert!(notes(&only_default, "IX005").is_empty());
    let with_real = indexed(1, true);
    assert!(notes(&with_real, "IX006").is_empty());
    assert!(notes(&with_real, "IX005").is_empty());
}

#[test]
fn an_index_has_too_many_parts_past_sixteen() {
    for (parts, raised) in [(16, false), (17, true)] {
        let mut df = Df::default();
        df.table("T", "  AREA \"Data\"");
        let names: Vec<String> = (0..parts).map(|n| format!("P{n}")).collect();
        for name in &names {
            df.field("T", name, "integer", INT);
        }
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        df.index("T", "Wide", KEY, &refs);
        assert_eq!(notes(&df, "IX009").len(), usize::from(raised), "{parts}");
    }
}

/// A key of one text field and one field of `kind`, which is `bytes` of the 1,600 bytes that an
/// entry may hold, less the two bytes that each part adds.
fn entry_of(kind: &str, format: &str, kind_bytes: u64, total: u64) -> Df {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    let width = total - kind_bytes - 4;
    df.field(
        "T",
        "Name",
        "character",
        &format!("  FORMAT \"x(8)\"\n  INITIAL \"\"\n  MAX-WIDTH {width}"),
    );
    df.field(
        "T",
        "Other",
        kind,
        &format!("  FORMAT \"{format}\"\n  MAX-WIDTH 4"),
    );
    df.index("T", "Both", KEY, &["Name", "Other"]);
    df
}

#[test]
fn an_entry_is_too_big_from_1600_bytes_and_each_type_has_its_size() {
    for (kind, format, bytes) in [
        ("integer", "->,>>>,>>9", 5),
        ("int64", "->,>>>,>>9", 9),
        ("recid", ">>>>>>9", 9),
        ("decimal", "->>,>>9.99", 10),
        ("date", "99/99/99", 5),
        ("datetime", "99/99/9999 HH:MM:SS.SSS", 9),
        ("datetime-tz", "99/99/9999 HH:MM:SS.SSS+HH:MM", 13),
        ("logical", "yes/no", 2),
    ] {
        let below = notes(&entry_of(kind, format, bytes, 1_599), "IX010");
        assert!(below.is_empty(), "{kind}: {below:?}");
        let at = notes(&entry_of(kind, format, bytes, 1_600), "IX010");
        assert_eq!(at.len(), 1, "{kind}");
        assert!(at[0].contains("An entry may reach 1600 bytes."), "{at:?}");
    }
}

#[test]
fn a_text_part_counts_its_maximum_width_or_else_its_format() {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    df.field(
        "T",
        "Wide",
        "character",
        "  FORMAT \"x(1598)\"\n  INITIAL \"\"",
    );
    df.index("T", "Pk", KEY, &["Wide"]);
    assert_eq!(notes(&df, "IX010").len(), 1);
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    df.field(
        "T",
        "Narrow",
        "character",
        "  FORMAT \"x(1597)\"\n  INITIAL \"\"",
    );
    df.index("T", "Pk", KEY, &["Narrow"]);
    assert!(notes(&df, "IX010").is_empty());
}

fn character(format: &str, max: Option<u32>) -> Df {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    let max = max.map_or_else(String::new, |max| format!("\n  MAX-WIDTH {max}"));
    df.field(
        "T",
        "Name",
        "character",
        &format!("  FORMAT \"{format}\"\n  INITIAL \"\"{max}"),
    );
    df.index("T", "Pk", KEY, &["Name"]);
    df
}

#[test]
fn a_field_may_cut_values_only_when_its_maximum_is_below_its_format() {
    let found = notes(&character("x(40)", Some(40)), "FD006");
    assert!(found.is_empty(), "{found:?}");
    let df = character("x(40)", Some(39));
    let found = of_code(&df, "FD006");
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].fix,
        [Edit::Set {
            object: oxabl_schema_api::ObjectName {
                kind: ObjectKind::Field,
                table: Some("T".into()),
                name: "Name".into(),
            },
            attribute: oxabl_schema_api::AttributeEdit {
                keyword: "MAX-WIDTH".into(),
                value: Some("80".into()),
            },
        }]
    );
}

#[test]
fn a_format_gives_a_width_in_each_of_its_spellings() {
    for (format, wanted) in [
        ("x(8)", false),
        ("X(8)", false),
        ("x(30)", false),
        ("X(30)", false),
        ("x(0)", true),
        ("x()", true),
        ("x(12345)", false),
        ("x(123456)", true),
        ("x(99999)", false),
        ("x(a)", true),
        ("x(1", true),
        ("xxxxxxxxxx", false),
    ] {
        let df = character(format, Some(40));
        assert_eq!(
            notes(&df, "FD005").len(),
            usize::from(wanted),
            "{format}: {:?}",
            notes(&df, "FD005")
        );
    }
}

#[test]
fn a_long_text_field_gets_a_word_index_with_a_name_that_fits() {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    let fits = "DescriptionDescriptionDescr"; // 27 characters
    let long = "DescriptionDescriptionDescrip"; // 29 characters
    for name in [fits, long] {
        df.field(
            "T",
            name,
            "character",
            "  FORMAT \"x(100)\"\n  INITIAL \"\"\n  MAX-WIDTH 200",
        );
    }
    df.index("T", "Pk", KEY, &[fits]);
    let found = of_code(&df, "FD013");
    assert_eq!(found.len(), 1);
    let [Edit::Add { df: text }] = found[0].fix.as_slice() else {
        panic!("{:?}", found[0].fix)
    };
    assert!(
        text.contains(&format!("ADD INDEX \"{fits}Word\" ON \"T\"")),
        "{text}"
    );
    assert!(!text.contains(long), "{text}");
}

#[test]
fn indexes_that_share_the_schema_area_are_counted_in_the_note() {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    df.field("T", "A", "integer", INT);
    df.field("T", "B", "integer", INT);
    df.index(
        "T",
        "Pk",
        "  AREA \"Schema Area\"\n  UNIQUE\n  PRIMARY",
        &["A"],
    );
    df.index("T", "ByB", "  AREA \"Schema Area\"", &["B"]);
    let found = of_code(&df, "AR001");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].advice.starts_with("2 indexes are there."),
        "{}",
        found[0].advice
    );
}

fn fed(max: &str, key: &str, tables: &[&str]) -> Df {
    let mut df = Df::default();
    df.sequence(
        "NextCustNum",
        &format!("  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n  MIN-VAL 1{max}"),
    );
    for table in tables {
        df.table(table, "  AREA \"Data\"");
        df.field(table, key, "integer", INT);
        df.index(table, "Pk", KEY, &[key]);
    }
    df
}

#[test]
fn an_integer_key_runs_out_when_its_sequence_may_pass_32_bits() {
    let max = |text: &str| notes(&fed(text, "CustNum", &["Customer"]), "SQ001").len();
    assert_eq!(max(""), 1);
    assert_eq!(max("\n  MAX-VAL 2147483648"), 1);
    assert_eq!(max("\n  MAX-VAL 2147483647"), 0);
    assert_eq!(max("\n  MAX-VAL 1000"), 0);
}

#[test]
fn a_key_name_of_four_letters_is_matched_to_a_sequence_and_one_of_three_is_not() {
    let short = |key: &str| notes(&fed("", key, &["Customer"]), "SQ001").len();
    assert_eq!(short("Cust"), 1);
    assert_eq!(short("Cus"), 0);
}

#[test]
fn each_table_that_a_sequence_feeds_has_its_own_finding() {
    let df = fed("", "CustNum", &["Customer", "Archive"]);
    let found = of_code(&df, "SQ001");
    assert_eq!(found.len(), 2);
    for finding in &found {
        assert!(
            finding
                .advice
                .starts_with("Fed by a sequence: CustNum (NextCustNum)."),
            "{}",
            finding.advice
        );
    }
    let mut df = fed("", "CustNum", &["Customer"]);
    df.field("Customer", "NextCust", "integer", INT);
    df.index(
        "Customer",
        "Second",
        "  AREA \"Idx\"\n  UNIQUE",
        &["NextCust"],
    );
    let found = of_code(&df, "SQ001");
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .advice
            .starts_with("Fed by a sequence: CustNum (NextCustNum), NextCust (NextCustNum)."),
        "{}",
        found[0].advice
    );
}

#[test]
fn a_list_of_three_names_is_whole_and_a_longer_one_counts_the_rest() {
    let mut df = Df::default();
    for (table, names) in [
        ("Three", &["A", "B", "C"][..]),
        ("Four", &["A", "B", "C", "D"][..]),
    ] {
        df.table(table, "  AREA \"Data\"");
        for name in names {
            df.field(
                table,
                name,
                "character",
                "  FORMAT \"x(8)\"\n  INITIAL \"\"",
            );
        }
        df.index(table, "Pk", KEY, &["A"]);
    }
    assert_eq!(
        notes(&df, "FD005"),
        [
            "Four: Default width: A, B, C and 1 more. Set a format that fits the data.",
            "Three: Default width: A, B, C. Set a format that fits the data.",
        ]
    );
}

#[test]
fn large_objects_in_the_schema_area_are_counted_in_the_note() {
    let mut df = Df::default();
    df.table("T", "  AREA \"Data\"");
    df.field("T", "A", "integer", INT);
    for name in ["Pic", "Doc"] {
        df.field(
            "T",
            name,
            "blob",
            "  FORMAT \"x(8)\"\n  LOB-AREA \"Schema Area\"\n  LOB-BYTES 1000\n  LOB-SIZE \"1K\"",
        );
    }
    df.index("T", "Pk", KEY, &["A"]);
    let found = of_code(&df, "AR001");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].advice.starts_with("2 large objects are there."),
        "{}",
        found[0].advice
    );
}
