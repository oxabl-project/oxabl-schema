//! Dump names that pass from one table to another.
//!
//! OpenEdge refuses an `UPDATE TABLE` to a dump name that another table has, and gives a new
//! table another name than its text says, so a name must be free before a table takes it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use oxabl_schema::{ObjectChange, Schema, Table, TableDiff};
use oxabl_schema_image::{Compared, Image};

/// The most shared dump names that a plan names.
const SHARED_MAX: usize = 20;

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
        let used: usize = self.used.iter().map(HashSet::len).sum();
        for _ in 0..=used {
            let name = format!("oxs-dump-{}", self.next);
            self.next += 1;
            if !self.used.iter().any(|used| used.contains(name.as_str())) {
                return name;
            }
        }
        unreachable!("one name more than are in use is free")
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

/// The dump name of each table that a table diff changes, before and after.
fn sides<'c>(compared: &'c Compared, diff: &TableDiff) -> (Option<&'c Table>, Option<&'c str>) {
    let before = match &diff.change {
        ObjectChange::Added => None,
        ObjectChange::Renamed { from } => compared.from.table(from),
        _ => compared.from.table(&diff.name),
    };
    let after = match &diff.change {
        ObjectChange::Removed => None,
        _ => compared.to.table(&diff.name).map(dump_name),
    };
    (before, after)
}

/// A blocker for each dump name that a table takes and that another table of the target has too:
/// OpenEdge gives a new table another one with no error.
pub(crate) fn shared(to: &Image, compared: &Compared) -> Vec<String> {
    let taken: BTreeSet<&str> = (compared.diff.tables.iter())
        .map(|diff| sides(compared, diff))
        .filter(|(before, after)| before.map(dump_name) != *after)
        .filter_map(|(_, after)| after)
        .collect();
    if taken.is_empty() {
        return Vec::new();
    }
    let schema = to.schema();
    let mut users: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (_, table) in schema.tables() {
        let name = dump_name(table);
        if taken.contains(name) {
            users.entry(name).or_default().push(&table.display_name);
        }
    }
    (users.iter())
        .filter(|(_, tables)| tables.len() > 1)
        .take(SHARED_MAX)
        .map(|(name, tables)| {
            format!(
                "The tables {} and {} both have the dump name {name}. Give each table its own.",
                tables[0], tables[1]
            )
        })
        .collect()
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
        let (before, after) = sides(compared, diff);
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
