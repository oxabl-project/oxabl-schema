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
