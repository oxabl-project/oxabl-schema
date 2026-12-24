use std::collections::BTreeSet;

use oxabl_schema::{
    Field, ObjectRef, SchemaType, fold_atom, parse_display_format, parse_initial, print_table,
};

use crate::attribute::type_name;
use crate::{EditProblem, Image, ObjectKey};

/// The types a field can take in place. A blob or a clob needs a new field.
const TYPES: [&str; 11] = [
    "character",
    "integer",
    "int64",
    "decimal",
    "logical",
    "date",
    "datetime",
    "datetime-tz",
    "raw",
    "recid",
    "rowid",
];

/// The `FORMAT` and `INITIAL` that a field of the type starts with.
fn defaults(data_type: &SchemaType) -> (&'static str, &'static str) {
    match data_type {
        SchemaType::Character => ("x(8)", ""),
        SchemaType::Integer | SchemaType::Int64 => ("->,>>>,>>9", "0"),
        SchemaType::Decimal => ("->>,>>9.99", "0"),
        SchemaType::Logical => ("yes/no", "no"),
        SchemaType::Date => ("99/99/99", "?"),
        SchemaType::Datetime => ("99/99/9999 HH:MM:SS.SSS", "?"),
        SchemaType::DatetimeTz => ("99/99/9999 HH:MM:SS.SSS+HH:MM", "?"),
        _ => ("x(8)", "?"),
    }
}

fn problem(message: String) -> EditProblem {
    EditProblem::Value(message)
}

impl Image {
    /// Changes the data type of a field in place. Every other attribute stays when it still fits
    /// the new type; a `FORMAT` or an `INITIAL` that does not becomes the default of the type.
    ///
    /// # Errors
    ///
    /// [`EditProblem`] when the type is not one a field can take in place, the field is not
    /// there, or a word index uses the field and the new type is not `character`.
    pub fn set_type(&self, object: &ObjectRef, data_type: &str) -> Result<Image, EditProblem> {
        let wanted = data_type.trim().to_ascii_lowercase();
        if !TYPES.contains(&wanted.as_str()) {
            return Err(problem(format!(
                "A field cannot become {wanted} in place. Use one of: {}.",
                TYPES.join(", ")
            )));
        }
        let data_type = SchemaType::classify(&wanted);
        let table_name = object.table.as_deref().unwrap_or_default();
        let Some(mut table) = self.table(table_name) else {
            return Err(problem(format!("{table_name} is not there.")));
        };
        let Some(field) = table
            .fields
            .iter_mut()
            .find(|field| field.display_name.eq_ignore_ascii_case(&object.name))
        else {
            return Err(problem(format!("{} is not there.", object.name)));
        };
        if matches!(field.data_type, SchemaType::Blob | SchemaType::Clob) {
            let kind = type_name(&field.data_type);
            return Err(problem(format!(
                "A {kind} field keeps its type. Add a new field instead."
            )));
        }
        if field.data_type == data_type {
            return Ok(self.clone());
        }
        retype(field, data_type);
        let name = field.name.clone();
        let word = table
            .indexes
            .iter()
            .find(|index| index.word && index.fields.iter().any(|used| used.name == name));
        if let (Some(index), false) = (word, wanted == "character") {
            return Err(problem(format!(
                "The word index {} needs {} to stay character.",
                index.display_name, object.name
            )));
        }
        self.replace_text(ObjectKey::table(&table.display_name), &print_table(&table))
    }

    /// Puts the object of `text` in the place of `key`.
    fn replace_text(&self, key: ObjectKey, text: &str) -> Result<Image, EditProblem> {
        let part = Image::from_df(text).map_err(EditProblem::Image)?;
        if let Some(problem) = part.problems.into_iter().next() {
            return Err(EditProblem::Load(problem));
        }
        self.replace(&BTreeSet::from([key]), &part.image)
    }
}

/// The field with the new type and each attribute that still fits it.
fn retype(field: &mut Field, data_type: SchemaType) {
    let (format, initial) = defaults(&data_type);
    let format_fits = field
        .format
        .as_deref()
        .is_some_and(|text| parse_display_format(text, &data_type).is_ok())
        && (data_type != SchemaType::Logical
            || field.format.as_deref().is_some_and(|f| f.contains('/')));
    if !format_fits {
        field.format = Some(format.to_owned());
    }
    field.decimals = match data_type {
        SchemaType::Decimal => field.decimals.or(Some(2)),
        _ => None,
    };
    if data_type != SchemaType::Character {
        field.case_sensitive = false;
    }
    let text = matches!(data_type, SchemaType::Character | SchemaType::Raw);
    field.data_type = data_type;
    let empty = field.initial.as_deref() == Some("") && !text;
    if empty || field.initial.is_none() || parse_initial(field).is_err() {
        let marker = fold_atom(Field::INITIAL_QUOTED);
        field.extras.retain(|(key, _)| *key != marker);
        field.initial = Some(initial.to_owned());
    }
}
