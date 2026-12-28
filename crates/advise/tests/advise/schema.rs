use std::collections::BTreeSet;

use oxabl_schema_advise::RULES;
use oxabl_schema_api::{Edit, Finding, FindingLevel, ObjectKind};
use oxabl_schema_image::Image;

use crate::common::{Df, df_edits, load, schema_findings};

const INT: &str = "  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  MAX-WIDTH 4";

fn text(width: u32, max: u32) -> String {
    format!("  FORMAT \"x({width})\"\n  INITIAL \"\"\n  MAX-WIDTH {max}")
}

fn keyed(df: &mut Df, table: &str, attributes: &str) {
    df.table(table, attributes);
    df.field(table, "Id", "integer", INT);
    df.index(table, "Pk", "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY", &["Id"]);
}

/// A schema that raises every rule that reads the schema alone.
pub fn dirty() -> Image {
    let mut df = Df::default();
    areas_and_indexes(&mut df);
    widths_and_names(&mut df);
    odd_fields(&mut df);
    large_objects(&mut df);
    df.image()
}

fn areas_and_indexes(df: &mut Df) {
    df.sequence(
        "NextCustNum",
        "  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n  MIN-VAL 1",
    );
    keyed(df, "Ledger", "  AREA \"Schema Area\"");
    df.table("Shared", "  AREA \"Data\"\n  DUMP-NAME \"same\"");
    df.field("Shared", "Id", "integer", INT);
    df.index(
        "Shared",
        "Pk",
        "  AREA \"Data\"\n  UNIQUE\n  PRIMARY",
        &["Id"],
    );
    keyed(df, "Docs", "  AREA \"Data\"");
    df.field(
        "Docs",
        "Body",
        "blob",
        "  FORMAT \"x(8)\"\n  LOB-AREA \"Data\"\n  LOB-BYTES 100000000\n  LOB-SIZE \"100M\"",
    );
    df.table("Dup", "  AREA \"Data\"\n  DUMP-NAME \"same\"");
    df.field("Dup", "A", "integer", INT);
    df.field("Dup", "B", "integer", INT);
    df.index(
        "Dup",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["A", "B"],
    );
    df.index("Dup", "ByA", "  AREA \"Idx\"", &["A"]);
    keyed(df, "Many", "  AREA \"Data\"");
    for number in 2..=13 {
        let name = format!("F{number}");
        df.field("Many", &name, "integer", INT);
        df.index("Many", &format!("By{name}"), "  AREA \"Idx\"", &[&name]);
    }
}

fn widths_and_names(df: &mut Df) {
    keyed(df, "Flags", "  AREA \"Data\"");
    df.field(
        "Flags",
        "Active",
        "logical",
        "  FORMAT \"yes/no\"\n  INITIAL \"no\"\n  MAX-WIDTH 1",
    );
    df.index("Flags", "ByActive", "  AREA \"Idx\"", &["Active"]);
    df.table("NoKey", "  AREA \"Data\"");
    df.field("NoKey", "A", "integer", INT);
    df.index("NoKey", "ByA", "  AREA \"Idx\"\n  PRIMARY", &["A"]);
    df.table("PrimNU", "  AREA \"Data\"");
    df.field("PrimNU", "A", "integer", INT);
    df.field("PrimNU", "B", "integer", INT);
    df.index("PrimNU", "ByA", "  AREA \"Idx\"\n  PRIMARY", &["A"]);
    df.index("PrimNU", "ByB", "  AREA \"Idx\"\n  UNIQUE", &["B"]);
    df.table("Bare", "  AREA \"Data\"");
    df.field("Bare", "A", "integer", INT);
    keyed(df, "Dormant", "  AREA \"Data\"");
    df.field("Dormant", "A", "integer", INT);
    df.index("Dormant", "Old", "  AREA \"Idx\"\n  INACTIVE", &["A"]);
    df.table("Offline", "  AREA \"Data\"");
    df.field("Offline", "Id", "integer", INT);
    df.index(
        "Offline",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY\n  INACTIVE",
        &["Id"],
    );
    df.table("Wide", "  AREA \"Data\"");
    let parts: Vec<String> = (1..=17).map(|n| format!("P{n}")).collect();
    for part in &parts {
        df.field("Wide", part, "integer", INT);
    }
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    df.index("Wide", "Pk", "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY", &refs);
    keyed(df, "Long", "  AREA \"Data\"");
    df.field("Long", "Big", "character", &text(2000, 1800));
    df.index("Long", "ByBig", "  AREA \"Idx\"", &["Big"]);
}

fn large_objects(df: &mut Df) {
    keyed(df, "Lob", "  AREA \"Data\"");
    let settings = "  LOB-AREA \"Data\"\n  LOB-BYTES 104857600\n  LOB-SIZE 100M";
    let zip = format!("{}\n{settings}", text(10, 20));
    df.field("Lob", "Zip", "character", &zip);
    df.field(
        "Lob",
        "Region",
        "character",
        &format!("{}\n  LOB-SIZE 10", text(10, 20)),
    );
    df.field(
        "Lob",
        "Photo",
        "blob",
        &format!("  FORMAT \"x(8)\"\n  INITIAL ?\n{settings}"),
    );
}

fn odd_fields(df: &mut Df) {
    keyed(df, "Mand", "  AREA \"Data\"");
    df.field(
        "Mand",
        "Level",
        "integer",
        "  FORMAT \"->,>>>,>>9\"\n  INITIAL ?\n  MANDATORY\n  MAX-WIDTH 4",
    );
    keyed(
        df,
        "Trig",
        "  AREA \"Data\"\n  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"trg/create.p\" ",
    );
    keyed(df, "Narrow", "  AREA \"Data\"");
    df.field(
        "Narrow",
        "Code",
        "character",
        "  FORMAT \"x(8)\"\n  INITIAL \"\"",
    );
    keyed(df, "Cut", "  AREA \"Data\"");
    df.field("Cut", "Label", "character", &text(40, 20));
    keyed(df, "Typed", "  AREA \"Data\"");
    df.field("Typed", "OrderDate", "character", &text(10, 20));
    keyed(df, "Memo", "  AREA \"Data\"");
    df.field("Memo", "Notes", "character", &text(200, 400));
    keyed(df, "Keywords", "  AREA \"Data\"");
    df.field("Keywords", "Where", "character", &text(10, 20));
    keyed(df, "Hyphens", "  AREA \"Data\"");
    df.field("Hyphens", "Cust-Num", "integer", INT);
    keyed(
        df,
        "ThisTableNameIsMuchTooLongForTheDictionary",
        "  AREA \"Data\"",
    );
    keyed(df, "Clash", "  AREA \"Data\"");
    df.field("Clash", "Cust", "character", &text(10, 20));
    df.field("Clash", "CustName", "character", &text(10, 20));
    keyed(df, "Users", "  AREA \"Data\"");
    df.field("Users", "Password", "character", &text(20, 40));
    keyed(df, "Locked", "  AREA \"Data\"\n  FROZEN");
    df.table("Customer", "  AREA \"Data\"");
    df.field("Customer", "CustNum", "integer", INT);
    df.index(
        "Customer",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["CustNum"],
    );
    df.table("Wider1001", "  AREA \"Data\"");
    df.table("Wider501", "  AREA \"Data\"");
    for number in 0..1_001 {
        df.field("Wider1001", &format!("F{number}"), "integer", INT);
    }
    for number in 0..501 {
        df.field("Wider501", &format!("F{number}"), "integer", INT);
    }
    df.index(
        "Wider1001",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["F0"],
    );
    df.index(
        "Wider501",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["F0"],
    );
}

/// A schema that follows every rule.
pub fn tidy() -> Image {
    let mut df = Df::default();
    df.sequence(
        "NextOrderNum",
        "  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n  MAX-VAL 2000000000\n  MIN-VAL 1",
    );
    let described = "  LABEL \"Number\"\n  DESCRIPTION \"The key.\"";
    for (table, dump) in [("Customer", "customer"), ("Invoice", "invoice")] {
        let attributes = format!(
            "  AREA \"Data\"\n  LABEL \"{table}\"\n  DESCRIPTION \"A {table}.\"\n  DUMP-NAME \"{dump}\""
        );
        df.table(table, &attributes);
        df.field(
            table,
            &format!("{table}Num"),
            "integer",
            &format!("{INT}\n{described}"),
        );
        df.field(
            table,
            "Name",
            "character",
            &format!("{}\n{described}", text(30, 60)),
        );
        df.index(
            table,
            "Pk",
            "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
            &[&format!("{table}Num")],
        );
        df.index(table, "ByName", "  AREA \"Idx\"", &["Name"]);
    }
    df.field(
        "Invoice",
        "CustomerNum",
        "integer",
        &format!("{INT}\n{described}"),
    );
    df.index("Invoice", "ByCustomer", "  AREA \"Idx\"", &["CustomerNum"]);
    df.image()
}

/// `finding` with the names that a rename of `fix` gave put back, so that a
/// finding about a renamed object is the one it was before.
fn named_back(finding: &Finding, fix: &[Edit]) -> Finding {
    let mut finding = finding.clone();
    for edit in fix {
        let Edit::Rename { object, new_name } = edit else {
            continue;
        };
        let Some(found) = finding.object.as_mut() else {
            continue;
        };
        if found.kind == object.kind && found.table == object.table && found.name == *new_name {
            found.name.clone_from(&object.name);
        }
        if object.kind == ObjectKind::Table && found.table.as_deref() == Some(new_name.as_str()) {
            found.table = Some(object.name.clone());
        }
    }
    finding
}

fn identity(finding: &Finding) -> String {
    format!("{} {:?}", finding.code, finding.object)
}

#[test]
fn the_rules_have_short_texts_and_stable_codes() {
    let codes: BTreeSet<&str> = RULES.iter().map(|rule| rule.code).collect();
    assert_eq!(codes.len(), RULES.len());
    let sorted: Vec<&str> = codes.iter().copied().collect();
    let listed: Vec<&str> = RULES.iter().map(|rule| rule.code).collect();
    assert_eq!(listed, sorted);
    for rule in RULES {
        assert!(rule.title.len() <= 48, "{} title", rule.code);
        assert!(!rule.title.ends_with('.'));
        assert!(rule.advice.ends_with('.'));
        let sentences = rule.advice.matches(". ").count() + 1;
        assert!(sentences <= 2, "{} advice", rule.code);
    }
}

#[test]
fn every_schema_rule_fires_in_the_dirty_schema() {
    let found: BTreeSet<String> = schema_findings(&dirty())
        .into_iter()
        .map(|finding| finding.code)
        .collect();
    let missing: Vec<&str> = RULES
        .iter()
        .filter(|rule| !rule.measured)
        .map(|rule| rule.code)
        .filter(|code| !found.contains(*code))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
    let unknown: Vec<&String> = found
        .iter()
        .filter(|code| !RULES.iter().any(|rule| rule.code == code.as_str()))
        .collect();
    assert_eq!(unknown, Vec::<&String>::new());
}

#[test]
fn findings_are_short_and_the_most_serious_come_first() {
    let found = schema_findings(&dirty());
    let levels: Vec<FindingLevel> = found.iter().map(|finding| finding.level).collect();
    let mut sorted = levels.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(levels, sorted);
    for finding in &found {
        let sentences = finding.advice.matches(". ").count() + 1;
        assert!(sentences <= 2, "{}: {}", finding.code, finding.advice);
        assert!(!finding.measured);
    }
    assert_eq!(found, schema_findings(&dirty()));
}

#[test]
fn every_fix_applies_and_removes_its_finding() {
    let image = dirty();
    let before = schema_findings(&image);
    let before_ids: BTreeSet<_> = before.iter().map(identity).collect();
    let mut fixed_codes = BTreeSet::new();
    for finding in before.iter().filter(|finding| !finding.fix.is_empty()) {
        let edited = image
            .edit(&df_edits(&image, &finding.fix))
            .unwrap_or_else(|problem| panic!("{}: {problem}", finding.code));
        let after = schema_findings(&edited);
        let after_ids: BTreeSet<_> = after
            .iter()
            .map(|found| identity(&named_back(found, &finding.fix)))
            .collect();
        assert!(
            !after_ids.contains(&identity(finding)),
            "{} stays after its fix: {:?}",
            finding.code,
            finding.object
        );
        let new: Vec<_> = after_ids.difference(&before_ids).collect();
        assert!(new.is_empty(), "{} brings {new:?}", finding.code);
        fixed_codes.insert(finding.code.clone());
    }
    let expected: BTreeSet<String> = ["FD006", "FD013", "FD014", "IX001", "NM001", "SQ001"]
        .iter()
        .map(|code| (*code).to_string())
        .collect();
    assert_eq!(fixed_codes, expected);
}

#[test]
fn a_tidy_schema_has_no_findings() {
    let found = schema_findings(&tidy());
    assert_eq!(found, Vec::<Finding>::new());
}

#[test]
fn text_of_a_real_schema_gets_quiet_findings() {
    let image = load(include_str!("../../../image/tests/fixtures/sp2k.df"));
    let found = schema_findings(&image);
    assert!(found.len() < 80, "{} findings", found.len());
    let labels = found.iter().filter(|finding| finding.code == "FD007");
    assert!(labels.count() <= 1);
}

#[test]
fn names_that_openedge_refuses_are_problems_with_a_rename() {
    let mut df = Df::default();
    df.sequence("Text", "  INITIAL 0");
    df.table("Accum", "  AREA \"Data\"");
    df.field("Accum", "Name", "character", "  FORMAT \"x(8)\"");
    df.field("Accum", "Format", "character", "  FORMAT \"x(8)\"");
    df.field("Accum", "Format1", "character", "  FORMAT \"x(8)\"");
    df.index("Accum", "Index", "  UNIQUE\n  PRIMARY", &["Name"]);
    let found: Vec<(String, String)> = schema_findings(&df.image())
        .into_iter()
        .filter(|finding| finding.code == "NM001")
        .map(|finding| {
            assert_eq!(finding.level, FindingLevel::Problem);
            let name = finding.object.map(|o| o.name).unwrap_or_default();
            let fix = match finding.fix.as_slice() {
                [Edit::Rename { new_name, .. }] => new_name.clone(),
                other => panic!("{name}: {other:?}"),
            };
            (name, fix)
        })
        .collect();
    let mut found = found;
    found.sort();
    let wanted = [
        ("Accum", "Accum1"),
        ("Format", "Format2"),
        ("Index", "Index1"),
        ("Text", "Text1"),
    ];
    let wanted: Vec<(String, String)> = (wanted.iter())
        .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
        .collect();
    assert_eq!(found, wanted);
}
