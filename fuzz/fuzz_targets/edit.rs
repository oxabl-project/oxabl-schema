//! Structured edits of the sample schema. An edit that applies gives an image whose text loads to
//! the same image, and the comparison of the two images agrees with their digests.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxabl_schema::{AttrText, DfEdit, ObjectRef, RenameHints};
use oxabl_schema_image::Image;
use std::sync::LazyLock;

const EDIT_COUNT_MAX: usize = 8;
const SPORTS: &str = include_str!("../../crates/image/tests/fixtures/sp2k.df");

static BASE: LazyLock<Option<Image>> =
    LazyLock::new(|| Image::from_df(SPORTS).ok().map(|loaded| loaded.image));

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
            .map(|_| char::from(b"abcXYZ-_#9 \"~."[usize::from(self.byte()) % 14]))
            .collect()
    }
}

fn edit(image: &Image, bytes: &mut Bytes<'_>) -> Option<DfEdit> {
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
    let keyword =
        (*bytes.pick(&["LABEL", "DESCRIPTION", "FORMAT", "HELP", "COLUMN-LABEL"])?).to_owned();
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

fuzz_target!(|data: &[u8]| {
    let Some(base) = BASE.as_ref() else {
        panic!("the sample schema loads");
    };
    let mut bytes = Bytes(data);
    let count = usize::from(bytes.byte()) % EDIT_COUNT_MAX + 1;
    let edits: Vec<DfEdit> = (0..count).filter_map(|_| edit(base, &mut bytes)).collect();
    let Ok(edited) = base.edit(&edits) else {
        return;
    };
    let written = edited.to_df();
    let Ok(again) = Image::from_df(&written) else {
        panic!("the edited text does not load:\n{written}");
    };
    assert_eq!(again.image.digest(), edited.digest());
    let changed = base.changed_keys(&edited);
    assert_eq!(changed.is_empty(), base.digest() == edited.digest());
    let compared = base.compare(&edited, &RenameHints::default());
    let untouched = compared.from.is_empty() && compared.to.is_empty();
    assert_eq!(changed.is_empty(), untouched);
});
