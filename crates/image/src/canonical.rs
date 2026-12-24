use oxabl_schema::{Schema, print_sequence, print_table};

use crate::{ObjectKey, schema_of};

/// Reprints after the first one before an object is given up.
const REPRINTS_MAX: u32 = 3;
const DIRECTIVES: [&str; 4] = ["ADD", "UPDATE", "DROP", "RENAME"];

/// The text of an object that loads to itself, or `None` when it has none.
///
/// Most texts pass a scan of their lines. A text that could read back in another way, or any
/// text of a load that had a problem, is loaded and printed again until it stops changing.
pub(crate) fn settle(key: &ObjectKey, text: String, careful: bool) -> Option<String> {
    if !careful && plain(&text) {
        return Some(text);
    }
    let mut text = text;
    for _ in 0..REPRINTS_MAX {
        let again = reprint(key, &text)?;
        if again == text {
            return Some(text);
        }
        text = again;
    }
    None
}

/// Whether each line is a directive or an indented attribute that no load can read in another
/// way: no string runs over a line and no attribute starts with a directive word.
fn plain(text: &str) -> bool {
    text.as_bytes().split(|byte| *byte == b'\n').all(plain_line)
}

/// An empty line, or one with an even count of quotes that is a directive or an indented
/// attribute keyword other than a directive word.
fn plain_line(line: &[u8]) -> bool {
    if line.is_empty() {
        return true;
    }
    if !line
        .iter()
        .filter(|byte| **byte == b'"')
        .count()
        .is_multiple_of(2)
    {
        return false;
    }
    if let Some(rest) = line.strip_prefix(b"ADD ") {
        return rest.first() != Some(&b' ');
    }
    let Some(attribute) = line.strip_prefix(b"  ") else {
        return false;
    };
    let end = attribute
        .iter()
        .position(|byte| *byte == b' ')
        .unwrap_or(attribute.len());
    let word = &attribute[..end];
    let keyword = !word.is_empty()
        && word.iter().all(|byte| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || b"-_!".contains(byte)
        });
    keyword
        && !DIRECTIVES
            .iter()
            .any(|directive| directive.as_bytes() == word)
}

/// The text of the one object that `text` loads to, printed again.
fn reprint(key: &ObjectKey, text: &str) -> Option<String> {
    let schema = schema_of(std::iter::once(text));
    if count(&schema) != 1 {
        return None;
    }
    match key {
        ObjectKey::Table(name) => {
            let (_, table) = schema.tables().find(|(id, table)| {
                !id.is_builtin() && ObjectKey::table(&table.display_name).name() == name
            })?;
            Some(print_table(table))
        }
        ObjectKey::Sequence(name) => {
            let sequence = schema
                .sequences()
                .find(|sequence| ObjectKey::sequence(&sequence.display_name).name() == name)?;
            Some(print_sequence(sequence))
        }
    }
}

fn count(schema: &Schema) -> usize {
    let tables = schema.tables().filter(|(id, _)| !id.is_builtin()).count();
    tables + schema.sequences().count()
}
