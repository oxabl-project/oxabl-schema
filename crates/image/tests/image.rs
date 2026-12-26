//! A schema goes in and out of an image without a loss.

use oxabl_schema::{AttrText, DfEdit, ObjectRef, RenameHints};
use oxabl_schema_image::{Image, NAME_BYTES_MAX, ObjectKey, Trailer};

const SPORTS: &str = include_str!("fixtures/sp2k.df");

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded.image
}

#[test]
fn text_and_image_agree() {
    let image = load(SPORTS);
    assert!(image.len() > 20);
    let again = load(&image.to_df());
    assert_eq!(again, image);
    assert_eq!(again.digest(), image.digest());
}

#[test]
fn an_edit_changes_one_object_only() {
    let image = load(SPORTS);
    let label = AttrText {
        keyword: "LABEL".into(),
        value: Some("\"Buyer\"".into()),
    };
    let edit = DfEdit::SetAttribute {
        object: ObjectRef::field("customer", "Name"),
        attribute: label,
    };
    let edited = image.edit(&[edit]).expect("the edit is valid");
    assert_eq!(
        image.changed_keys(&edited),
        vec![ObjectKey::table("Customer")]
    );
    let compared = image.compare(&edited, &RenameHints::default());
    assert_eq!(compared.diff.tables.len(), 1);
    assert_eq!(compared.diff.tables[0].fields.len(), 1);
}

#[test]
fn a_rename_moves_the_object_and_refuses_a_name_in_use() {
    let image = load(SPORTS);
    let rename = |new_name: &str| DfEdit::Rename {
        object: ObjectRef::table("Customer"),
        new_name: new_name.into(),
    };
    let renamed = image.edit(&[rename("Buyer")]).expect("the name is free");
    assert_eq!(renamed.len(), image.len());
    assert!(renamed.table("customer").is_none());
    assert!(renamed.table("buyer").is_some());
    let taken = image
        .edit(&[rename("Item")])
        .map_err(|problem| problem.to_string());
    assert_eq!(taken, Err("Item is already there.".to_owned()));
    let missing = DfEdit::RemoveDirective {
        object: ObjectRef::table("Nobody"),
    };
    let missing = image
        .edit(&[missing])
        .map_err(|problem| problem.to_string());
    assert_eq!(missing, Err("Nobody is not there.".to_owned()));
}

#[test]
fn the_code_page_survives_a_text_of_any_length() {
    for length in 1..32 {
        let name = "n".repeat(length);
        let sequences: String = (0..40)
            .map(|at| format!("ADD SEQUENCE \"{name}{at}\"\n  INITIAL 0\n\n"))
            .collect();
        let image = load(&format!(
            "{sequences}.\nPSC\ncpstream=UTF-8\n.\n0000000000\n"
        ));
        assert_eq!(load(&image.to_df()).codepage(), Some("UTF-8"));
    }
}

#[test]
fn a_field_that_an_index_uses_stays() {
    let image = load(SPORTS);
    let remove = DfEdit::RemoveDirective {
        object: ObjectRef::field("Customer", "SalesRep"),
    };
    let Err(problem) = image.edit(&[remove]) else {
        panic!("the index SalesRep uses the field");
    };
    assert_eq!(
        problem.to_string(),
        "Customer has no field SalesRep, but its index SalesRep uses it. Change or remove the index first."
    );
    let unused = DfEdit::RemoveDirective {
        object: ObjectRef::field("Customer", "Fax"),
    };
    assert!(image.edit(&[unused]).is_ok());
}

fn field_text(image: &Image, table: &str, field: &str) -> String {
    let Some(table) = image.table(table) else {
        panic!("{table} is there");
    };
    let Some(field) = table.fields.iter().find(|f| f.display_name == field) else {
        panic!("{field} is there");
    };
    oxabl_schema::print_field(&table, field)
}

#[test]
fn plain_values_are_written_for_their_attribute() {
    let image = load(SPORTS);
    let name = ObjectRef::field("Customer", "Name");
    let set = |object: &ObjectRef, keyword: &str, value: Option<&str>| {
        image
            .set_attribute(object, keyword, value)
            .map(|edited| field_text(&edited, "Customer", &object.name))
            .map_err(|problem| problem.to_string())
    };
    let labelled = set(&name, "label", Some("Buyer \"big\"")).unwrap_or_default();
    assert!(
        labelled.contains("LABEL \"Buyer \"\"big\"\"\""),
        "{labelled}"
    );
    assert!(
        set(&name, "FORMAT", Some("x(12)"))
            .unwrap_or_default()
            .contains("FORMAT \"x(12)\"")
    );
    assert!(
        set(&name, "ORDER", Some("35"))
            .unwrap_or_default()
            .contains("ORDER 35")
    );
    assert!(
        set(&name, "MANDATORY", None)
            .unwrap_or_default()
            .contains("MANDATORY")
    );
    let refused = [
        (&name, "ORDER", Some("ten"), "ORDER takes a whole number."),
        (&name, "MANDATORY", Some("yes"), "MANDATORY takes no value."),
        (&name, "LABEL", None, "LABEL needs a value."),
        (
            &name,
            "COLOUR",
            Some("red"),
            "COLOUR is not an attribute of a field.",
        ),
    ];
    for (object, keyword, value, message) in refused {
        assert_eq!(set(object, keyword, value), Err(message.to_owned()));
    }
    let number = ObjectRef::field("Customer", "CustNum");
    assert_eq!(
        set(&number, "FORMAT", Some("yes/no")),
        Err("yes/no is not a format for integer fields.".to_owned())
    );
    assert_eq!(
        set(&number, "INITIAL", Some("many")),
        Err("many is not an initial value for integer fields.".to_owned())
    );
    let edited = image
        .set_attribute(&name, "LABEL", Some("Buyer"))
        .unwrap_or_default();
    assert_eq!(load(&edited.to_df()), edited);
}

#[test]
fn a_field_changes_its_type_in_place() {
    let image = load(SPORTS);
    let number = ObjectRef::field("Customer", "CustNum");
    let Ok(wide) = image.set_type(&number, "int64") else {
        panic!("integer becomes int64");
    };
    let text = field_text(&wide, "Customer", "CustNum");
    assert!(text.contains("AS int64"), "{text}");
    for kept in [
        "FORMAT \">>>>9\"",
        "INITIAL \"0\"",
        "LABEL \"Cust Num\"",
        "VALEXP",
    ] {
        assert!(text.contains(kept), "{kept} in {text}");
    }
    assert_eq!(
        wide.changed_keys(&image),
        vec![ObjectKey::table("Customer")]
    );
    let Ok(counted) = image.set_type(&ObjectRef::field("Customer", "Name"), "integer") else {
        panic!("an indexed character field becomes integer");
    };
    let text = field_text(&counted, "Customer", "Name");
    assert!(
        text.contains("FORMAT \"->,>>>,>>9\"") && text.contains("INITIAL \"0\""),
        "{text}"
    );
    assert!(text.contains("LABEL \"Name\""), "{text}");
    assert_eq!(load(&counted.to_df()), counted);
    let comments = ObjectRef::field("Customer", "Comments");
    let word = image
        .set_type(&comments, "integer")
        .map_err(|p| p.to_string());
    assert_eq!(
        word,
        Err("The word index Comments needs Comments to stay character.".to_owned())
    );
    assert!(image.set_type(&number, "blob").is_err());
}

#[test]
fn an_image_rebuilds_from_its_parts() {
    let image = load(SPORTS);
    assert!(!image.is_empty() && Image::default().is_empty());
    let tables = image.objects().filter(|o| o.key().is_table()).count();
    assert_eq!((tables, image.len() - tables), (25, 13));
    let Ok(again) = Image::from_schema(&image.schema(), Some("UTF-8".into())) else {
        panic!("the schema has few objects");
    };
    assert_eq!(again.digest(), image.digest());
    assert_eq!(again.print_options().codepage.as_deref(), Some("UTF-8"));
    let objects = image.objects().cloned().collect::<Vec<_>>();
    let codepage = image.codepage().map(str::to_owned);
    assert_eq!(Image::from_objects(objects, codepage), Ok(image.clone()));
    let customer = image.object(&ObjectKey::table("CUSTOMER"));
    assert!(customer.is_some_and(|object| object.text().starts_with("ADD TABLE \"Customer\"")));
}

#[test]
fn the_code_page_comes_from_any_trailer_that_names_one() {
    let cases = [
        (".\nPSC\ncpstream=UTF-8\n.\n0000000000\n", Some("UTF-8")),
        (
            ".\nPSC\nbufpool=yes\ncpstream=ISO8859-15\nnumformat=44,46\n.\n0000000042\n",
            Some("ISO8859-15"),
        ),
        (".\nPSC\ncpstream=UTF-8\n.\n", Some("UTF-8")),
        (".\nPSC\ncpstream=UTF-8\n.\n00000000001\n", Some("UTF-8")),
        (".\nPSC\ncpstream=UTF-8\n.\n00x\n", Some("UTF-8")),
        ("PSC\ncpstream=UTF-8\n.\n0000000000\n", Some("UTF-8")),
        (
            ".\nPSC\nnote=\"x\"\ncpstream=UTF-8\n.\n0000000000\n",
            Some("UTF-8"),
        ),
        (
            ".\r\nPSC\r\ncpstream=UTF-8\r\n.\r\n0000000000\r\n\u{1a}",
            Some("UTF-8"),
        ),
        (
            ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n\n# sent by someone\n",
            Some("UTF-8"),
        ),
        ("", None),
        (".\nPSC\n.\n0000000000\n", None),
        (".\nPSC\ncpstream=UTF 8\n.\n0000000000\n", None),
        (
            ".\nPSC\ncpstream=windows-1252\n.\n0000000000\n",
            Some("windows-1252"),
        ),
    ];
    let long = format!(".\nPSC\ncpstream={}\n.\n0000000000\n", "u".repeat(65));
    let cases = cases
        .iter()
        .map(|(t, c)| (t.to_string(), *c))
        .chain([(long, None)]);
    for (trailer, codepage) in cases {
        let text = format!("ADD SEQUENCE \"s\"\n  INITIAL 0\n\n{trailer}");
        let Ok(loaded) = Image::from_df(&text) else {
            panic!("the text is in the limits");
        };
        assert_eq!(loaded.image.codepage(), codepage, "{trailer}");
    }
}

/// The text of the object after `keyword` is set to `value`, or the problem.
fn set_value(
    image: &Image,
    object: &ObjectRef,
    keyword: &str,
    value: Option<&str>,
) -> Result<String, String> {
    let key = match object.kind {
        oxabl_schema::ObjectKind::Sequence => ObjectKey::sequence(&object.name),
        _ => ObjectKey::table(object.table.as_deref().unwrap_or(&object.name)),
    };
    image
        .set_attribute(object, keyword, value)
        .map(|edited| {
            edited
                .object(&key)
                .map(|o| o.text().to_owned())
                .unwrap_or_default()
        })
        .map_err(|problem| problem.to_string())
}

#[test]
fn every_kind_of_value_is_written_its_own_way() {
    let image = load(SPORTS);
    let sequence = ObjectRef::sequence("NextCustNum");
    let table = ObjectRef::table("Customer");
    let set = |object: &ObjectRef, keyword: &str, value: Option<&str>| {
        set_value(&image, object, keyword, value)
    };
    let written = [
        (&sequence, "INITIAL", Some("-5"), "INITIAL -5"),
        (&sequence, "MAX-VAL", Some("5000"), "MAX-VAL 5000"),
        (
            &sequence,
            "CYCLE-ON-LIMIT",
            Some("yes"),
            "CYCLE-ON-LIMIT yes",
        ),
        (&table, "DUMP-NAME", Some("buyers"), "DUMP-NAME \"buyers\""),
        (&table, "FROZEN", None, "FROZEN"),
        (
            &table,
            "CIPHER-NAME",
            Some("AES_CBC_128"),
            "CIPHER-NAME \"AES_CBC_128\"",
        ),
    ];
    for (object, keyword, value, text) in written {
        let result = set(object, keyword, value);
        assert!(
            result.as_ref().is_ok_and(|t| t.contains(text)),
            "{keyword}: {result:?}"
        );
    }
}

#[test]
fn values_that_do_not_fit_are_refused() {
    let image = load(SPORTS);
    let sequence = ObjectRef::sequence("NextCustNum");
    let table = ObjectRef::table("Customer");
    let set = |object: &ObjectRef, keyword: &str, value: Option<&str>| {
        set_value(&image, object, keyword, value)
    };
    let refused = [
        (
            &sequence,
            "INITIAL",
            Some("?"),
            "INITIAL takes a whole number.",
        ),
        (
            &sequence,
            "MAX-VAL",
            Some("lots"),
            "MAX-VAL takes a whole number.",
        ),
        (
            &sequence,
            "INCREMENT",
            Some("1.5"),
            "INCREMENT takes a whole number.",
        ),
        (
            &sequence,
            "CYCLE-ON-LIMIT",
            Some("maybe"),
            "CYCLE-ON-LIMIT takes yes or no.",
        ),
        (
            &table,
            "CIPHER-NAME",
            Some("AES CBC"),
            "CIPHER-NAME takes one word.",
        ),
        (
            &table,
            "CIPHER-NAME",
            Some(""),
            "CIPHER-NAME takes one word.",
        ),
        (
            &table,
            "TABLE-TRIGGER",
            Some("CREATE"),
            "TABLE-TRIGGER has several parts. Change it in the .df text of the table.",
        ),
    ];
    for (object, keyword, value, message) in refused {
        assert_eq!(
            set(object, keyword, value),
            Err(message.to_owned()),
            "{keyword}"
        );
    }
    let long = "x".repeat(32_001);
    assert!(set(&table, "LABEL", Some(&long)).is_err());
    assert!(set(&table, "LABEL", Some(&long[1..])).is_ok());
    let field = ObjectRef::field("Customer", "Name");
    let unknown = image.set_attribute(&field, "INITIAL", Some("?"));
    let text = unknown.map(|edited| field_text(&edited, "Customer", "Name"));
    assert!(
        text.as_ref().is_ok_and(|t| t.contains("INITIAL ?")),
        "{text:?}"
    );
}

#[test]
fn a_new_type_brings_its_own_defaults() {
    let image = load(SPORTS);
    let name = ObjectRef::field("Customer", "Name");
    let cases = [
        ("decimal", "FORMAT \"->>,>>9.99\"", "INITIAL \"0\""),
        ("logical", "FORMAT \"yes/no\"", "INITIAL \"no\""),
        ("date", "FORMAT \"99/99/99\"", "INITIAL ?"),
        (
            "datetime",
            "FORMAT \"99/99/9999 HH:MM:SS.SSS\"",
            "INITIAL ?",
        ),
        (
            "datetime-tz",
            "FORMAT \"99/99/9999 HH:MM:SS.SSS+HH:MM\"",
            "INITIAL ?",
        ),
        ("recid", "FORMAT \"x(30)\"", "INITIAL ?"),
    ];
    for (data_type, format, initial) in cases {
        let Ok(edited) = image.set_type(&name, data_type) else {
            panic!("Name becomes {data_type}");
        };
        let text = field_text(&edited, "Customer", "Name");
        assert!(
            text.contains(format) && text.contains(initial),
            "{data_type}: {text}"
        );
        assert_eq!(
            text.contains("DECIMALS 2"),
            data_type == "decimal",
            "{text}"
        );
    }
    let balance = ObjectRef::field("Customer", "Balance");
    let Ok(text) = image.set_type(&balance, "character") else {
        panic!("Balance becomes character");
    };
    let text = field_text(&text, "Customer", "Balance");
    assert!(!text.contains("DECIMALS"), "{text}");
    assert!(
        text.contains("INITIAL \"0\""),
        "a character field keeps the text 0: {text}"
    );
    let comments = ObjectRef::field("Customer", "Comments");
    let Ok(text) = image.set_type(&comments, "character") else {
        panic!("a field keeps its own type");
    };
    assert_eq!(text, image);
}

#[test]
fn a_type_change_drops_what_no_longer_fits() {
    let image = load(SPORTS);
    let retyped = |table: &str, field: &str, data_type: &str| {
        let object = ObjectRef::field(table, field);
        let Ok(edited) = image.set_type(&object, data_type) else {
            panic!("{field} becomes {data_type}");
        };
        field_text(&edited, table, field)
    };
    let password = retyped("Supplier", "Password", "integer");
    assert!(!password.contains("CASE-SENSITIVE"), "{password}");
    let balance = retyped("Customer", "Balance", "logical");
    assert!(balance.contains("INITIAL \"no\""), "{balance}");
    let raw = retyped("Customer", "Name", "raw");
    assert!(raw.contains("INITIAL \"\""), "{raw}");
    let text = "ADD TABLE \"t\"\n\nADD FIELD \"f\" OF \"t\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"?\"\n";
    let Ok(dated) = load(text).set_type(&ObjectRef::field("t", "f"), "date") else {
        panic!("f becomes date");
    };
    let dated = field_text(&dated, "t", "f");
    assert!(
        dated.contains("INITIAL ?") && !dated.contains("INITIAL \"?\""),
        "{dated}"
    );
}

#[test]
fn a_large_text_loads() {
    let mut text = String::new();
    for table in 0..400 {
        text.push_str(&format!("ADD TABLE \"t{table}\"\n\n"));
        for field in 0..40 {
            text.push_str(&format!(
                "ADD FIELD \"f{field}\" OF \"t{table}\" AS character\n  FORMAT \"x(8)\"\n  LABEL \"Field {field} of table {table}\"\n\n"
            ));
        }
    }
    assert!(text.len() > 1_100_000, "{}", text.len());
    assert_eq!(load(&text).len(), 400);
}

#[test]
fn a_whole_schema_with_a_directive_that_no_load_reads_is_no_delta() {
    let is_delta = |text: &str| Image::from_df(text).map(|loaded| loaded.is_delta);
    let skipped = [
        "\nADD CONSTRAINT \"pk\" PRIMARY INDEX \"i\" ON \"T\"\n",
        "\nUPDATE DATABASE \"?\"\n  FOREIGN-NAME \"x\"\n",
        "\nDROP CONSTRAINT \"pk\" ON \"T\"\n",
    ];
    for (text, delta) in [
        ("ADD TABLE \"T\"\n", false),
        (
            "ADD TABLE \"T\"\n\nADD FIELD \"a\" OF \"t\" AS integer\n",
            false,
        ),
        ("ADD FIELD \"a\" OF \"T\" AS integer\n", true),
        (
            "ADD TABLE \"T\"\n\nADD FIELD \"a\" OF \"U\" AS integer\n",
            true,
        ),
        ("DROP TABLE \"T\"\n", true),
        ("RENAME TABLE \"T\" TO \"U\"\n", true),
        ("UPDATE TABLE \"T\"\n  LABEL \"x\"\n", true),
    ] {
        assert_eq!(is_delta(text), Ok(delta), "{text}");
        for skipped in skipped {
            let text = format!("{text}{skipped}");
            assert_eq!(is_delta(&text), Ok(delta), "{text}");
        }
    }
}

/// Loads `text` over the image, and again behind so many empty lines that no short way applies.
fn over_both_ways(image: &Image, text: &str) -> Image {
    let apply = |text: &str| match image.apply_df(text) {
        Ok(loaded) => loaded,
        Err(error) => panic!("{error}: {text}"),
    };
    let short = apply(text);
    let long = apply(&format!("{}{text}", "\n".repeat(70_000)));
    assert_eq!(short.problems, long.problems, "{text}");
    assert_eq!(short.is_delta, long.is_delta, "{text}");
    assert!(
        short.image == long.image,
        "{:?} differ after {text}",
        long.image.changed_keys(&short.image)
    );
    short.image
}

#[test]
fn a_short_text_changes_an_image_as_a_long_one_does() {
    let mut image = load(SPORTS);
    let odd = "ADD TABLE \"it~\"em\"\n\nADD TABLE \"my table\"\n\nADD TABLE \"q'x\"\n";
    let field = |name: &str, table: &str| {
        format!(
            "ADD FIELD \"{name}\" OF \"{table}\" AS character\n  FORMAT \"x(8)\"\n  ORDER 900\n"
        )
    };
    let texts = [
        field("Nick", "Customer"),
        field("Nick", "CUSTOMER"),
        field("Nick", " Item "),
        field("Nick", "Nowhere"),
        "ADD FIELD Bare OF Customer AS integer\n".into(),
        "add field \"low\" of \"customer\" as integer\n".into(),
        "ADD FIELD \"Lost\" AS integer\n".into(),
        "ADD TABLE \"Item\"\n".into(),
        "ADD TABLE \"New\"\n".into(),
        format!("ADD TABLE \"Two\"\n\n{}", field("Nick", "Order")),
        "RENAME TABLE \"New\" TO \"Newer\"\n".into(),
        "RENAME TABLE \"Newer\" TO \"Item\"\n".into(),
        "RENAME FIELD \"Name\" OF \"Customer\" TO \"Full-Name\"\n".into(),
        "RENAME FIELD \"Full-Name\" OF \"Customer\" TO \"City\"\n".into(),
        "DROP INDEX \"Name\" ON \"Customer\"\n".into(),
        "DROP TABLE \"Salesrep\"\n".into(),
        "DROP TABLE \"Nowhere\"\n".into(),
        "DROP FIELD \"Fax\" OF \"Customer\"\n".into(),
        "UPDATE TABLE \"State\"\n  LABEL \"A ~\"state~\"\"\n".into(),
        "UPDATE FIELD \"City\" OF \"Customer\"\n  LABEL \"Item\"\n".into(),
        "UPDATE TABLE \"State\"\n  AREA \"Schema Area\"\n".into(),
        "ADD INDEX \"nick\" ON \"Customer\"\n  INDEX-FIELD \"Nick\" ASCENDING\n".into(),
        "UPDATE PRIMARY INDEX \"nick\" ON \"Customer\"\n".into(),
        "RENAME INDEX \"nick\" TO \"nick2\" ON \"Customer\"\n".into(),
        "ADD SEQUENCE \"Customer\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n".into(),
        "UPDATE SEQUENCE \"customer\"\n  INCREMENT 2\n".into(),
        "RENAME SEQUENCE \"Customer\" TO \"Buyers\"\n".into(),
        "DROP SEQUENCE \"Buyers\"\n".into(),
        odd.into(),
        field("a", "my table"),
        field("a", "q'x"),
        field("a", "it~\"em"),
        "DROP TABLE \"q'x\"\n".into(),
        field("b", "it\"\"em"),
        "UPDATE TABLE \"it~\"em\"\n  LABEL \"x\"\n".into(),
        "RENAME TABLE \"State\" TO \"it~\"em\"\n".into(),
        "DROP TABLE \"it\"\"em\"\n".into(),
        "UPDATE FIELD \"Na~me\" OF \"Cust~omer\"\n  LABEL \"x\"\n".into(),
        "DROP INDEX \"Name\" ON \"Cust~omer\"\n".into(),
        "DROP FIELD \"Name\" OF \"Cust~omer\"\n".into(),
        "UPDATE DATABASE \"?\"\n  FOREIGN-NAME \"x\"\n".into(),
        "ADD TABLE \"Caf\u{e9}\"\n".into(),
        format!(
            "{}.\nPSC\ncpstream=UTF-8\n.\n0000000100\n",
            field("Zip", "State")
        ),
        "# only a comment about \"Customer\"\n".into(),
        String::new(),
    ];
    let start = image.clone();
    for (place, text) in texts.iter().enumerate() {
        over_both_ways(&start, text);
        image = over_both_ways(&image, text);
        for later in texts.iter().skip(place % 11).step_by(11) {
            over_both_ways(&start, &format!("{text}\n{later}"));
        }
    }
    assert!(image.table("newer").is_some() || image.table("new").is_some());
    assert_eq!(image.codepage(), start.codepage());
}

#[test]
fn a_name_that_no_project_can_hold_is_left_out_and_told() {
    let named = |bytes: usize| format!("ADD TABLE \"{}\"\n\n", "n".repeat(bytes));
    for (bytes, tables) in [(NAME_BYTES_MAX, 1), (NAME_BYTES_MAX + 1, 0)] {
        let loaded = match Image::from_df(&named(bytes)) {
            Ok(loaded) => loaded,
            Err(error) => panic!("{error}"),
        };
        assert_eq!(loaded.image.len(), tables);
        assert_eq!(loaded.problems.len(), 1 - tables, "{:?}", loaded.problems);
    }
}

#[test]
fn a_file_that_is_cut_short_has_no_trailer() {
    let bytes = SPORTS.as_bytes();
    let Some(trailer) = Trailer::find(bytes) else {
        panic!("the sample has a trailer")
    };
    assert_eq!(bytes.get(trailer.at..trailer.at + 5), Some(&b".\nPSC"[..]));
    for end in (0..trailer.at).step_by(97) {
        assert_eq!(Trailer::find(&bytes[..end]), None, "{end} bytes");
    }
}

#[test]
fn a_schema_is_the_same_with_the_line_ends_of_any_system() {
    let text = "ADD TABLE \"Notes\"\n  DESCRIPTION \"one\ntwo\"\n  AREA \"Data\"\n\n";
    let unix = load(text);
    let windows = load(&text.replace('\n', "\r\n"));
    assert_eq!(windows.changed_keys(&unix), vec![]);
    assert!(windows.to_df().contains("one\ntwo"));
    assert_eq!(
        load(&SPORTS.replace('\n', "\r\n")).digest(),
        load(SPORTS).digest()
    );
}

#[test]
fn a_change_that_the_database_does_not_store_is_listed_with_its_object() {
    let image = load(SPORTS);
    let table = |keyword: &str, value: &str| AttrText {
        keyword: keyword.into(),
        value: Some(value.into()),
    };
    let edits = [
        DfEdit::SetAttribute {
            object: ObjectRef::table("Customer"),
            attribute: table("CATEGORY", "\"Sales\""),
        },
        DfEdit::SetAttribute {
            object: ObjectRef::field("Customer", "Name"),
            attribute: table("CAN-READ", "\"admin\""),
        },
        DfEdit::SetAttribute {
            object: ObjectRef::field("Customer", "Name"),
            attribute: table("CAN-WRITE", "\"admin\""),
        },
    ];
    let edited = image.edit(&edits).expect("the edits are valid");
    let compared = image.compare(&edited, &RenameHints::default());
    assert_eq!(
        image.changed_keys(&edited),
        vec![ObjectKey::table("Customer")]
    );
    assert!(compared.diff.is_empty());
    let listed: Vec<(String, String)> = compared
        .not_stored
        .iter()
        .map(|change| (change.object.clone(), change.keyword.clone()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Customer".to_owned(), "CATEGORY".to_owned()),
            ("Customer.Name".to_owned(), "CAN-READ".to_owned()),
            ("Customer.Name".to_owned(), "CAN-WRITE".to_owned()),
        ]
    );
    assert!(
        image
            .compare(&image, &RenameHints::default())
            .not_stored
            .is_empty()
    );
}
