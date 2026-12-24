//! A database schema as a set of content-addressed objects.
//!
//! An [`Image`] holds one object for each table and each sequence. Two images
//! share the objects that are equal.

mod compare;
mod edit;
mod object;

use std::collections::BTreeMap;
use std::sync::Arc;

use oxabl_common::FileId;
use oxabl_schema::{
    LineEnd, PrintOptions, Schema, SchemaLoader, Table, parse_df_tree, print_sequence, print_table,
    trailer, trailer_count,
};

pub use compare::Compared;
pub use edit::EditProblem;
pub use object::{Digest, Object, ObjectKey};

/// The most objects of one image.
pub const OBJECTS_MAX: usize = 100_000;

/// The most bytes of one `.df` text.
pub const DF_BYTES_MAX: usize = 256 * 1024 * 1024;

const FILE: FileId = FileId::new(1);
const DELTA_FILE: FileId = FileId::new(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Image {
    objects: BTreeMap<ObjectKey, Arc<Object>>,
    codepage: Option<String>,
}

/// An image that was read from text, and what the text holds that it lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub image: Image,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    TooLarge,
    TooManyObjects,
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            ImageError::TooLarge => "The .df text is too large.",
            ImageError::TooManyObjects => "The schema has too many objects.",
        })
    }
}

impl std::error::Error for ImageError {}

impl Image {
    /// Reads a full `.df` text.
    ///
    /// # Errors
    ///
    /// [`ImageError`] when the text passes a limit.
    pub fn from_df(text: &str) -> Result<Loaded, ImageError> {
        Image::default().apply_df(text)
    }

    /// Reads `.df` text over this image: new objects and the changes of a delta.
    ///
    /// # Errors
    ///
    /// [`ImageError`] when the text passes a limit.
    pub fn apply_df(&self, text: &str) -> Result<Loaded, ImageError> {
        if text.len() > DF_BYTES_MAX {
            return Err(ImageError::TooLarge);
        }
        let read = SchemaLoader::load_file_after(text, DELTA_FILE, self.schema());
        let problems = read
            .diagnostics
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code.0, diagnostic.message))
            .collect();
        let codepage = codepage_of(text).or_else(|| self.codepage.clone());
        let image = Image::from_schema(&read.folded, codepage)?;
        Ok(Loaded { image, problems })
    }

    /// # Errors
    ///
    /// [`ImageError::TooManyObjects`] when the schema passes the limit.
    pub fn from_schema(schema: &Schema, codepage: Option<String>) -> Result<Image, ImageError> {
        let sequences = schema.sequences().map(|sequence| {
            Object::new(
                ObjectKey::sequence(&sequence.display_name),
                print_sequence(sequence),
            )
        });
        let tables = schema
            .tables()
            .filter(|(id, _)| !id.is_builtin())
            .map(|(_, table)| {
                Object::new(ObjectKey::table(&table.display_name), print_table(table))
            });
        let mut objects = BTreeMap::new();
        for object in sequences.chain(tables) {
            if objects.len() == OBJECTS_MAX {
                return Err(ImageError::TooManyObjects);
            }
            objects.insert(object.key().clone(), Arc::new(object));
        }
        Ok(Image { objects, codepage })
    }

    /// Builds an image from objects that a store kept.
    ///
    /// # Errors
    ///
    /// [`ImageError::TooManyObjects`] when there are more than [`OBJECTS_MAX`].
    pub fn from_objects(
        objects: impl IntoIterator<Item = Arc<Object>>,
        codepage: Option<String>,
    ) -> Result<Image, ImageError> {
        let objects: BTreeMap<_, _> = objects
            .into_iter()
            .map(|object| (object.key().clone(), object))
            .collect();
        if objects.len() > OBJECTS_MAX {
            return Err(ImageError::TooManyObjects);
        }
        Ok(Image { objects, codepage })
    }

    /// The canonical `.df` text, with a trailer when the code page is known.
    #[must_use]
    pub fn to_df(&self) -> String {
        let bytes = self
            .objects
            .values()
            .map(|object| object.text().len())
            .sum::<usize>();
        let mut text = String::with_capacity(bytes + 128);
        for object in self.objects.values() {
            text.push_str(object.text());
        }
        if let Some(codepage) = &self.codepage {
            let count = trailer_count(&text);
            text.push_str(&trailer(codepage, count, LineEnd::Lf));
        }
        text
    }

    #[must_use]
    pub fn schema(&self) -> Schema {
        schema_of(self.objects.values().map(|object| object.text()))
    }

    #[must_use]
    pub fn table(&self, name: &str) -> Option<Table> {
        let object = self.objects.get(&ObjectKey::table(name))?;
        let schema = schema_of(std::iter::once(object.text()));
        let table = schema.table(name).cloned();
        assert!(
            table.is_some(),
            "the text of a table object holds the table"
        );
        table
    }

    #[must_use]
    pub fn object(&self, key: &ObjectKey) -> Option<&Arc<Object>> {
        self.objects.get(key)
    }

    /// Every object: the sequences, then the tables, in the order of names.
    pub fn objects(&self) -> impl ExactSizeIterator<Item = &Arc<Object>> {
        self.objects.values()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    #[must_use]
    pub fn codepage(&self) -> Option<&str> {
        self.codepage.as_deref()
    }

    /// The options that print a delta for the code page of this image.
    #[must_use]
    pub fn print_options(&self) -> PrintOptions {
        PrintOptions {
            codepage: self.codepage.clone(),
            line_end: LineEnd::Lf,
        }
    }

    /// A digest of every object, for a check of a stored image.
    #[must_use]
    pub fn digest(&self) -> Digest {
        Digest::of_parts(
            self.objects
                .values()
                .map(|object| object.digest().as_bytes().as_slice()),
        )
    }
}

fn schema_of<'t>(texts: impl Iterator<Item = &'t str>) -> Schema {
    let text: String = texts.collect();
    SchemaLoader::load_file_after(&text, FILE, Schema::empty()).folded
}

fn codepage_of(text: &str) -> Option<String> {
    const TRAILER_BYTES_MAX: usize = 1024;
    let start = text.len().saturating_sub(TRAILER_BYTES_MAX);
    let start = (start..=text.len()).find(|at| text.is_char_boundary(*at))?;
    let tail = &text[start..];
    let line = tail
        .lines()
        .rev()
        .find(|line| line.starts_with("cpstream="))?;
    let name = line.trim_start_matches("cpstream=").trim();
    let known = !name.is_empty() && parse_df_tree(tail, FILE).trailer().is_some();
    known.then(|| name.to_string())
}
