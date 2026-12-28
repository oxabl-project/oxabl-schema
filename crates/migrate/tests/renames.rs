//! Which renames the app suggests: a removed and an added object that look alike, scored from 0 to
//! 1000, from 700 up.

use oxabl_schema_api::{ObjectKind, ObjectName, RenameHint};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{changes, likely_renames};

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{text}");
    loaded.image
}

fn rename(kind: ObjectKind, table: Option<&str>, old: &str, new: &str) -> RenameHint {
    RenameHint {
        object: ObjectName {
            kind,
            table: table.map(str::to_string),
            name: old.to_string(),
        },
        new_name: new.to_string(),
    }
}

/// A field attribute, as `.df` text for the two variants of it.
type Attribute = (&'static str, [Option<&'static str>; 2]);

const ATTRIBUTES: [Attribute; 10] = [
    ("FORMAT", [Some("\"x(8)\""), Some("\"x(9)\"")]),
    ("LABEL", [Some("\"A\""), Some("\"B\"")]),
    ("INITIAL", [Some("\"a\""), Some("\"b\"")]),
    ("DESCRIPTION", [Some("\"A\""), Some("\"B\"")]),
    ("HELP", [Some("\"A\""), Some("\"B\"")]),
    ("MANDATORY", [None, Some("")]),
    ("CASE-SENSITIVE", [None, Some("")]),
    ("DECIMALS", [Some("2"), Some("4")]),
    ("COLUMN-LABEL", [Some("\"A\""), Some("\"B\"")]),
    ("VALEXP", [Some("\"1 = 1\""), Some("\"1 = 2\"")]),
];

const TAIL: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

fn field(
    table: &str,
    name: &str,
    data_type: &str,
    extent: Option<u32>,
    variant: &[usize],
) -> String {
    let mut text = format!("ADD FIELD \"{name}\" OF \"{table}\" AS {data_type}\n");
    if let Some(extent) = extent {
        text.push_str(&format!("  EXTENT {extent}\n"));
    }
    for (at, (keyword, values)) in ATTRIBUTES.iter().enumerate() {
        match values[variant[at]] {
            Some("") => text.push_str(&format!("  {keyword}\n")),
            Some(value) => text.push_str(&format!("  {keyword} {value}\n")),
            None => {}
        }
    }
    text.push_str("  POSITION 2\n  ORDER 10\n\n");
    text
}

fn table(name: &str, fields: &[String]) -> String {
    let mut text = format!("ADD TABLE \"{name}\"\n  AREA \"Data\"\n\n");
    fields.iter().for_each(|field| text.push_str(field));
    text
}

fn hints(from: &str, to: &str) -> Vec<RenameHint> {
    likely_renames(
        &load(&format!("{from}{TAIL}")),
        &load(&format!("{to}{TAIL}")),
    )
}

/// The place of `DECIMALS`, which only a decimal field stores.
const DECIMALS: usize = 7;

fn renamed_field(differ: &[usize]) -> Vec<RenameHint> {
    let data_type = match differ.contains(&DECIMALS) {
        true => "decimal",
        false => "character",
    };
    let mut variant = [0; 10];
    for &at in differ {
        variant[at] = 1;
    }
    let from = table("T", &[field("T", "Old", data_type, None, &[0; 10])]);
    let to = table("T", &[field("T", "New", data_type, None, &variant)]);
    hints(&from, &to)
}

fn expected(kind: ObjectKind, table: Option<&str>, old: &str, new: &str) -> Vec<RenameHint> {
    vec![rename(kind, table, old, new)]
}

#[test]
fn a_field_with_up_to_two_changed_attributes_is_a_likely_rename() {
    let one = expected(ObjectKind::Field, Some("T"), "Old", "New");
    assert_eq!(renamed_field(&[]), one);
    assert_eq!(renamed_field(&[3]), one);
    assert_eq!(renamed_field(&[2, 8]), one);
    assert_eq!(renamed_field(&[0, 1, 2]), []);
    assert_eq!(renamed_field(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]), []);
    for attribute in 0..10 {
        let others: Vec<usize> = (0..10).filter(|at| *at != attribute).collect();
        let pair = [others[0], others[4]];
        assert_eq!(renamed_field(&pair), one, "{attribute} is the same");
        let three = [pair[0], pair[1], attribute];
        assert_eq!(renamed_field(&three), [], "{attribute} differs");
    }
}

#[test]
fn a_field_of_another_type_or_extent_is_not_a_likely_rename() {
    let old = field("T", "Old", "character", None, &[0; 10]);
    let same = field("T", "New", "character", None, &[0; 10]);
    let other = field("T", "New", "integer", None, &[0; 10]);
    let listed = field("T", "New", "character", Some(3), &[0; 10]);
    assert_eq!(
        hints(
            &table("T", std::slice::from_ref(&old)),
            &table("T", &[same])
        )
        .len(),
        1
    );
    assert_eq!(
        hints(
            &table("T", std::slice::from_ref(&old)),
            &table("T", &[other])
        ),
        []
    );
    assert_eq!(hints(&table("T", &[old]), &table("T", &[listed])), []);
}

fn names(from: usize, to: usize, kept: usize) -> (String, String) {
    let one =
        |owner: &str, at: usize| field(owner, &format!("f{at:03}"), "character", None, &[0; 10]);
    let before: Vec<String> = (0..from).map(|at| one("Old", at)).collect();
    let after: Vec<String> = (0..kept)
        .chain(from..from + to)
        .map(|at| one("New", at))
        .collect();
    (table("Old", &before), table("New", &after))
}

#[test]
fn a_table_is_a_likely_rename_when_seven_tenths_of_its_fields_stay() {
    let table_hint = expected(ObjectKind::Table, None, "Old", "New");
    let (old, new) = names(10, 0, 7);
    assert_eq!(hints(&old, &new), table_hint);
    let (old, new) = names(7, 3, 7);
    assert_eq!(hints(&old, &new), table_hint);
    let (old, new) = names(10, 0, 6);
    assert_eq!(hints(&old, &new), []);
    let (old, new) = names(7, 4, 7);
    assert_eq!(hints(&old, &new), []);
    let (old, new) = names(10, 0, 10);
    assert_eq!(hints(&old, &new), table_hint);
}

#[test]
fn a_table_of_the_same_names_with_other_types_shares_fewer_fields() {
    let build = |name: &str, integers: usize| {
        let fields: Vec<String> = (0..10)
            .map(|at| {
                let kind = if at < integers {
                    "integer"
                } else {
                    "character"
                };
                field(name, &format!("f{at}"), kind, None, &[0; 10])
            })
            .collect();
        table(name, &fields)
    };
    assert_eq!(hints(&build("Old", 0), &build("New", 1)).len(), 1);
    assert_eq!(hints(&build("Old", 0), &build("New", 3)), []);
    let empty = |name: &str| format!("ADD TABLE \"{name}\"\n  AREA \"Data\"\n\n");
    assert_eq!(hints(&empty("Old"), &empty("New")), []);
}

fn index(table: &str, name: &str, attributes: &str, parts: &[&str]) -> String {
    let mut text = format!("ADD INDEX \"{name}\" ON \"{table}\"\n  AREA \"Data\"\n{attributes}");
    parts
        .iter()
        .for_each(|part| text.push_str(&format!("  INDEX-FIELD {part}\n")));
    text.push('\n');
    text
}

fn with_index(old: &str, new: &str) -> Vec<RenameHint> {
    let fields: Vec<String> = ["a", "b"]
        .iter()
        .map(|name| field("T", name, "character", None, &[0; 10]))
        .collect();
    let base = table("T", &fields);
    hints(&format!("{base}{old}"), &format!("{base}{new}"))
}

#[test]
fn an_index_is_a_likely_rename_when_its_shape_stays() {
    let one = expected(ObjectKind::Index, Some("T"), "ix_old", "ix_new");
    let (plain, unique, word) = ("", "  UNIQUE\n", "  WORD\n");
    let asc = ["\"a\" ASCENDING", "\"b\" ASCENDING"];
    let at = |name: &str, attributes: &str, parts: &[&str]| index("T", name, attributes, parts);
    assert_eq!(
        with_index(&at("ix_old", plain, &asc), &at("ix_new", plain, &asc)),
        one
    );
    assert_eq!(
        with_index(&at("ix_old", unique, &asc), &at("ix_new", unique, &asc)),
        one
    );
    assert_eq!(
        with_index(&at("ix_old", word, &asc), &at("ix_new", word, &asc)),
        one
    );
    let upper = ["\"A\" ASCENDING", "\"B\" ASCENDING"];
    assert_eq!(
        with_index(&at("ix_old", plain, &asc), &at("ix_new", plain, &upper)),
        one
    );
    let cases = [
        (plain, &asc[..], unique, &asc[..]),
        (unique, &asc[..], plain, &asc[..]),
        (plain, &asc[..], word, &asc[..]),
        (word, &asc[..], plain, &asc[..]),
        (
            plain,
            &asc[..],
            plain,
            &["\"a\" ASCENDING", "\"b\" DESCENDING"][..],
        ),
        (
            plain,
            &asc[..],
            plain,
            &["\"b\" ASCENDING", "\"a\" ASCENDING"][..],
        ),
        (plain, &asc[..], plain, &["\"a\" ASCENDING"][..]),
    ];
    for (at_case, (a, a_parts, b, b_parts)) in cases.iter().enumerate() {
        let found = with_index(&at("ix_old", a, a_parts), &at("ix_new", b, b_parts));
        assert_eq!(found, [], "case {at_case}");
    }
}

fn sequence(name: &str, values: [&str; 5]) -> String {
    format!(
        "ADD SEQUENCE \"{name}\"\n  INITIAL {}\n  INCREMENT {}\n  CYCLE-ON-LIMIT {}\n  MIN-VAL {}\n  MAX-VAL {}\n\n",
        values[0], values[1], values[2], values[3], values[4]
    )
}

#[test]
fn a_sequence_is_a_likely_rename_when_every_setting_stays() {
    let base = ["1", "1", "no", "0", "100"];
    let one = expected(ObjectKind::Sequence, None, "Old", "New");
    assert_eq!(hints(&sequence("Old", base), &sequence("New", base)), one);
    let others = ["2", "2", "yes", "5", "200"];
    for at in 0..5 {
        let mut changed = base;
        changed[at] = others[at];
        assert_eq!(
            hints(&sequence("Old", base), &sequence("New", changed)),
            [],
            "setting {at}"
        );
    }
}

#[test]
fn the_best_pairs_go_first_and_each_object_is_paired_once() {
    let mut worse = [0; 10];
    worse[0] = 1;
    let mut worst = [0; 10];
    worst[0] = 1;
    worst[1] = 1;
    let from = table(
        "T",
        &[
            field("T", "g1", "character", None, &[0; 10]),
            field("T", "g2", "character", None, &worse),
        ],
    );
    let to = table(
        "T",
        &[
            field("T", "n1", "character", None, &worst),
            field("T", "n2", "character", None, &worse),
        ],
    );
    let found = hints(&from, &to);
    let pairs: Vec<(String, String)> = found
        .into_iter()
        .map(|h| (h.object.name, h.new_name))
        .collect();
    assert_eq!(
        pairs,
        [
            ("g2".to_string(), "n2".to_string()),
            ("g1".to_string(), "n1".to_string())
        ]
    );
}

#[test]
fn a_rename_that_a_person_gave_is_not_suggested_again() {
    let from = load(&format!(
        "{}{TAIL}",
        table("T", &[field("T", "Old", "character", None, &[0; 10])])
    ));
    let to = load(&format!(
        "{}{TAIL}",
        table("T", &[field("T", "New", "character", None, &[0; 10])])
    ));
    let suggested = changes(&from, &to, &[]).likely_renames;
    assert_eq!(suggested.len(), 1);
    let given = changes(&from, &to, &suggested);
    assert_eq!(given.likely_renames, []);
    let other = rename(ObjectKind::Field, Some("T"), "Elsewhere", "Else");
    assert_eq!(changes(&from, &to, &[other]).likely_renames.len(), 1);
}

#[test]
fn a_search_for_renames_gives_up_past_a_hundred_thousand_pairs() {
    let build = |name: &str, prefix: &str, count: usize| {
        let fields: Vec<String> = (0..count)
            .map(|at| {
                field(
                    name,
                    &format!("{prefix}{at:04}"),
                    "character",
                    None,
                    &[0; 10],
                )
            })
            .collect();
        table(name, &fields)
    };
    let hints_of =
        |gone: usize, added: usize| hints(&build("T", "g", gone), &build("T", "n", added));
    assert_eq!(hints_of(250, 400).len(), 250);
    assert_eq!(hints_of(250, 401), []);
}
