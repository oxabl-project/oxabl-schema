use oxabl_schema::{Field, SchemaType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Text,
    Number,
    Flag,
    Time,
}

fn family(data_type: &SchemaType) -> Option<Family> {
    match data_type {
        SchemaType::Character => Some(Family::Text),
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => Some(Family::Number),
        SchemaType::Logical => Some(Family::Flag),
        SchemaType::Date | SchemaType::Datetime | SchemaType::DatetimeTz => Some(Family::Time),
        _ => None,
    }
}

fn function_of(data_type: &SchemaType) -> Option<&'static str> {
    Some(match data_type {
        SchemaType::Character => "STRING",
        SchemaType::Integer => "INTEGER",
        SchemaType::Int64 => "INT64",
        SchemaType::Decimal => "DECIMAL",
        SchemaType::Logical => "LOGICAL",
        SchemaType::Date => "DATE",
        SchemaType::Datetime => "DATETIME",
        SchemaType::DatetimeTz => "DATETIME-TZ",
        _ => return None,
    })
}

/// The ABL function that converts a value of `from` to `to`: empty for the
/// same type, `None` when ABL has no such conversion.
pub(crate) fn conversion(from: &SchemaType, to: &SchemaType) -> Option<&'static str> {
    if from == to {
        return family(from).map(|_| "");
    }
    let (source, target) = (family(from)?, family(to)?);
    let allowed = source == target || source == Family::Text || target == Family::Text;
    if allowed && source == Family::Time && target == Family::Text {
        return Some("ISO-DATE");
    }
    allowed.then(|| function_of(to)).flatten()
}

/// An `integer` field that becomes `int64` and changes nothing else that
/// needs a new field.
pub(crate) fn widens_to_int64(from: &Field, to: &Field) -> bool {
    from.data_type == SchemaType::Integer
        && to.data_type == SchemaType::Int64
        && from.extent == to.extent
}

/// Whether the field changes in a way that no `UPDATE FIELD` makes.
pub(crate) fn needs_new_field(from: &Field, to: &Field) -> bool {
    (from.data_type != to.data_type || from.extent != to.extent) && !widens_to_int64(from, to)
}

/// Whether the data of the field can be copied to a field of the new form.
pub(crate) fn can_copy(from: &Field, to: &Field) -> bool {
    conversion(&from.data_type, &to.data_type).is_some()
}
