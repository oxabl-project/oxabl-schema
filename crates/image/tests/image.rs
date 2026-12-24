//! A schema goes in and out of an image without a loss.

use oxabl_schema::{AttrText, DfEdit, ObjectRef, RenameHints};
use oxabl_schema_image::{Image, ObjectKey};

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
    assert!(image.edit(&[rename("Item")]).is_err());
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
