//! What an object of a stored text is, and how an image takes objects of another one.

use oxabl_schema_image::{Image, Object, ObjectKey};

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{text}");
    loaded.image
}

/// A store gives the text back with the key that it kept, and a damaged one must not pass.
#[test]
fn a_stored_text_is_an_object_only_under_its_own_name() {
    let image = load(
        "ADD SEQUENCE \"Next\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\nADD TABLE \"Order\"\n\nADD TABLE \"it\"\"em\"\n",
    );
    assert_eq!(image.len(), 3);
    for object in image.objects() {
        let read = Object::read(object.key().clone(), object.text().to_owned());
        assert_eq!(read.as_ref(), Some(object.as_ref()));
    }
    let table = |name: &str, text: &str| Object::read(ObjectKey::table(name), text.to_owned());
    let sequence = |name: &str, text: &str| Object::read(ObjectKey::sequence(name), text.into());
    let order = "ADD TABLE \"Order\"\n\n";
    assert!(table("ORDER", order).is_some());
    assert_eq!(table("Orde", order), None);
    assert_eq!(table("Orders", order), None);
    assert_eq!(table("Other", order), None);
    assert_eq!(table("", "ADD TABLE \"\"\n\n"), None);
    assert_eq!(table("Order", ""), None);
    assert_eq!(table("Order", "DROP TABLE \"Order\"\n"), None);
    assert_eq!(table("Order", &format!("\n{order}")), None);
    assert_eq!(sequence("Order", order), None);
    assert_eq!(table("Next", "ADD SEQUENCE \"Next\"\n  INITIAL 1\n"), None);
}

#[test]
fn an_image_takes_the_objects_of_another_and_keeps_its_code_page() {
    let own = load("ADD TABLE \"A\"\n\nADD TABLE \"B\"\n").with_codepage(Some("ISO8859-1".into()));
    let other = load("ADD TABLE \"b\"\n  LABEL \"New\"\n\nADD TABLE \"C\"\n")
        .with_codepage(Some("UTF-8".into()));
    let Ok(both) = own.with_objects_of(&other) else {
        panic!("the images have few objects");
    };
    assert_eq!(both.codepage(), Some("ISO8859-1"));
    assert_eq!(both.len(), 3);
    for (from, name) in [(&own, "a"), (&other, "b"), (&other, "c")] {
        let key = ObjectKey::table(name);
        assert_eq!(both.object(&key), from.object(&key), "{name}");
    }
}
