//! A load tells which attributes of its text the image does not hold, and an export agrees.

use oxabl_schema::ObjectKind;
use oxabl_schema_image::{Image, NAMES_SHOWN_MAX, not_kept_sentence};

const SPORTS: &str = include_str!("fixtures/sp2k.df");

fn table(name: &str, table_attributes: &str, field_attributes: &str) -> String {
    format!(
        "ADD TABLE \"{name}\"\n  AREA \"Schema Area\"\n{table_attributes}\n\
         ADD FIELD \"Id\" OF \"{name}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  \
         POSITION 2\n  MAX-WIDTH 16\n  ORDER 10\n{field_attributes}\n"
    )
}

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded.image
}

fn listed(text: &str) -> Vec<(ObjectKind, String, usize)> {
    let list = load(text).not_kept(text);
    list.into_iter()
        .map(|entry| (entry.kind, entry.keyword, entry.objects))
        .collect()
}

#[test]
fn the_attributes_that_an_export_leaves_out_are_the_ones_listed() {
    let table_attributes = "  LABEL-SA \"14\"\n  VALMSG-SA \"16\"\n  CAN-WRITE \"admin\"\n  \
                            CAN-READ \"?\"\n  BUFFER-POOL \"Alternate\"\n";
    let field_attributes = "  VIEW-AS \"VIEW-AS FILL-IN SIZE 8 BY 1\"\n  LENGTH 0\n  \
                            CAN-READ \"admin\"\n  CAN-WRITE \"admin\"\n  SQL-WIDTH 16\n  \
                            LABEL-SA \"14\"\n  VALMSG-SA \"16\"\n  HELP-SA \"13\"\n";
    let index = "ADD INDEX \"Id\" ON \"Alpha\"\n  AREA \"Schema Area\"\n  PRIMARY\n  \
                 BUFFER-POOL \"Alternate\"\n  INDEX-FIELD \"Id\" ASCENDING\n\n";
    let text = table("Alpha", table_attributes, field_attributes) + index;
    let one = |kind, keyword: &str| (kind, keyword.to_owned(), 1);
    assert_eq!(
        listed(&text),
        vec![
            one(ObjectKind::Table, "CAN-READ"),
            one(ObjectKind::Table, "CAN-WRITE"),
            one(ObjectKind::Table, "LABEL-SA"),
            one(ObjectKind::Table, "VALMSG-SA"),
            one(ObjectKind::Index, "BUFFER-POOL"),
        ]
    );
    let exported = load(&text).to_df();
    for kept in [
        "VIEW-AS \"VIEW-AS FILL-IN SIZE 8 BY 1\"",
        "LENGTH 0",
        "CAN-READ \"admin\"",
        "CAN-WRITE \"admin\"",
        "SQL-WIDTH 16",
        "HELP-SA \"13\"",
    ] {
        assert!(exported.contains(kept), "{kept}");
    }
    let table_text = exported.split("ADD FIELD").next().unwrap_or_default();
    for left_out in ["CAN-", "-SA"] {
        assert!(!table_text.contains(left_out), "{left_out}");
    }
    assert!(table_text.contains("BUFFER-POOL"));
    let index_text = exported.split("ADD INDEX").nth(1).unwrap_or_default();
    assert!(!index_text.contains("BUFFER-POOL"));
}

#[test]
fn a_value_that_says_nothing_is_not_counted() {
    let text = table(
        "Alpha",
        "  CAN-READ \"*\"\n  CAN-DUMP \"*\"\n",
        "  LOB-SIZE ?\n  CAN-WRITE \"*\"\n",
    );
    assert_eq!(listed(&text), vec![]);
}

#[test]
fn a_real_schema_and_its_export_are_told_apart() {
    let image = load(SPORTS);
    let list = image.not_kept(SPORTS);
    let sentence = not_kept_sentence(&list);
    assert_eq!(
        sentence.as_deref(),
        Some(
            "Not kept: BUFFER-POOL on 1 index (Warehouse.warehousenum), 1 constraint (xxx). \
             An export leaves them out."
        )
    );
    let exported = image.to_df();
    assert!(image.not_kept(&exported).is_empty());
    assert_eq!(not_kept_sentence(&[]), None);
}

#[test]
fn the_sentence_names_the_first_objects_and_counts_the_rest() {
    let count = NAMES_SHOWN_MAX + 2;
    let text: String = (1..=count)
        .map(|number| table(&format!("T{number}"), "  CAN-WRITE \"admin\"\n", ""))
        .collect();
    let list = load(&text).not_kept(&text);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].objects, count);
    assert_eq!(list[0].names, vec!["T1", "T2", "T3"]);
    assert_eq!(
        not_kept_sentence(&list).as_deref(),
        Some("Not kept: CAN-WRITE on 5 tables (T1, T2, T3 and 2 more). An export leaves them out.")
    );
}

#[test]
fn a_delta_that_sets_an_attribute_the_image_lacks_is_listed_too() {
    let base = load(&table("Alpha", "", ""));
    let delta = "UPDATE FIELD \"Id\" OF \"Alpha\"\n  LABEL \"Number\"\n  VIEW-AS \"VIEW-AS FILL-IN\"\n\n\
                 UPDATE TABLE \"Alpha\"\n  CAN-READ \"admin\"\n\n";
    let Ok(loaded) = base.apply_df(delta) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    let list = loaded.image.not_kept(delta);
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].keyword.as_str(), list[0].names.as_slice()),
        ("CAN-READ", ["Alpha".to_owned()].as_slice())
    );
}

#[test]
fn a_text_of_any_size_that_loads_is_checked() {
    let long = "x".repeat(65 * 1024 * 1024);
    let text = table(
        "Alpha",
        &format!("  DESCRIPTION \"{long}\"\n  CAN-WRITE \"admin\"\n"),
        "",
    );
    assert_eq!(
        listed(&text),
        vec![(ObjectKind::Table, "CAN-WRITE".to_owned(), 1)]
    );
}

#[test]
fn the_sentence_counts_each_kind_of_object() {
    let objects = |count: usize| -> String {
        (1..=count)
            .map(|number| {
                let name = format!("T{number}");
                let index = format!(
                    "ADD INDEX \"I\" ON \"{name}\"\n  AREA \"Schema Area\"\n  PRIMARY\n  \
                     BUFFER-POOL \"Alternate\"\n  INDEX-FIELD \"Id\" ASCENDING\n\n\
                     ADD SEQUENCE \"S{number}\"\n  INITIAL \"x\"\n\n"
                );
                table(&name, "  CAN-WRITE \"admin\"\n", "  NOT-CASE-SENSITIVE\n") + &index
            })
            .collect()
    };
    let sentence = |text: &str| not_kept_sentence(&load(text).not_kept(text));
    assert_eq!(
        sentence(&objects(1)).as_deref(),
        Some(
            "Not kept: CAN-WRITE on 1 table (T1), NOT-CASE-SENSITIVE on 1 field (T1.Id), \
             BUFFER-POOL on 1 index (T1.I), INITIAL on 1 sequence (S1). An export leaves them out."
        )
    );
    assert_eq!(
        sentence(&objects(2)).as_deref(),
        Some(
            "Not kept: CAN-WRITE on 2 tables (T1, T2), NOT-CASE-SENSITIVE on 2 fields (T1.Id, \
             T2.Id), BUFFER-POOL on 2 indexes (T1.I, T2.I), INITIAL on 2 sequences (S1, S2). \
             An export leaves them out."
        )
    );
}

#[test]
fn what_no_load_reads_is_listed() {
    let odd = "UPDATE DATABASE \"?\"\n  MULTITENANCY yes\n\n\
               ADD CONSTRAINT \"One\" UNIQUE ON \"Alpha\"\n  ACTIVE\n\n\
               ADD CONSTRAINT \"Two\" UNIQUE ON \"Alpha\"\n  ACTIVE\n\n";
    let text = table(
        "Alpha",
        "  CAN-WRITE \"admin\"\n  FOREIGN-NAME \"a\"\n  MISC1 ?\n",
        "",
    ) + odd;
    let Ok(loaded) = Image::from_df(&text) else {
        panic!("the text is in the limits")
    };
    let list = loaded.image.not_kept(&text);
    assert_eq!(
        not_kept_sentence(&list).as_deref(),
        Some(
            "Not kept: MULTITENANCY of the database, CAN-WRITE on 1 table (Alpha), \
             FOREIGN-NAME on 1 table (Alpha), 2 constraints (One, Two). \
             An export leaves them out."
        )
    );
    assert!(!loaded.is_delta, "a whole schema");
}
