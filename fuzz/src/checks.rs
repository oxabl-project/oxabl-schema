//! The rules that the fuzz targets hold the image to. The replay of `fuzz/findings` in the tests
//! of the image crate includes this file too.

use oxabl_schema::{AttrText, DfEdit, ObjectRef, RenameHints};
use oxabl_schema_image::{Image, NAMES_SHOWN_MAX, not_kept_sentence};

const EDIT_COUNT_MAX: usize = 8;
const ATTRIBUTES: [&str; 5] = ["LABEL", "DESCRIPTION", "FORMAT", "HELP", "COLUMN-LABEL"];
const WORD_BYTES: &[u8; 14] = b"abcXYZ-_#9 \"~.";
const PLAIN_KEYWORDS: [&str; 8] = [
    "LABEL",
    "FORMAT",
    "INITIAL",
    "ORDER",
    "MANDATORY",
    "DECIMALS",
    "HELP",
    "VALEXP",
];
const TYPES: [&str; 8] = [
    "character",
    "integer",
    "int64",
    "decimal",
    "logical",
    "date",
    "datetime-tz",
    "blob",
];

/// Any text that loads gives an image whose text loads to the same image.
pub fn df(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(loaded) = Image::from_df(text) else {
        return;
    };
    canonical(&loaded.image);
    not_kept(&loaded.image, text);
}

/// What a load does not keep is told with names, and the written text keeps all of it.
fn not_kept(image: &Image, text: &str) {
    let list = image.not_kept(text);
    for entry in &list {
        assert!(entry.objects > 0 && !entry.names.is_empty());
        assert!(entry.names.len() <= NAMES_SHOWN_MAX && entry.names.len() <= entry.objects);
    }
    assert_eq!(not_kept_sentence(&list).is_some(), !list.is_empty());
    let written = image.to_df();
    let again = image.not_kept(&written);
    assert!(
        again.is_empty(),
        "the written text leaves out {again:?}:\n{written}"
    );
}

/// The text of the image loads to the same image.
fn canonical(image: &Image) {
    let written = image.to_df();
    let Ok(again) = Image::from_df(&written) else {
        panic!("the written text does not load:\n{written}");
    };
    if again.image != *image {
        let changed = image.changed_keys(&again.image);
        panic!("the written text loads to another image: {changed:?}\n{written}");
    }
    assert_eq!(again.image.to_df(), written);
}

/// Edits that the input chooses, made on `base`. An edit that applies gives a canonical image
/// in which every index uses fields of its table, and the comparison agrees with the digests.
pub fn edit(base: &Image, data: &[u8]) {
    let mut bytes = Bytes(data);
    let count = usize::from(bytes.byte()) % EDIT_COUNT_MAX + 1;
    let edits: Vec<DfEdit> = (0..count)
        .filter_map(|_| choose_edit(base, &mut bytes))
        .collect();
    let Ok(edited) = base.edit(&edits) else {
        return;
    };
    let edited = plain_step(&edited, &mut bytes).unwrap_or(edited);
    canonical(&edited);
    for key in base
        .changed_keys(&edited)
        .iter()
        .filter(|key| key.is_table())
    {
        let Some(table) = edited.table(key.name()) else {
            continue;
        };
        for index in &table.indexes {
            for used in &index.fields {
                let found = table.fields.iter().any(|field| field.name == used.name);
                assert!(
                    found,
                    "{} uses {}, which is gone",
                    index.display_name, used.display_name
                );
            }
        }
    }
    let changed = base.changed_keys(&edited);
    assert_eq!(changed.is_empty(), base.digest() == edited.digest());
    let compared = base.compare(&edited, &RenameHints::default());
    let untouched = compared.from.is_empty() && compared.to.is_empty();
    assert_eq!(changed.is_empty(), untouched);
}

/// One more change through a plain value or a new data type, when the input asks for it.
fn plain_step(image: &Image, bytes: &mut Bytes<'_>) -> Option<Image> {
    let step = bytes.byte() % 3;
    if step == 0 {
        return None;
    }
    let object = choose_field(image, bytes)?;
    if step == 1 {
        let keyword = *bytes.pick(&PLAIN_KEYWORDS)?;
        let value = (!bytes.byte().is_multiple_of(4)).then(|| bytes.word());
        return image.set_attribute(&object, keyword, value.as_deref()).ok();
    }
    let data_type = *bytes.pick(&TYPES)?;
    image.set_type(&object, data_type).ok()
}

fn choose_field(image: &Image, bytes: &mut Bytes<'_>) -> Option<ObjectRef> {
    let tables: Vec<&str> = image
        .objects()
        .filter(|object| object.key().is_table())
        .map(|object| object.key().name())
        .collect();
    let table_name = (*bytes.pick(&tables)?).to_owned();
    let table = image.table(&table_name)?;
    let field = bytes.pick(&table.fields)?;
    Some(ObjectRef::field(&table_name, &field.display_name))
}

/// Reads choices from the input, and zero when it runs out.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn byte(&mut self) -> u8 {
        let (first, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        *first
    }

    fn pick<'b, T>(&mut self, items: &'b [T]) -> Option<&'b T> {
        let index = usize::from(self.byte());
        items.get(index % items.len().max(1))
    }

    fn word(&mut self) -> String {
        let length = usize::from(self.byte() % 12);
        (0..length)
            .map(|_| char::from(WORD_BYTES[usize::from(self.byte()) % WORD_BYTES.len()]))
            .collect()
    }
}

fn choose_edit(image: &Image, bytes: &mut Bytes<'_>) -> Option<DfEdit> {
    let tables: Vec<&str> = image
        .objects()
        .filter(|object| object.key().is_table())
        .map(|object| object.key().name())
        .collect();
    let table_name = (*bytes.pick(&tables)?).to_owned();
    let table = image.table(&table_name)?;
    let field = bytes
        .pick(&table.fields)
        .map(|field| field.name.to_string());
    let object = match (bytes.byte() % 2, field) {
        (0, Some(field)) => ObjectRef::field(&table_name, &field),
        _ => ObjectRef::table(&table_name),
    };
    let keyword = (*bytes.pick(&ATTRIBUTES)?).to_owned();
    Some(match bytes.byte() % 4 {
        0 => DfEdit::SetAttribute {
            object,
            attribute: AttrText {
                keyword,
                value: Some(format!("\"{}\"", bytes.word())),
            },
        },
        1 => DfEdit::RemoveAttribute { object, keyword },
        2 => DfEdit::Rename {
            object,
            new_name: bytes.word(),
        },
        _ => DfEdit::RemoveDirective { object },
    })
}
