//! A database schema as a set of content-addressed objects.
//!
//! An [`Image`] holds one object for each table and each sequence. Two images
//! share the objects that are equal.

mod attribute;
mod canonical;
mod compare;
mod delta;
mod edit;
mod kept;
mod object;
mod part;
mod retype;
mod scan;

use std::collections::BTreeMap;
use std::sync::Arc;

use oxabl_common::FileId;
use oxabl_schema::{
    LineEnd, PrintOptions, Schema, SchemaLoader, Table, print_sequence, print_table, trailer,
    trailer_count,
};

pub use attribute::attribute_text;
pub use compare::Compared;
pub use edit::EditProblem;
pub use kept::{NAMES_SHOWN_MAX, NotKept, not_kept_sentence};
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
    /// Whether the text changes objects that it does not add, so it is a delta.
    pub is_delta: bool,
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
        self.apply_to_part(text)
            .map_or_else(|| self.apply_to_all(text), Ok)
    }

    fn apply_to_all(&self, text: &str) -> Result<Loaded, ImageError> {
        let read = SchemaLoader::load_file_after(text, DELTA_FILE, self.schema());
        let mut problems: Vec<String> = read
            .diagnostics
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code.0, diagnostic.message))
            .collect();
        let codepage = codepage_of(text).or_else(|| self.codepage.clone());
        let careful = !read.diagnostics.is_empty();
        let (image, left_out) = Image::settled(&read.folded, codepage, careful)?;
        problems.extend(left_out);
        // A directive that the loader skips needs an earlier schema for it, but makes no delta.
        let is_delta = read.needs_earlier && (read.skipped.is_empty() || delta::is_delta(text));
        Ok(Loaded {
            image,
            problems,
            is_delta,
        })
    }

    /// The attributes of `text` that this image, loaded from it, does not hold: an export leaves
    /// them out. They are no problem, and the load goes on.
    #[must_use]
    pub fn not_kept(&self, text: &str) -> Vec<NotKept> {
        kept::not_kept(text, &self.to_df())
    }

    /// An image of a schema. An object whose text would not load back to itself is left out.
    ///
    /// # Errors
    ///
    /// [`ImageError::TooManyObjects`] when the schema passes the limit.
    pub fn from_schema(schema: &Schema, codepage: Option<String>) -> Result<Image, ImageError> {
        Image::settled(schema, codepage, false).map(|(image, _)| image)
    }

    /// The image of a schema, and a problem for each object that it leaves out. `careful` prints
    /// every object again, for a schema whose load had a problem.
    fn settled(
        schema: &Schema,
        codepage: Option<String>,
        careful: bool,
    ) -> Result<(Image, Vec<String>), ImageError> {
        let sequences = schema.sequences().map(|sequence| {
            (
                ObjectKey::sequence(&sequence.display_name),
                print_sequence(sequence),
            )
        });
        let tables = schema
            .tables()
            .filter(|(id, _)| !id.is_builtin())
            .map(|(_, table)| (ObjectKey::table(&table.display_name), print_table(table)));
        let mut objects = BTreeMap::new();
        let mut problems = Vec::new();
        for (key, text) in sequences.chain(tables) {
            if key.name().is_empty() {
                problems.push("An object without a name was left out.".to_owned());
                continue;
            }
            let Some(text) = canonical::settle(&key, text, careful) else {
                problems.push(format!(
                    "{} was left out: its text does not read back the same.",
                    key.name()
                ));
                continue;
            };
            if objects.len() == OBJECTS_MAX {
                return Err(ImageError::TooManyObjects);
            }
            objects.insert(key.clone(), Arc::new(Object::new(key, text)));
        }
        Ok((Image { objects, codepage }, problems))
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

/// The code page of the trailer that ends `text`: `.`, `PSC`, settings such as `cpstream=UTF-8`,
/// `.` and a count of digits.
fn codepage_of(text: &str) -> Option<String> {
    const TRAILER_LINES_MAX: usize = 32;
    const COUNT_DIGITS_MAX: usize = 10;
    let mut lines = text
        .lines()
        .rev()
        .map(str::trim_end)
        .skip_while(|line| line.is_empty())
        .take(TRAILER_LINES_MAX);
    let count = lines.next()?;
    let digits = !count.is_empty() && count.len() <= COUNT_DIGITS_MAX;
    if !digits || !count.bytes().all(|byte| byte.is_ascii_digit()) || lines.next()? != "." {
        return None;
    }
    let mut name = None;
    for line in lines.by_ref() {
        if line == "PSC" {
            return (lines.next()? == ".").then_some(name).flatten();
        }
        let (key, value) = line.split_once('=')?;
        if !key.bytes().all(|byte| byte.is_ascii_alphanumeric()) || line.contains('"') {
            return None;
        }
        if key == "cpstream" {
            name = codepage_name(value).then(|| value.to_string());
        }
    }
    None
}

/// A code page name that a trailer carries as it is, such as `UTF-8` or `ISO8859-15`.
fn codepage_name(name: &str) -> bool {
    const NAME_BYTES_MAX: usize = 64;
    !name.is_empty()
        && name.len() <= NAME_BYTES_MAX
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
}
