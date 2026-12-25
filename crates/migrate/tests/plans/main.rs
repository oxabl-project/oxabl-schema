//! Plans of small schemas that each hold one hard case: what the sections keep, which
//! scripts come with them and which risks they name.

#[path = "../common/mod.rs"]
mod common;
mod risks;
mod scripts;
mod sections;

use common::{check_down, check_scripts, check_sections, load, plan_of, rename};
use oxabl_schema_api::{Migration, ObjectKind, RenameHint, SectionKind};

pub(crate) const CHARACTER: &str = "character";
pub(crate) const INTEGER: &str = "integer";

pub(crate) fn table(name: &str, extra: &str) -> String {
    format!("ADD TABLE \"{name}\"\n  AREA \"Data\"\n{extra}\n")
}

/// A field with a format of its type; `extra` holds more attribute lines.
pub(crate) fn field(table: &str, name: &str, kind: &str, order: u32, extra: &str) -> String {
    let format = match kind {
        "integer" | "int64" => "->>>>9",
        "decimal" => "->>9.99",
        "logical" => "yes/no",
        "date" => "99/99/99",
        _ => "x(8)",
    };
    let format = if extra.contains("FORMAT ") {
        String::new()
    } else {
        format!("  FORMAT \"{format}\"\n")
    };
    format!("ADD FIELD \"{name}\" OF \"{table}\" AS {kind}\n{format}{extra}  ORDER {order}\n\n")
}

pub(crate) fn index(table: &str, name: &str, flags: &[&str], parts: &[&str]) -> String {
    let mut text = format!("ADD INDEX \"{name}\" ON \"{table}\"\n  AREA \"Index\"\n");
    flags
        .iter()
        .for_each(|flag| text.push_str(&format!("  {flag}\n")));
    parts
        .iter()
        .for_each(|part| text.push_str(&format!("  INDEX-FIELD \"{part}\" ASCENDING\n")));
    text.push('\n');
    text
}

pub(crate) fn renamed(kind: ObjectKind, old: &str, new: &str) -> RenameHint {
    rename(kind, Some("T"), old, new)
}

/// Plans a pair that has no blockers, and loads its sections and scripts.
pub(crate) fn planned(from: &str, to: &str, renames: &[RenameHint]) -> Migration {
    let (from, to) = (load(from), load(to));
    let migration = plan_of(&from, &to, renames);
    assert!(migration.blockers.is_empty(), "{:?}", migration.blockers);
    check_scripts(&migration).unwrap_or_else(|e| panic!("{e}"));
    let fallback = codes(&migration).contains(&"MG000");
    let int64 = migration.up.contains(" AS int64");
    if !fallback && !int64 {
        check_sections(&from, &to, &migration).unwrap_or_else(|e| panic!("{e}"));
    }
    if migration.down.is_some() && !int64 {
        check_down(&from, &to, &migration).unwrap_or_else(|e| panic!("{e}"));
    }
    migration
}

pub(crate) fn section(migration: &Migration, kind: SectionKind) -> &str {
    let found = migration.sections.iter().find(|s| s.kind == kind);
    found.map_or("", |s| s.df.as_str())
}

pub(crate) fn kinds(migration: &Migration) -> Vec<SectionKind> {
    migration.sections.iter().map(|s| s.kind).collect()
}

pub(crate) fn codes(migration: &Migration) -> Vec<&str> {
    migration.risks.iter().map(|r| r.code.as_str()).collect()
}

pub(crate) fn script<'m>(migration: &'m Migration, name: &str) -> &'m str {
    let found = migration.scripts.iter().find(|s| s.name == name);
    let names: Vec<&str> = migration.scripts.iter().map(|s| s.name.as_str()).collect();
    &found.unwrap_or_else(|| panic!("{name}: {names:?}")).abl
}

pub(crate) fn script_names(migration: &Migration) -> Vec<&str> {
    migration.scripts.iter().map(|s| s.name.as_str()).collect()
}
