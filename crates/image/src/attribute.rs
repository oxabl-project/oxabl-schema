use oxabl_schema::{
    AttrText, DfEdit, Field, ObjectKind, ObjectRef, SchemaType, attribute_keywords, fold_atom,
    parse_display_format, parse_initial,
};

use crate::{EditProblem, Image};

/// The longest plain value of an attribute.
const VALUE_BYTES_MAX: usize = 32_000;

/// How a plain value is written in a `.df` text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// No value: the keyword alone.
    Flag,
    /// A whole number of zero or more.
    Count,
    /// A whole number with a sign, or `?` where `unknown` allows it.
    Number {
        unknown: bool,
    },
    YesNo,
    /// A word without quotes, such as `AES_CBC_128` or `100M`.
    Word,
    /// A quoted string, or `?` for the unknown value.
    Initial,
    /// A quoted string.
    Text,
    /// An attribute of several parts, which a plain value cannot set.
    Parts,
}

fn shape(kind: ObjectKind, keyword: &str) -> Shape {
    match (kind, keyword) {
        (
            _,
            "CASE-SENSITIVE" | "NOT-CASE-SENSITIVE" | "NULL-ALLOWED" | "MANDATORY" | "FROZEN"
            | "HIDDEN" | "KEEP-DEFAULT-AREA" | "MULTITENANT" | "INACTIVE" | "IS-LOCAL" | "PRIMARY"
            | "UNIQUE" | "WORD",
        ) => Shape::Flag,
        (ObjectKind::Sequence, "INITIAL" | "INCREMENT") => Shape::Number { unknown: false },
        (ObjectKind::Sequence, "MIN-VAL" | "MAX-VAL") => Shape::Number { unknown: true },
        (
            _,
            "DECIMALS" | "EXTENT" | "MAX-WIDTH" | "ORDER" | "POSITION" | "LOB-BYTES" | "CLOB-TYPE"
            | "LENGTH" | "SQL-WIDTH",
        ) => Shape::Count,
        (_, "CYCLE-ON-LIMIT" | "ENCRYPTION") => Shape::YesNo,
        (_, "CIPHER-NAME" | "LOB-SIZE") => Shape::Word,
        (_, "TABLE-TRIGGER" | "FIELD-TRIGGER" | "INDEX-FIELD") => Shape::Parts,
        (ObjectKind::Field, "INITIAL") => Shape::Initial,
        _ => Shape::Text,
    }
}

fn problem(message: String) -> EditProblem {
    EditProblem::Value(message)
}

/// The `.df` text of an attribute with a plain value, as a person writes it: `Customer` for
/// `LABEL`, `x(8)` for `FORMAT`, `10` for `ORDER`, no value for `MANDATORY`.
///
/// # Errors
///
/// [`EditProblem::Value`] when the keyword is not an attribute of the kind or the value does
/// not fit it.
pub fn attribute_text(
    kind: ObjectKind,
    keyword: &str,
    value: Option<&str>,
) -> Result<AttrText, EditProblem> {
    let keyword = keyword.trim().to_ascii_uppercase();
    if !attribute_keywords(kind).any(|known| known == keyword) {
        let kind = kind.keyword().to_ascii_lowercase();
        return Err(problem(format!(
            "{keyword} is not an attribute of a {kind}."
        )));
    }
    let shape = shape(kind, &keyword);
    let value = written(shape, &keyword, value)?;
    Ok(AttrText { keyword, value })
}

fn written(
    shape: Shape,
    keyword: &str,
    value: Option<&str>,
) -> Result<Option<String>, EditProblem> {
    let Some(value) = value else {
        return match shape {
            Shape::Flag => Ok(None),
            _ => Err(problem(format!("{keyword} needs a value."))),
        };
    };
    if value.len() > VALUE_BYTES_MAX {
        return Err(problem(format!("The value of {keyword} is too long.")));
    }
    let trimmed = value.trim();
    let fits = |ok: bool, what: &str| {
        if ok {
            Ok(Some(trimmed.to_owned()))
        } else {
            Err(problem(format!("{keyword} takes {what}.")))
        }
    };
    match shape {
        Shape::Flag => Err(problem(format!("{keyword} takes no value."))),
        Shape::Count => fits(trimmed.parse::<u32>().is_ok(), "a whole number"),
        Shape::Number { unknown } => fits(
            trimmed.parse::<i64>().is_ok() || (unknown && trimmed == "?"),
            "a whole number",
        ),
        Shape::YesNo => fits(matches!(trimmed, "yes" | "no"), "yes or no"),
        Shape::Word => fits(word(trimmed), "one word"),
        Shape::Parts => Err(problem(format!(
            "{keyword} has several parts. Change it in the .df text of the table."
        ))),
        Shape::Initial if trimmed == "?" => Ok(Some("?".to_owned())),
        Shape::Initial | Shape::Text => Ok(Some(quote(value))),
    }
}

fn word(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

/// A `.df` string: in double quotes, with each quote doubled.
fn quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        if character == '"' {
            quoted.push('"');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

impl Image {
    /// Sets one attribute to a plain value, as [`attribute_text`] reads it. A `FORMAT` or an
    /// `INITIAL` of a field must fit the type of the field.
    ///
    /// # Errors
    ///
    /// [`EditProblem`] when the value does not fit or the edit is not valid.
    pub fn set_attribute(
        &self,
        object: &ObjectRef,
        keyword: &str,
        value: Option<&str>,
    ) -> Result<Image, EditProblem> {
        let attribute = attribute_text(object.kind, keyword, value)?;
        if object.kind == ObjectKind::Field {
            self.check_field_value(object, &attribute)?;
        }
        self.edit(&[DfEdit::SetAttribute {
            object: object.clone(),
            attribute,
        }])
    }

    fn check_field_value(
        &self,
        object: &ObjectRef,
        attribute: &AttrText,
    ) -> Result<(), EditProblem> {
        let Some(mut field) = self.field(object) else {
            return Ok(());
        };
        let value = attribute.value.as_deref().unwrap_or_default();
        let plain = unquote(value);
        let kind = type_name(&field.data_type).to_owned();
        match attribute.keyword.as_str() {
            "FORMAT" if parse_display_format(&plain, &field.data_type).is_err() => Err(problem(
                format!("{plain} is not a format for {kind} fields."),
            )),
            "INITIAL" => {
                let marker = fold_atom(Field::INITIAL_QUOTED);
                field.extras.retain(|(key, _)| *key != marker);
                if value != "?" && plain == "?" {
                    field.extras.push((marker, "1".to_owned()));
                }
                field.initial = Some(plain.clone());
                match parse_initial(&field) {
                    Ok(_) => Ok(()),
                    Err(_) => Err(problem(format!(
                        "{plain} is not an initial value for {kind} fields."
                    ))),
                }
            }
            _ => Ok(()),
        }
    }

    /// The field that `object` names, from its table.
    pub(crate) fn field(&self, object: &ObjectRef) -> Option<Field> {
        let table = self.table(object.table.as_deref()?)?;
        table
            .fields
            .into_iter()
            .find(|field| field.display_name.eq_ignore_ascii_case(&object.name))
    }
}

fn unquote(value: &str) -> String {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(|| value.to_owned(), |inner| inner.replace("\"\"", "\""))
}

/// The name of a data type as a `.df` writes it after `AS`.
pub(crate) fn type_name(data_type: &SchemaType) -> &str {
    match data_type {
        SchemaType::Integer => "integer",
        SchemaType::Int64 => "int64",
        SchemaType::Decimal => "decimal",
        SchemaType::Character => "character",
        SchemaType::Longchar => "longchar",
        SchemaType::Logical => "logical",
        SchemaType::Date => "date",
        SchemaType::Datetime => "datetime",
        SchemaType::DatetimeTz => "datetime-tz",
        SchemaType::Handle => "handle",
        SchemaType::Raw => "raw",
        SchemaType::Recid => "recid",
        SchemaType::Rowid => "rowid",
        SchemaType::Blob => "blob",
        SchemaType::Clob => "clob",
        SchemaType::Unknown(name) => name.as_str(),
        SchemaType::Error => "unknown",
    }
}
