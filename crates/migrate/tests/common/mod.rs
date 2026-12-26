use oxabl_schema::RenameHints;
use oxabl_schema_api::{Migration, ObjectKind, ObjectName, RenameHint, VersionRef};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{Side, plan};

pub fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{text}");
    loaded.image
}

pub fn plan_of(from: &Image, to: &Image, renames: &[RenameHint]) -> Migration {
    let (a, b) = (VersionRef::Head, VersionRef::Draft);
    plan(
        Side {
            name: &a,
            image: from,
        },
        Side {
            name: &b,
            image: to,
        },
        renames,
        &[],
    )
}

pub fn rename(kind: ObjectKind, table: Option<&str>, old: &str, new: &str) -> RenameHint {
    RenameHint {
        object: ObjectName {
            kind,
            table: table.map(str::to_string),
            name: old.to_string(),
        },
        new_name: new.to_string(),
    }
}

/// The text without the `integer` to `int64` lines, which the loader of
/// oxabl does not read.
fn without_int64(text: &str) -> String {
    text.split_inclusive("\n\n")
        .filter(|part| {
            !(part.starts_with("UPDATE FIELD ")
                && part
                    .lines()
                    .next()
                    .is_some_and(|l| l.ends_with(" AS int64")))
        })
        .collect()
}

fn has_risk(migration: &Migration, codes: &[&str], table: &str, name: &str) -> bool {
    migration.risks.iter().any(|risk| {
        codes.contains(&risk.code.as_str())
            && risk
                .object
                .table
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(table))
            && risk.object.name.eq_ignore_ascii_case(name)
    })
}

/// Whether every change is of `AREA` and a risk moves the object with `proutil`.
fn moved(
    migration: &Migration,
    changes: &[oxabl_schema::AttrChange],
    table: Option<&str>,
    name: &str,
) -> bool {
    changes.iter().all(|c| c.keyword == "AREA")
        && (changes.is_empty()
            || migration.risks.iter().any(|risk| {
                risk.code == "MG025"
                    && risk.title.contains("proutil")
                    && risk.object.name.eq_ignore_ascii_case(name)
                    && risk.object.table.as_deref().map(str::to_lowercase)
                        == table.map(str::to_lowercase)
            }))
}

/// Whether a risk names a change of a field that the sections leave: a
/// field widened to `int64`, the position of a field whose data moved, a
/// LOB field that a `.df` cannot move.
fn named_field_change(
    migration: &Migration,
    table: &str,
    field: &str,
    change: &oxabl_schema::AttrChange,
) -> bool {
    match change.keyword.as_str() {
        "AS" => {
            change.old.as_deref() == Some("integer")
                && change.new.as_deref() == Some("int64")
                && has_risk(migration, &["MG017"], table, field)
        }
        "POSITION" => has_risk(migration, &["MG015", "MG018", "MG032"], table, field),
        "LOB-AREA" => has_risk(migration, &["MG025"], table, field),
        _ => false,
    }
}

/// Loads the sections over `from` and compares the result with `to`. The
/// only differences allowed are the ones that a risk names: an index that
/// the person activates, a field widened to `int64`, the position of a
/// field whose data moved.
pub fn check_sections(from: &Image, to: &Image, migration: &Migration) -> Result<(), String> {
    let mut image = from.clone();
    for section in &migration.sections {
        let loaded = image
            .apply_df(&without_int64(&section.df))
            .map_err(|e| e.to_string())?;
        if !loaded.problems.is_empty() {
            return Err(format!(
                "{:?}: {:?}\n{}",
                section.kind, loaded.problems, section.df
            ));
        }
        image = loaded.image;
    }
    let diff = image.compare(to, &RenameHints::default()).diff;
    let mut left = Vec::new();
    for table in &diff.tables {
        let same = table.attributes.is_empty() && table.change == oxabl_schema::ObjectChange::Same;
        let only_moved = !table.attributes.is_empty()
            && moved(migration, &table.attributes, None, &table.name)
            && table.change == oxabl_schema::ObjectChange::Changed;
        if !(same || only_moved) {
            left.push(format!("table {}", table.name));
        }
        for field in &table.fields {
            for change in &field.attributes {
                let allowed = named_field_change(migration, &table.name, &field.name, change);
                if !allowed || field.change != oxabl_schema::ObjectChange::Changed {
                    left.push(format!(
                        "field {}.{} {}",
                        table.name, field.name, change.keyword
                    ));
                }
            }
        }
        for index in &table.indexes {
            let activated = index
                .attributes
                .iter()
                .all(|c| c.keyword == "INACTIVE" && c.old.as_deref() == Some("yes"))
                && has_risk(migration, &["MG005"], &table.name, &index.name);
            let allowed = index.change == oxabl_schema::ObjectChange::Changed
                && (activated
                    || moved(migration, &index.attributes, Some(&table.name), &index.name));
            if !allowed {
                left.push(format!("index {}.{}", table.name, index.name));
            }
        }
    }
    if !diff.sequences.is_empty() {
        left.push(diff.to_text());
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{left:?}\n{}\nup:\n{}",
            diff.to_text(),
            migration.up
        ))
    }
}

/// Loads `down` over `to` and compares the result with `from`.
pub fn check_down(from: &Image, to: &Image, migration: &Migration) -> Result<(), String> {
    let Some(down) = &migration.down else {
        return Err("no down".to_string());
    };
    let loaded = to.apply_df(down).map_err(|e| e.to_string())?;
    if !loaded.problems.is_empty() {
        return Err(format!("down: {:?}\n{down}", loaded.problems));
    }
    let diff = loaded.image.compare(from, &RenameHints::default()).diff;
    let only_moves = diff.sequences.is_empty()
        && diff.tables.iter().all(|table| {
            (table.fields.iter()).all(|field| {
                (field.attributes.iter()).all(|c| c.keyword == "LOB-AREA")
                    && has_risk(migration, &["MG025"], &table.name, &field.name)
            }) && moved(migration, &table.attributes, None, &table.name)
                && (table.indexes.iter()).all(|index| {
                    moved(migration, &index.attributes, Some(&table.name), &index.name)
                })
        });
    if diff.is_empty() || only_moves {
        Ok(())
    } else {
        Err(format!("down leaves:\n{}\n{down}", diff.to_text()))
    }
}

pub fn check_scripts(migration: &Migration) -> Result<(), String> {
    for script in &migration.scripts {
        let program = oxabl_parser::try_parse(&script.abl).map_err(|e| format!("{e:?}"))?;
        if !program.errors.is_empty() {
            return Err(format!(
                "{}: {:?}\n{}",
                script.name, program.errors, script.abl
            ));
        }
    }
    Ok(())
}
