//! Two schemas that OpenEdge stores alike have no difference.
//!
//! `stored.df` holds what a `.df` can say and a database does not keep as it is written, and
//! `stored.dump.df` is the dump of OpenEdge 12.8.9 after a load of it. A test of
//! `oxabl_schema_migrate` makes that dump again on a real database.

use oxabl_schema::{RenameHints, diff, read_rename_hints};
use oxabl_schema_image::{Compared, Image, not_kept_sentence, not_stored_sentence};

const WRITTEN: &str = include_str!("fixtures/stored.df");
const DUMPED: &str = include_str!("fixtures/stored.dump.df");

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded.image
}

/// The attributes that differ, as `Item.Name LABEL "A" "B"`.
fn differ(compared: &Compared) -> Vec<String> {
    let mut found = Vec::new();
    for table in &compared.diff.tables {
        let own = (table.attributes.iter()).map(|change| (table.name.clone(), change));
        let fields = table.fields.iter().flat_map(|field| {
            let name = format!("{}.{}", table.name, field.name);
            (field.attributes.iter()).map(move |change| (name.clone(), change))
        });
        let indexes = table.indexes.iter().flat_map(|index| {
            let name = format!("{}.{}", table.name, index.name);
            (index.attributes.iter()).map(move |change| (name.clone(), change))
        });
        for (name, change) in own.chain(fields).chain(indexes) {
            let side = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
            let (old, new) = (side(&change.old), side(&change.new));
            found.push(format!("{name} {} {old} {new}", change.keyword));
        }
    }
    let sequences = compared.diff.sequences.iter();
    found.extend(sequences.map(|sequence| sequence.name.clone()));
    found
}

fn compare(from: &str, to: &str) -> Compared {
    load(from).compare(&load(to), &RenameHints::default())
}

/// The order that a text leaves out, which a person may still set later.
fn set_by_database(change: &str) -> bool {
    change.starts_with("NoArea.Id ORDER ")
}

#[test]
fn a_dump_of_a_schema_differs_in_nothing_that_the_schema_says() {
    for (from, to) in [(WRITTEN, DUMPED), (DUMPED, WRITTEN)] {
        let compared = compare(from, to);
        let mut found = differ(&compared);
        found.retain(|change| !set_by_database(change));
        assert_eq!(found, Vec::<String>::new());
    }
}

const FIELD: &str = "ADD TABLE \"T\"\n  AREA \"Schema Area\"\n  DUMP-NAME \"t\"\n\n\
                     ADD FIELD \"F\" OF \"T\" AS ";

fn field(rest: &str) -> String {
    format!("{FIELD}{rest}  ORDER 10\n\n")
}

#[test]
fn a_change_that_a_database_stores_is_still_a_difference() {
    let cases = [
        (
            "character\n  FORMAT \"x(8)\"\n",
            "character\n  FORMAT \"x(9)\"\n",
        ),
        ("character\n", "character\n  FORMAT \"x(9)\"\n"),
        ("integer\n", "integer\n  INITIAL \"5\"\n"),
        ("date\n  INITIAL ?\n", "date\n  INITIAL \"TODAY\"\n"),
        ("character\n  LABEL \"A\"\n", "character\n  LABEL ?\n"),
        ("character\n  LABEL \"\"\n", "character\n"),
        ("character\n  DESCRIPTION \"A\"\n", "character\n"),
        ("character\n  LENGTH 5\n", "character\n"),
        (
            "integer\n  EXTENT 3\n",
            "integer\n  EXTENT 3\n  MAX-WIDTH 24\n",
        ),
        (
            "character\n  MAX-WIDTH 20\n",
            "character\n  MAX-WIDTH 20\n  LOB-BYTES 1048576\n",
        ),
        ("decimal\n  DECIMALS 2\n", "decimal\n  DECIMALS 3\n"),
        ("blob\n", "blob\n  LOB-BYTES 1048576\n"),
        ("blob\n  LOB-SIZE 1M\n", "blob\n  LOB-SIZE 2M\n"),
        (
            "clob\n  CLOB-CODEPAGE \"utf-8\"\n  CLOB-COLLATION \"basic\"\n  CLOB-TYPE 1\n",
            "clob\n  CLOB-CODEPAGE \"iso8859-1\"\n  CLOB-COLLATION \"basic\"\n  CLOB-TYPE 1\n",
        ),
    ];
    for (from, to) in cases {
        for (from, to) in [(from, to), (to, from)] {
            let compared = compare(&field(from), &field(to));
            assert!(!compared.diff.is_empty(), "{from}{to}");
        }
    }
}

#[test]
fn a_default_that_one_side_spells_out_is_not_in_the_schema_of_the_difference() {
    let from = field("integer\n  LABEL \"A\"\n");
    let to =
        field("integer\n  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  LABEL \"B\"\n  MAX-WIDTH 4\n");
    let compared = compare(&from, &to);
    assert_eq!(differ(&compared), ["T.F LABEL \"A\" \"B\""]);
    let table = compared.to.table("T").and_then(|table| table.field("F"));
    let Some(field) = table else {
        panic!("the field is there")
    };
    assert_eq!((&field.format, field.max_width), (&None, None));
}

#[test]
fn an_attribute_that_a_database_drops_is_named_when_it_changes() {
    let from = field("character\n  FORMAT \"x(8)\"\n");
    let to = field("character\n  FORMAT \"x(8)\"\n  DECIMALS 2\n  LOB-SIZE 100M\n");
    let compared = compare(&from, &to);
    assert!(compared.diff.is_empty(), "{:?}", compared.diff);
    assert_eq!(
        not_stored_sentence(&compared.not_stored).as_deref(),
        Some("A database does not store: DECIMALS of T.F, LOB-SIZE of T.F.")
    );
    let number = compare(&field("integer\n"), &field("integer\n  LENGTH 5\n"));
    assert!(number.diff.is_empty(), "{:?}", number.diff);
    assert_eq!(
        not_stored_sentence(&number.not_stored).as_deref(),
        Some("A database does not store: LENGTH of T.F.")
    );
    let text = compare(&field("character\n"), &field("character\n  LENGTH 5\n"));
    assert_eq!(not_stored_sentence(&text.not_stored), None);
}

#[test]
fn each_text_that_is_the_unknown_value_goes_and_the_others_stay() {
    let texts = [
        "FORMAT",
        "LABEL",
        "COLUMN-LABEL",
        "DESCRIPTION",
        "HELP",
        "VALEXP",
        "VALMSG",
        "VIEW-AS",
    ];
    for unknown in texts {
        let lines: String = (texts.iter())
            .map(|keyword| match *keyword == unknown {
                true => format!("  {keyword} ?\n"),
                false => format!("  {keyword} \"{keyword} text\"\n"),
            })
            .collect();
        let written = load(&field(&format!("character\n{lines}"))).to_df();
        assert!(!written.contains('?'), "{written}");
        for keyword in texts {
            let there = written.contains(&format!("  {keyword} \"{keyword} text\"\n"));
            assert_eq!(there, keyword != unknown, "{keyword} of {written}");
        }
    }
}

#[test]
fn both_sides_take_the_stored_form_where_they_differ() {
    let other = field("character\n  HELP \"\"\n").replace("\"T\"", "\"Same\"");
    let large = "character\n  MAX-WIDTH 20\n  LOB-BYTES 1048576\n";
    let from = load(&(field(large) + &other));
    let plain = "character\n  MAX-WIDTH 20\n";
    let to = load(&(field(plain) + &other));
    let (stored_from, stored_to) = from.as_stored(&to);
    let stored = field("character\n  MAX-WIDTH 1048576\n");
    assert_eq!(stored_from, load(&(stored + &other)));
    assert_eq!(stored_to, to);
}

#[test]
fn a_text_that_is_the_unknown_value_is_no_text() {
    let bare = field("character\n  FORMAT ?\n  INITIAL \"\"\n  LABEL ?\n  HELP ?\n  VIEW-AS ?\n");
    let image = load(&bare);
    let written = image.to_df();
    assert!(!written.contains('?'), "{written}");
    assert_eq!(not_kept_sentence(&image.not_kept(&bare)), None);
    let quoted = bare.replace("LABEL ?", "LABEL \"?\"");
    let image = load(&quoted);
    assert!(!image.to_df().contains('?'));
    assert_eq!(
        not_kept_sentence(&image.not_kept(&quoted)).as_deref(),
        Some("Not kept: LABEL on 1 field (T.F). An export leaves them out.")
    );
    let initial = field("date\n  FORMAT \"99/99/99\"\n  INITIAL ?\n");
    assert!(load(&initial).to_df().contains("  INITIAL ?\n"));
}

/// A schema with one table, one index and one sequence, each with its own lines.
fn whole(name: &str, [table, field, index, sequence]: [&str; 4]) -> String {
    format!(
        "ADD SEQUENCE \"{name}Seq\"\n{sequence}  INCREMENT 1\n\n\
         ADD TABLE \"{name}\"\n{table}  DUMP-NAME \"t\"\n\n\
         ADD FIELD \"{name}F\" OF \"{name}\" AS {field}  ORDER 10\n\n\
         ADD FIELD \"Key\" OF \"{name}\" AS integer\n  ORDER 20\n\n\
         ADD INDEX \"{name}Pk\" ON \"{name}\"\n{index}  PRIMARY\n  INDEX-FIELD \"Key\" ASCENDING\n\n"
    )
}

const AREA: &str = "  AREA \"Schema Area\"\n";
const OTHER_AREA: &str = "  AREA \"Other\"\n";

/// Compares both ways, under one name and with every object renamed, and checks that the two
/// schemas that come back differ in just what the difference says. Gives how many attributes
/// differ.
fn attributes_apart(from: [&str; 4], to: [&str; 4]) -> usize {
    let (hints, problems) = read_rename_hints("T,A,B\nF,B,AF,BF\nI,B,APk,BPk\nS,ASeq,BSeq\n");
    assert_eq!(problems, Vec::<String>::new());
    let mut counts = Vec::new();
    for (from, to) in [(from, to), (to, from)] {
        for (name, hints) in [("A", &RenameHints::default()), ("B", &hints)] {
            let (from, to) = (load(&whole("A", from)), load(&whole(name, to)));
            let compared = from.compare(&to, hints);
            assert_eq!(compared.diff, diff(&compared.from, &compared.to, hints));
            assert_eq!(compared.diff.hint_problems, Vec::<String>::new());
            let changes = (compared.diff.tables.iter())
                .flat_map(|table| {
                    let fields = table.fields.iter().map(|field| field.attributes.len());
                    let indexes = table.indexes.iter().map(|index| index.attributes.len());
                    fields.chain(indexes).chain([table.attributes.len()])
                })
                .sum::<usize>();
            let sequences = compared.diff.sequences.iter();
            counts.push(changes + sequences.map(|s| s.attributes.len()).sum::<usize>());
            if name == "A" && counts.last() == Some(&0) {
                assert!(compared.diff.is_empty(), "{:?}", compared.diff);
            }
        }
    }
    assert!(counts.iter().all(|count| *count == counts[0]), "{counts:?}");
    counts[0]
}

#[test]
fn a_default_is_no_change_of_any_object_under_any_name() {
    let bare = ["", "character\n", "", ""];
    let filled = "character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  POSITION 5\n  MAX-WIDTH 16\n";
    assert_eq!(
        attributes_apart(bare, [AREA, filled, AREA, "  INITIAL 0\n"]),
        0
    );
    assert_eq!(attributes_apart(bare, [AREA, "character\n", "", ""]), 0);
    assert_eq!(attributes_apart(bare, ["", "character\n", AREA, ""]), 0);
    assert_eq!(
        attributes_apart(bare, ["", "character\n", "", "  INITIAL 0\n"]),
        0
    );
    let number = ["", "decimal\n  DECIMALS 2\n", "", ""];
    let width = "decimal\n  INITIAL \"0\"\n  DECIMALS 2\n  MAX-WIDTH 17\n";
    assert_eq!(attributes_apart(number, ["", width, "", ""]), 0);
    let photo = "blob\n  INITIAL ?\n  LOB-BYTES 104857600\n";
    assert_eq!(
        attributes_apart(["", "blob\n", "", ""], ["", photo, "", ""]),
        0
    );
}

#[test]
fn a_change_beside_a_default_stays_in_the_difference() {
    let bare = ["", "character\n", "", ""];
    let filled = "character\n  FORMAT \"x(8)\"\n  LABEL \"A\"\n";
    assert_eq!(
        attributes_apart(bare, [OTHER_AREA, "character\n", "", ""]),
        1
    );
    assert_eq!(
        attributes_apart(bare, ["", "character\n", OTHER_AREA, ""]),
        1
    );
    assert_eq!(
        attributes_apart(bare, ["", "character\n", "", "  INITIAL 5\n"]),
        1
    );
    assert_eq!(
        attributes_apart(bare, [AREA, filled, AREA, "  MIN-VAL 1\n"]),
        2
    );
    let labelled = "  AREA \"Schema Area\"\n  LABEL \"T\"\n";
    let described = "  AREA \"Schema Area\"\n  DESCRIPTION \"I\"\n";
    let all = [labelled, filled, described, "  INITIAL 0\n  MAX-VAL 9\n"];
    assert_eq!(attributes_apart(bare, all), 4);
}
