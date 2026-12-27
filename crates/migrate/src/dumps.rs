//! Dump names that pass from one table to another.
//!
//! OpenEdge refuses an `UPDATE TABLE` to a dump name that another table has, and gives a new
//! table another name than its text says, so a name must be free before a table takes it.

use std::collections::HashSet;

use oxabl_schema::{ObjectChange, Schema, Table};
use oxabl_schema_image::{Compared, Image};

/// A table with no dump name has its own name as one.
fn dump_name(table: &Table) -> &str {
    table.dump_name.as_deref().unwrap_or(&table.display_name)
}

/// The dump names of a schema. Two that differ in case only are two names.
pub(crate) fn dump_names(schema: &Schema) -> HashSet<&str> {
    schema.tables().map(|(_, table)| dump_name(table)).collect()
}

/// Dump names that no table has or takes.
pub(crate) struct Spare<'n> {
    used: Vec<HashSet<&'n str>>,
    next: usize,
}

impl<'n> Spare<'n> {
    pub fn new(used: Vec<HashSet<&'n str>>) -> Spare<'n> {
        Spare { used, next: 1 }
    }

    pub fn take(&mut self) -> String {
        loop {
            let name = format!("oxs-dump-{}", self.next);
            self.next += 1;
            if !self.used.iter().any(|used| used.contains(name.as_str())) {
                return name;
            }
        }
    }
}

/// A table that goes later while a new one takes its dump name, with a spare name.
pub(crate) fn set_aside(
    table: &Table,
    taken: &HashSet<&str>,
    spare: &mut Spare<'_>,
) -> Option<Table> {
    taken.contains(dump_name(table)).then(|| Table {
        dump_name: Some(spare.take()),
        ..table.clone()
    })
}

/// The lines that free each dump name of `from` that another table takes in the change, and the
/// image after them. `None` when no name passes on.
pub(crate) fn freed(
    from: &Image,
    compared: &Compared,
) -> Result<Option<(String, Image)>, Vec<String>> {
    let mut taken = HashSet::new();
    let mut given = Vec::new();
    for diff in &compared.diff.tables {
        let before = match &diff.change {
            ObjectChange::Added => None,
            ObjectChange::Renamed { from } => compared.from.table(from),
            _ => compared.from.table(&diff.name),
        };
        let after = match &diff.change {
            ObjectChange::Removed => None,
            _ => compared.to.table(&diff.name).map(dump_name),
        };
        if before.map(dump_name) != after {
            taken.extend(after);
            given.extend(before.map(|table| (table, after)));
        }
    }
    given.retain(|(table, _)| taken.contains(dump_name(table)));
    if given.is_empty() {
        return Ok(None);
    }
    let schema = from.schema();
    let mut spare = Spare::new(vec![dump_names(&schema), taken]);
    let mut text = String::new();
    for (table, after) in given {
        let name = match after {
            Some(after) if !spare.used[0].contains(after) => after.to_string(),
            _ => spare.take(),
        };
        text.push_str(&format!(
            "UPDATE TABLE \"{}\"\n  DUMP-NAME \"{}\"\n\n",
            table.display_name,
            name.replace('"', "\"\"")
        ));
    }
    let loaded = (from.apply_df(&text)).map_err(|error| vec![error.to_string()])?;
    if loaded.problems.is_empty() {
        Ok(Some((text, loaded.image)))
    } else {
        Err(loaded.problems)
    }
}
