//! What a text with only `ADD` leaves of the tables that the image has.

use oxabl_schema_image::{Image, ObjectKey};

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{text}");
    loaded.image
}

/// The table `T` after `file` is added over `old`.
fn added(old: &str, file: &str) -> String {
    let image = load(old);
    let Ok(loaded) = image.add_df(file) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{file}");
    let Some(table) = loaded.image.object(&ObjectKey::table("T")) else {
        panic!("a table");
    };
    table.text().to_owned()
}

fn field(name: &str, position: u32, order: u32) -> String {
    format!(
        "ADD FIELD \"{name}\" OF \"T\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  POSITION {position}\n  ORDER {order}\n\n"
    )
}

fn index(name: &str, field: &str, more: &str) -> String {
    format!("ADD INDEX \"{name}\" ON \"T\"\n{more}  INDEX-FIELD \"{field}\" ASCENDING\n\n")
}

/// The part of `text` about the field or index `name`.
fn part<'t>(text: &'t str, name: &str) -> &'t str {
    let head = |part: &&str| {
        let line = part.lines().next().unwrap_or_default();
        !line.starts_with("ADD TABLE") && line.contains(&format!("\"{name}\""))
    };
    let Some(found) = text.split("\n\n").find(head) else {
        panic!("no {name} in {text}");
    };
    found
}

/// The position and the order of a field.
fn numbers(text: &str, name: &str) -> (u32, u32) {
    let part = part(text, name);
    let number = |word: &str| {
        let line = part.lines().find_map(|line| line.trim().strip_prefix(word));
        line.and_then(|n| n.trim().parse().ok())
            .unwrap_or_else(|| panic!("no {word} in {part}"))
    };
    (number("POSITION"), number("ORDER"))
}

fn primary(text: &str) -> Vec<&str> {
    let parts = text.split("\n\n").filter(|part| {
        part.starts_with("ADD INDEX") && part.lines().any(|line| line.trim() == "PRIMARY")
    });
    parts.filter_map(|part| part.split('"').nth(1)).collect()
}

const TABLE: &str = "ADD TABLE \"T\"\n\n";

#[test]
fn no_two_fields_get_one_position_or_one_order() {
    let old = [TABLE, &field("Keep", 2, 10), &field("Extra", 3, 20)].concat();
    let file = [TABLE, &field("Fresh", 2, 10), &field("Keep", 3, 20)].concat();
    let text = added(&old, &file);
    assert_eq!(numbers(&text, "Extra"), (3, 20), "{text}");
    assert_eq!(numbers(&text, "Fresh"), (4, 10), "{text}");
    assert_eq!(numbers(&text, "Keep"), (2, 11), "{text}");
    assert_eq!(added(&text, &file), text, "a second import changes nothing");
}

#[test]
fn a_field_of_both_takes_the_order_of_the_file_when_it_is_free() {
    let old = [TABLE, &field("Keep", 2, 10), &field("Extra", 3, 20)].concat();
    let moved = [TABLE, &field("Keep", 9, 40), &field("Fresh", 7, 50)].concat();
    let text = added(&old, &moved);
    assert_eq!(numbers(&text, "Keep"), (2, 40), "{text}");
    assert_eq!(numbers(&text, "Fresh"), (7, 50), "{text}");
    let taken = [TABLE, &field("Keep", 2, 20)].concat();
    let text = added(&old, &format!("{taken}{}", field("Fresh", 4, 10)));
    assert_eq!(numbers(&text, "Keep"), (2, 10), "{text}");
    assert_eq!(numbers(&text, "Fresh"), (4, 11), "{text}");
}

#[test]
fn the_primary_index_is_the_one_that_the_file_names_in_any_form() {
    let old = [
        TABLE,
        &field("A", 2, 10),
        &index("Side", "A", ""),
        &index("Old", "A", "  PRIMARY\n"),
    ]
    .concat();
    let file = |more: &str, after: &str| {
        let own = index("Own", "A", more);
        format!("{TABLE}{}{own}{after}", field("A", 2, 10))
    };
    let named = added(&old, &file("  PRIMARY\n", ""));
    assert_eq!(primary(&named), ["Own"], "{named}");
    let update = "UPDATE PRIMARY INDEX \"Own\" ON \"T\"\n\n";
    let updated = added(&old, &file("", update));
    assert_eq!(primary(&updated), ["Own"], "{updated}");
    let silent = added(&old, &file("", ""));
    assert_eq!(primary(&silent), ["Old"], "{silent}");
    let mut other = file("  PRIMARY\n", "");
    other = other.replace("\"T\"", "\"Other\"");
    let beside = added(&old, &(file("", "") + &other));
    assert_eq!(primary(&beside), ["Old"], "{beside}");
}

const FULL: &str = "ADD TABLE \"T\"\n  AREA \"Data\"\n  LABEL \"Old label\"\n  DESCRIPTION \"Old words\"\n  VALEXP \"yes\"\n  VALMSG \"Old message\"\n  DUMP-NAME \"oldname\"\n  CATEGORY \"Old kind\"\n  FROZEN\n  HIDDEN\n  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"old-create.p\" CRC \"?\"\n  TABLE-TRIGGER \"DELETE\" NO-OVERRIDE PROCEDURE \"old-delete.p\" CRC \"?\"\n\n";

#[test]
fn an_attribute_that_the_file_leaves_out_stays() {
    let old = format!("{FULL}{}", field("A", 2, 10));
    let head = load(FULL);
    let Some(head) = head.object(&ObjectKey::table("T")) else {
        panic!("a table");
    };
    let text = added(&old, &format!("{TABLE}{}", field("B", 3, 20)));
    for line in head.text().lines().filter(|line| !line.trim().is_empty()) {
        assert!(text.contains(line), "{line} is not in {text}");
    }
    assert!(head.text().lines().count() >= 11, "{}", head.text());
}

#[test]
fn an_attribute_that_the_file_names_wins() {
    let old = format!("{FULL}{}", field("A", 2, 10));
    let file = FULL.replace("Old ", "New ").replace("old", "new");
    let text = added(&old, &format!("{file}{}", field("A", 2, 10)));
    assert!(!text.contains("Old ") && !text.contains("old"), "{text}");
    assert_eq!(text.matches("New ").count(), 4, "{text}");
    assert_eq!(text.matches("TABLE-TRIGGER").count(), 2, "{text}");
}

#[test]
fn a_flag_that_only_the_file_has_is_set() {
    let old = format!("{TABLE}{}", field("A", 2, 10));
    for flag in [
        "FROZEN",
        "HIDDEN",
        "MULTITENANT YES",
        "KEEP-DEFAULT-AREA YES",
    ] {
        let word = flag.split(' ').next().unwrap_or_default();
        let with = format!("ADD TABLE \"T\"\n  {flag}\n\n{}", field("A", 2, 10));
        let more = format!("{TABLE}{}", field("B", 3, 20));
        assert!(added(&old, &with).contains(word), "{flag} of the file");
        assert!(added(&with, &more).contains(word), "{flag} of the image");
    }
}

#[test]
fn a_word_index_is_not_made_primary() {
    let text = field("A", 2, 10)
        .replace("integer", "character")
        .replace(">>9", "x(8)");
    let words = index("Words", "A", "  WORD\n");
    let file = [TABLE, &text, &words, &index("Plain", "A", "")].concat();
    let new = text
        .replace("\"A\"", "\"B\"")
        .replace("POSITION 2", "POSITION 3");
    let text = added(&[TABLE, &new].concat(), &file);
    assert_eq!(primary(&text), ["Plain"], "{text}");
}

/// Only a table that the text adds is merged: a change of a table does what it says.
#[test]
fn a_change_of_a_table_still_drops_its_field() {
    let old = [TABLE, &field("A", 2, 10), &field("B", 3, 20)].concat();
    let change = "UPDATE TABLE \"T\"\n  LABEL \"New\"\n\nDROP FIELD \"B\" OF \"T\"\n";
    let text = added(&old, change);
    assert!(
        text.contains("LABEL \"New\"") && !text.contains("\"B\""),
        "{text}"
    );
}
