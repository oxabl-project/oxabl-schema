use std::collections::BTreeSet;
use std::fmt;

use oxabl_schema::{DfEdit, EditError, ObjectKind, apply_text, parse_df_tree, plan_edits};

use crate::{FILE, Image, ImageError, ObjectKey};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditProblem {
    Edit(EditError),
    /// The new text has an error that the loader names.
    Load(String),
    /// An object with this name is already there.
    NameTaken(String),
    /// A field is gone while an index of its table still uses it.
    FieldInIndex {
        table: String,
        field: String,
        index: String,
    },
    Image(ImageError),
    /// A plain value or a type that does not fit, with the reason.
    Value(String),
}

impl fmt::Display for EditProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditProblem::Edit(error) => write_edit_error(formatter, error),
            EditProblem::Load(message) => formatter.write_str(message),
            EditProblem::NameTaken(name) => write!(formatter, "{name} is already there."),
            EditProblem::FieldInIndex {
                table,
                field,
                index,
            } => write!(
                formatter,
                "{table} has no field {field}, but its index {index} uses it. Change or remove the index first."
            ),
            EditProblem::Image(error) => error.fmt(formatter),
            EditProblem::Value(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for EditProblem {}

impl Image {
    /// Makes every edit, or none.
    ///
    /// # Errors
    ///
    /// [`EditProblem`] when an edit is not valid or the result does not load.
    pub fn edit(&self, edits: &[DfEdit]) -> Result<Image, EditProblem> {
        let touched: BTreeSet<ObjectKey> = edits.iter().filter_map(owner_of).collect();
        let before: String = touched
            .iter()
            .filter_map(|key| self.objects.get(key))
            .map(|o| o.text())
            .collect();
        let tree = parse_df_tree(&before, FILE);
        let plan = plan_edits(&tree, edits).map_err(EditProblem::Edit)?;
        let after = apply_text(&before, &plan);
        let part = Image::from_df(&after).map_err(EditProblem::Image)?;
        if let Some(problem) = part.problems.into_iter().next() {
            return Err(EditProblem::Load(problem));
        }
        if let Some(problem) = index_without_field(&part.image) {
            return Err(problem);
        }
        self.replace(&touched, &part.image)
    }

    /// Removes `keys` and puts in every object of `part`.
    pub(crate) fn replace(
        &self,
        keys: &BTreeSet<ObjectKey>,
        part: &Image,
    ) -> Result<Image, EditProblem> {
        let mut objects = self.objects.clone();
        for key in keys {
            objects.remove(key);
        }
        for object in part.objects() {
            let replaced = objects.insert(object.key().clone(), object.clone());
            if replaced.is_some() {
                let name = object
                    .text()
                    .split('"')
                    .nth(1)
                    .unwrap_or(object.key().name());
                return Err(EditProblem::NameTaken(name.to_owned()));
            }
        }
        let codepage = self.codepage.clone();
        Image::from_objects(objects.into_values(), codepage).map_err(EditProblem::Image)
    }
}

/// The first index of an edited table that names a field the table does not have.
fn index_without_field(part: &Image) -> Option<EditProblem> {
    for object in part.objects().filter(|object| object.key().is_table()) {
        let table = part.table(object.key().name())?;
        for index in &table.indexes {
            let missing = index
                .fields
                .iter()
                .find(|used| !table.fields.iter().any(|field| field.name == used.name));
            if let Some(used) = missing {
                return Some(EditProblem::FieldInIndex {
                    table: table.display_name.clone(),
                    field: used.display_name.clone(),
                    index: index.display_name.clone(),
                });
            }
        }
    }
    None
}

fn owner_of(edit: &DfEdit) -> Option<ObjectKey> {
    let object = match edit {
        DfEdit::SetAttribute { object, .. }
        | DfEdit::RemoveAttribute { object, .. }
        | DfEdit::RemoveDirective { object }
        | DfEdit::Rename { object, .. } => object,
        DfEdit::AddDirective { after, .. } => after.as_ref()?,
    };
    if object.kind == ObjectKind::Sequence {
        return Some(ObjectKey::sequence(&object.name));
    }
    Some(ObjectKey::table(
        object.table.as_deref().unwrap_or(&object.name),
    ))
}

fn write_edit_error(formatter: &mut fmt::Formatter<'_>, error: &EditError) -> fmt::Result {
    match error {
        EditError::NotFound(object) => write!(formatter, "{} is not there.", object.name),
        EditError::Ambiguous(object, count) => {
            write!(formatter, "{} is there {count} times.", object.name)
        }
        EditError::Overlap(_) => formatter.write_str("Two edits change the same text."),
        EditError::InvalidName(problem) => write!(formatter, "The name is not valid: {problem:?}."),
        EditError::NameTaken(object) => write!(formatter, "{} is already there.", object.name),
        EditError::TooMany => formatter.write_str("There are too many edits."),
        EditError::Unparsed => formatter.write_str("The .df text has an error."),
        EditError::InvalidAttribute(keyword) => write!(formatter, "{keyword} is not valid here."),
        EditError::RepeatedKeyword(keyword) => write!(formatter, "{keyword} may repeat."),
        EditError::NoSuchAttribute { object, keyword } => {
            write!(formatter, "{} has no {keyword}.", object.name)
        }
        EditError::InvalidDirective(reason) => formatter.write_str(reason),
        EditError::ChangesTheLoad(message) => formatter.write_str(message),
    }
}
