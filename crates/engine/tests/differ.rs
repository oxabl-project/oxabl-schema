//! What the app says when the schema of a database is not the one of a version.

use oxabl_schema_engine::database_matches;
use oxabl_schema_image::Image;

fn table(name: &str, field: &str) -> String {
    format!(
        "ADD TABLE \"{name}\"\n  AREA \"Schema Area\"\n  DUMP-NAME \"{name}\"\n\n\
         ADD FIELD \"F\" OF \"{name}\" AS character\n{field}\n"
    )
}

fn message(database: &str, version: &str) -> Option<String> {
    let load = |text: &str| match Image::from_df(text) {
        Ok(loaded) if loaded.problems.is_empty() => loaded.image,
        other => panic!("{text}: {other:?}"),
    };
    database_matches(&load(database), &load(version)).err()
}

#[test]
fn what_a_database_fills_in_is_no_difference() {
    let database = "  FORMAT \"x(9)\"\n  POSITION 3\n  MAX-WIDTH 99\n  ORDER 20\n";
    let version = "  FORMAT \"x(9)\"\n";
    assert_eq!(message(&table("T", database), &table("T", version)), None);
    let moved = version.to_owned() + "  POSITION 2\n  MAX-WIDTH 99\n  ORDER 20\n";
    assert_eq!(message(&table("T", database), &table("T", &moved)), None);
    let narrower = version.to_owned() + "  MAX-WIDTH 98\n  ORDER 30\n";
    assert_eq!(
        message(&table("T", database), &table("T", &narrower)).as_deref(),
        Some(
            "These differ: T.F (ORDER is 20 in the database and 30 in the version, \
             MAX-WIDTH is 99 in the database and 98 in the version)."
        )
    );
}

#[test]
fn an_object_of_one_side_is_named_with_its_side() {
    let (both, one) = (table("A", ""), table("B", ""));
    let more = format!("{both}{one}");
    assert_eq!(
        message(&more, &both).as_deref(),
        Some("These differ: B (only in the database).")
    );
    assert_eq!(
        message(&both, &more).as_deref(),
        Some("These differ: B (not in the database).")
    );
}

/// The message for the first `count` tables with another label.
fn labels(count: usize) -> String {
    let side = |label: &str| -> String {
        (0..count)
            .map(|at| table(&format!("T{at}"), &format!("  LABEL \"{label}\"\n")))
            .collect()
    };
    message(&side("A"), &side("B")).unwrap_or_default()
}

#[test]
fn a_long_list_ends_with_a_count() {
    let five = labels(5);
    assert!(five.contains("T4.F (") && !five.contains(" more"), "{five}");
    let seven = labels(7);
    assert!(seven.ends_with("), and 2 more."), "{seven}");
    assert!(!seven.contains("T5.F"), "{seven}");
}

#[test]
fn a_field_shows_three_attributes_and_the_start_of_a_long_value() {
    let texts = |text: &str, keywords: &[&str]| -> String {
        let lines = keywords.iter().map(|k| format!("  {k} \"{text}\"\n"));
        table("T", &lines.collect::<String>())
    };
    let shown = |keywords: &[&str]| {
        message(&texts("A", keywords), &texts("B", keywords)).unwrap_or_default()
    };
    let three = shown(&["LABEL", "HELP", "VALMSG"]);
    assert_eq!(three.matches(" is \"A\"").count(), 3, "{three}");
    assert!(!three.contains(" more"), "{three}");
    let four = shown(&["LABEL", "HELP", "VALMSG", "COLUMN-LABEL"]);
    assert_eq!(four.matches(" is \"A\"").count(), 3, "{four}");
    assert!(four.ends_with(", 1 more)."), "{four}");

    let long = |length: usize| {
        let database = texts(&"a".repeat(length), &["HELP"]);
        message(&database, &texts("B", &["HELP"])).unwrap_or_default()
    };
    // The two quotes count.
    assert!(!long(38).contains("..."), "{}", long(38));
    let cut = format!("HELP is \"{}... in the database", "a".repeat(39));
    assert!(long(39).contains(&cut), "{}", long(39));
}
