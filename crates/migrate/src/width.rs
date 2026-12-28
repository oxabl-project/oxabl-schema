use oxabl_schema::{AttrText, DfEdit, ObjectRef};
use oxabl_schema_image::{Compared, Image};

/// The most fields that one plan sets a width on.
const EDITS_MAX: usize = 100_000;

/// `to` with the width of `from` where `to` sets no width: a change of format keeps the width
/// of the database.
pub(crate) fn kept(to: &Image, compared: &Compared) -> Option<Image> {
    let mut edits = Vec::new();
    for table in &compared.diff.tables {
        for field in &table.fields {
            let width = field.attributes.iter().find(|c| c.keyword == "MAX-WIDTH");
            let Some((Some(old), None)) = width.map(|c| (&c.old, &c.new)) else {
                continue;
            };
            let object = ObjectRef::field(&table.name, &field.name);
            edits.push(DfEdit::SetAttribute {
                object,
                attribute: AttrText {
                    keyword: "MAX-WIDTH".to_string(),
                    value: Some(old.clone()),
                },
            });
            if edits.len() == EDITS_MAX {
                break;
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    to.edit(&edits).ok()
}
