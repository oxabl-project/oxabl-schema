use oxabl_schema::{
    AttrChange, AttrText, DfEdit, Field, FieldDiff, ObjectChange, ObjectRef, SchemaType, TableDiff,
    parse_display_format,
};
use oxabl_schema_image::{Compared, Image};

/// The most fields that one plan sets a width on.
const EDITS_MAX: usize = 100_000;

/// The `MAX-WIDTH` that OpenEdge 12.8 gives a field whose `.df` sets none.
/// `None` for a type that has no width, such as `BLOB`.
#[must_use]
pub fn default_max_width(field: &Field) -> Option<u32> {
    let extent = field.extent.filter(|extent| *extent > 0);
    let text = || display_width(field).map(|width| width.saturating_mul(2));
    let (one, element) = match field.data_type {
        SchemaType::Character | SchemaType::Raw => {
            let width = text()?;
            (width, width.saturating_add(2))
        }
        SchemaType::Date => (4, text()?.saturating_add(2)),
        SchemaType::Integer => (4, 8),
        SchemaType::Int64 => (8, 8),
        SchemaType::Logical => (1, 8),
        SchemaType::Decimal => (15 + field.decimals.unwrap_or(0), 14),
        SchemaType::Datetime => (8, 10),
        SchemaType::DatetimeTz => (12, 14),
        SchemaType::Recid => (8, 16),
        _ => return None,
    };
    Some(match extent {
        Some(extent) => element.saturating_mul(extent),
        None => one,
    })
}

/// The width of the display format, or of the default format of the type.
fn display_width(field: &Field) -> Option<u32> {
    let default = match field.data_type {
        SchemaType::Date => "99/99/99",
        _ => "x(8)",
    };
    let format = field.format.as_deref().unwrap_or(default);
    parse_display_format(format, &field.data_type)
        .ok()
        .map(|format| format.width)
}

fn effective(width: Option<&str>, field: Option<&Field>) -> Option<u32> {
    match width {
        Some(text) => text.trim().parse().ok(),
        None => field.and_then(default_max_width),
    }
}

/// Whether a change of `MAX-WIDTH` only spells out the width that OpenEdge
/// gives the side that sets none.
pub(crate) fn same_width(change: &AttrChange, from: Option<&Field>, to: Option<&Field>) -> bool {
    change.keyword == "MAX-WIDTH"
        && (change.old.is_none() || change.new.is_none())
        && effective(change.old.as_deref(), from).is_some()
        && effective(change.old.as_deref(), from) == effective(change.new.as_deref(), to)
}

/// The fields of both sides of a field change.
pub(crate) fn pair<'c>(
    compared: &'c Compared,
    table: &TableDiff,
    field: &FieldDiff,
) -> (Option<&'c Field>, Option<&'c Field>) {
    let old_table = match &table.change {
        ObjectChange::Renamed { from } => from.as_str(),
        _ => table.name.as_str(),
    };
    let old_field = match &field.change {
        ObjectChange::Renamed { from } => from.as_str(),
        _ => field.name.as_str(),
    };
    let from = (compared.from.table(old_table)).and_then(|t| t.field(old_field));
    let to = (compared.to.table(&table.name)).and_then(|t| t.field(&field.name));
    (from, to)
}

/// `to` with the width of `from` where the two widths differ only because
/// one side leaves it to OpenEdge, and where `to` sets no width: a change
/// of format keeps the width of the database.
pub(crate) fn kept(to: &Image, compared: &Compared) -> Option<Image> {
    let mut edits = Vec::new();
    for table in &compared.diff.tables {
        for field in &table.fields {
            let (from, to_field) = pair(compared, table, field);
            let keeps = |c: &&AttrChange| {
                same_width(c, from, to_field)
                    || (c.keyword == "MAX-WIDTH" && c.old.is_some() && c.new.is_none())
            };
            let Some(change) = field.attributes.iter().find(keeps) else {
                continue;
            };
            let object = ObjectRef::field(&table.name, &field.name);
            edits.push(match &change.old {
                Some(old) => DfEdit::SetAttribute {
                    object,
                    attribute: AttrText {
                        keyword: "MAX-WIDTH".to_string(),
                        value: Some(old.clone()),
                    },
                },
                None => DfEdit::RemoveAttribute {
                    object,
                    keyword: "MAX-WIDTH".to_string(),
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
