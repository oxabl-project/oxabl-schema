use std::collections::BTreeSet;

use oxabl_schema::{Field, Index, ObjectChange, SchemaType, Table};
use oxabl_schema_api::{MigrationScript, ScriptPhase};
use oxabl_schema_image::Compared;

use crate::abl::{self, Batch, Scan, extent_of, fill_body, indented, string};
use crate::convert::needs_new_field;
use crate::copy::{self, Copy};
use crate::names::Name;
use crate::table::{FieldWay, TablePlan};

/// The longest name of a script.
const SCRIPT_NAME_MAX: usize = 64;
/// The longest name of a file that an export writes, without its extension.
const FILE_STEM_MAX: usize = 64;

/// Whether a script copies the data of a field to the field that replaces it.
pub(crate) fn is_copy(name: &str) -> bool {
    name.starts_with("copy-")
}

/// Whether a script writes the data of a table or a field to a file before it is lost.
pub(crate) fn is_export(name: &str) -> bool {
    name.starts_with("export-")
}

struct Scripts {
    list: Vec<MigrationScript>,
    names: BTreeSet<String>,
    /// The files that the export scripts write, in lower case.
    files: BTreeSet<String>,
    /// The phase of the scripts pushed from now on.
    phase: ScriptPhase,
    /// The tables that a script reads or writes and that have tenants.
    tenants: BTreeSet<String>,
    /// The exports of data that a section drops: they run again before it loads.
    again: Repeats,
}

/// The exports that run again, by the section that drops what they write.
#[derive(Default)]
pub(crate) struct Repeats {
    /// Before the post-deploy section: a table that a staged plan drops.
    pub post: Vec<String>,
    /// Before the offline section, after the clients stop.
    pub offline: Vec<String>,
}

impl Scripts {
    /// A file name for an export, made of `stem` and not given twice.
    fn file(&mut self, stem: &str) -> String {
        let base = file_stem(stem);
        let bound = self.files.len() + 1;
        let stem = (1..=bound)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|stem| !self.files.contains(&stem.to_ascii_lowercase()))
            .unwrap_or_default();
        assert!(!stem.is_empty(), "one of n + 1 names is free");
        self.files.insert(stem.to_ascii_lowercase());
        format!("{stem}.d")
    }

    fn push(&mut self, table: Name<'_>, parts: &[&str], abl: String) -> String {
        self.tenants.insert(table.text().to_string());
        let base = script_name(parts);
        let bound = self.names.len() + 1;
        let name = (1..=bound)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|name| !self.names.contains(name))
            .unwrap_or_default();
        assert!(!name.is_empty(), "one of n + 1 names is free");
        self.names.insert(name.clone());
        self.list.push(MigrationScript {
            name: name.clone(),
            phase: self.phase,
            abl,
            generated: true,
        });
        name
    }
}

/// The scripts of a plan, and the tables whose rows a script would miss.
pub(crate) struct Written {
    pub scripts: Vec<MigrationScript>,
    pub blockers: Vec<String>,
    /// The exports that run again, besides the copies.
    pub again: Repeats,
}

/// The scripts that move and check data around the sections. `staged` says
/// whether the plan has the sections in steps, so that new fields are there
/// before the scripts run. `offline` says whether it runs as one delta. A plan
/// with neither is blocked and loads nothing.
pub(crate) fn scripts(
    compared: &Compared,
    plans: &[TablePlan<'_>],
    staged: bool,
    offline: bool,
) -> Written {
    let mut out = Scripts {
        list: Vec::new(),
        names: BTreeSet::new(),
        files: BTreeSet::new(),
        phase: ScriptPhase::Before,
        tenants: BTreeSet::new(),
        again: Repeats::default(),
    };
    for diff in &compared.diff.tables {
        if diff.change == ObjectChange::Removed {
            if let Some(table) = compared.from.table(&diff.name) {
                export_table(&mut out, table, !staged);
            }
        }
    }
    for plan in plans {
        exports(&mut out, plan, offline);
    }
    plans.iter().for_each(|plan| widths(&mut out, plan));
    if staged {
        out.phase = ScriptPhase::During;
        plans.iter().for_each(|plan| copies(&mut out, plan));
    }
    if staged || offline {
        plans.iter().for_each(|plan| fills(&mut out, plan, staged));
    }
    for plan in plans {
        uniques(&mut out, plan, staged);
    }
    let blockers = tenant_blockers(compared, &out.tenants);
    Written {
        scripts: out.list,
        blockers,
        again: out.again,
    }
}

fn tenant_blockers(compared: &Compared, tenants: &BTreeSet<String>) -> Vec<String> {
    let multitenant = |table: &&String| {
        compared
            .from
            .table(table)
            .is_some_and(|table| table.multitenant)
    };
    tenants
        .iter()
        .filter(multitenant)
        .map(|table| {
            format!(
                "{table} has tenants. A script sees the rows of one tenant, so the data of the others would be missed."
            )
        })
        .collect()
}

fn script_name(parts: &[&str]) -> String {
    let joined = parts.join("-").to_ascii_lowercase();
    let name: String = joined
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .take(SCRIPT_NAME_MAX)
        .collect();
    name.trim_matches('-').to_string()
}

/// The letters, digits, `-` and `_` of `text`, so that it cannot name a folder.
fn file_stem(text: &str) -> String {
    let stem: String = (text.chars())
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .take(FILE_STEM_MAX)
        .collect();
    if stem.is_empty() {
        "table".to_string()
    } else {
        stem
    }
}

fn plain_file_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= FILE_STEM_MAX
        && (text.chars()).all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// The export of a table that is dropped. `offline` says that the offline section drops it, not
/// the post-deploy section of a staged plan.
fn export_table(out: &mut Scripts, table: &Table, offline: bool) {
    let Some(name) = Name::new(&table.display_name) else {
        return;
    };
    let stem = match table.dump_name.as_deref() {
        Some(dump) if plain_file_name(dump) => dump,
        _ => name.text(),
    };
    let file = out.file(stem);
    let purpose = format!("Writes the rows of {name} to {file} before the table is dropped.");
    let abl = abl::export(&purpose, name, &file, name.text());
    let script = out.push(name, &["export", name.text()], abl);
    if offline {
        out.again.offline.push(script);
    } else {
        out.again.post.push(script);
    }
}

/// Whether a copy keeps less than the old field holds.
fn lossy(pair: &crate::table::FieldPair<'_>) -> bool {
    copy::lost(pair.from, pair.to).is_some()
}

/// One offline delta drops and adds each field that it cannot update, staged or not.
/// A copy that keeps less than the old field holds also exports the old values.
fn exports(out: &mut Scripts, plan: &TablePlan<'_>, offline: bool) {
    let lost = (plan.fields.iter())
        .filter(|pair| match pair.way {
            FieldWay::Late => needs_new_field(pair.from, pair.to),
            FieldWay::Staged { .. } => offline || lossy(pair),
            FieldWay::Int64 => offline,
            FieldWay::Normal => false,
        })
        .map(|pair| pair.from);
    let Some(table) = Name::new(&plan.from.display_name) else {
        return;
    };
    for field in plan.dropped_fields.iter().copied().chain(lost) {
        let Some(name) = Name::new(&field.display_name) else {
            continue;
        };
        let Some(keys) = primary_keys(plan.from, table) else {
            continue;
        };
        let values = format!("{keys} {table}.{name}");
        let file = out.file(&format!("{table}-{name}"));
        let purpose = format!(
            "Writes {table}.{name} with the key of each row to {file} before its data is lost."
        );
        let abl = abl::export(&purpose, table, &file, values.trim());
        let script = out.push(table, &["export", table.text(), name.text()], abl);
        out.again.offline.push(script);
    }
}

fn primary_keys(table: &Table, name: Name<'_>) -> Option<String> {
    let primary = table
        .indexes
        .iter()
        .find(|index| index.primary && !index.word);
    let Some(index) = primary else {
        return Some(format!("STRING(ROWID({name}))"));
    };
    let parts: Option<Vec<String>> = (index.fields.iter())
        .map(|part| Name::new(&part.display_name).map(|part| format!("{name}.{part}")))
        .collect();
    parts.map(|parts| parts.join(" "))
}

fn copies(out: &mut Scripts, plan: &TablePlan<'_>) {
    let Some(table) = Name::new(&plan.from.display_name) else {
        return;
    };
    for pair in &plan.fields {
        let FieldWay::Staged { temp, .. } = &pair.way else {
            continue;
        };
        let (Some(source), Some(temp)) = (Name::new(&pair.from.display_name), Name::new(temp))
        else {
            continue;
        };
        let copy = Copy {
            table,
            from: pair.from,
            to: pair.to,
            source,
            temp,
        };
        if let Some(program) = copy::script(&copy) {
            out.push(table, &["copy", table.text(), source.text()], program);
        }
    }
}

fn fills(out: &mut Scripts, plan: &TablePlan<'_>, staged: bool) {
    let Some(table) = Name::new(&plan.from.display_name) else {
        return;
    };
    let paired = (plan.fields.iter())
        .filter(|p| match p.way {
            FieldWay::Normal | FieldWay::Late => true,
            FieldWay::Int64 => staged,
            FieldWay::Staged { .. } => false,
        })
        .filter(|p| p.to.mandatory && !p.from.mandatory && !needs_new_field(p.from, p.to))
        .map(|p| (p.from.display_name.as_str(), p.to));
    let new = (plan.new_fields.iter())
        .filter(|new| staged && new.early && new.field.mandatory)
        .map(|new| (new.field.display_name.as_str(), new.field));
    for (name, field) in paired.chain(new) {
        let Some(name) = Name::new(name) else {
            continue;
        };
        let body = fill_body(field, name);
        if body.is_empty() {
            continue;
        }
        let (filter, skip) = match extent_of(field) {
            None => (Some(format!("bRead.{name} = ?")), String::new()),
            Some(_) => (None, unknown_elements(name)),
        };
        let purpose = format!(
            "Fills the unknown values of {table}.{name} before the field becomes mandatory."
        );
        let program = abl::batch(&Batch {
            purpose: &purpose,
            table,
            text: None,
            filter,
            declare: String::new(),
            skip,
            body,
        });
        out.push(table, &["fill", table.text(), name.text()], program);
    }
}

/// Statements on `bRead` that run `NEXT` for a row with no unknown element
/// in the field `name`.
fn unknown_elements(name: Name<'_>) -> String {
    let text = format!(
        "lChange = NO.\nDO iElement = 1 TO EXTENT(bRead.{name}):\n  IF bRead.{name}[iElement] = ? THEN\n    lChange = YES.\nEND.\nIF NOT lChange THEN\n  NEXT.\n"
    );
    indented(&text, 1)
}

fn uniques(out: &mut Scripts, plan: &TablePlan<'_>, staged: bool) {
    let new = (plan.new_indexes.iter()).map(|new| new.index);
    let reshaped = (plan.indexes.iter())
        .filter(|p| !p.from.unique || folds_case(plan, p.to) || moves_data(plan, p.to))
        .map(|p| p.to);
    for index in new.chain(reshaped) {
        if !index.unique || index.word {
            continue;
        }
        let Some(table) = Name::new(&plan.from.display_name) else {
            continue;
        };
        if let Some(program) = unique_check(plan, table, index, staged) {
            out.push(
                table,
                &["check", table.text(), &index.display_name],
                program,
            );
        }
    }
}

/// Whether the data of a field of the index moves to a new field.
fn moves_data(plan: &TablePlan<'_>, index: &Index) -> bool {
    index.fields.iter().any(|part| {
        plan.pair_of_to(part.name.as_str())
            .is_some_and(|p| matches!(p.way, FieldWay::Staged { .. }))
    })
}

/// Whether a field of the index stops being case-sensitive.
fn folds_case(plan: &TablePlan<'_>, index: &Index) -> bool {
    index.fields.iter().any(|part| {
        plan.pair_of_to(part.name.as_str())
            .is_some_and(|p| p.from.case_sensitive && !p.to.case_sensitive)
    })
}

fn unique_check(
    plan: &TablePlan<'_>,
    table: Name<'_>,
    index: &Index,
    staged: bool,
) -> Option<String> {
    let mut order = String::new();
    let mut unknown = Vec::with_capacity(index.fields.len());
    let mut key = Vec::with_capacity(index.fields.len());
    for part in &index.fields {
        let current = plan.current_name(part.name.as_str(), staged)?;
        let name = Name::new(&current)?;
        let field = plan.to.get_field(&part.name)?;
        let value = format!("{table}.{name}");
        let folded = field.data_type == SchemaType::Character && !field.case_sensitive;
        let sort = if folded {
            format!("CAPS({value})")
        } else {
            value.clone()
        };
        order.push_str(&format!(" BY {sort}"));
        unknown.push(format!("{value} = ?"));
        key.push(if folded {
            sort
        } else {
            format!("STRING({value})")
        });
    }
    let prepare = format!(
        "  IF {} THEN\n    NEXT.\n  cText = cLast.\n  cKey = {}.\n  cLast = cKey.\n",
        unknown.join(" OR "),
        key.join(" + CHR(1) + ")
    );
    let purpose = format!(
        "Lists the rows of {table} that the unique index {} would refuse.",
        index.display_name
    );
    Some(abl::scan(&Scan {
        purpose: &purpose,
        table,
        order,
        prepare,
        test: "COMPARE(cKey, \"=\", cText, \"CASE-SENSITIVE\")".to_string(),
        show: format!("cKey STRING(ROWID({table}))"),
        found: "Duplicate:",
        total: "duplicates.",
    }))
}

fn widths(out: &mut Scripts, plan: &TablePlan<'_>) {
    let Some(table) = Name::new(&plan.from.display_name) else {
        return;
    };
    for pair in &plan.fields {
        if !matches!(pair.way, FieldWay::Normal | FieldWay::Int64) {
            continue;
        }
        let Some(wide) = too_wide(pair.from, pair.to) else {
            continue;
        };
        let Some(name) = Name::new(&pair.from.display_name) else {
            continue;
        };
        let value = format!("{table}.{name}");
        let each = match extent_of(pair.from) {
            Some(extent) => format!(
                "DO iElement = 1 TO {extent}:\n{}END.\n",
                indented(&wide.test(&format!("{value}[iElement]")), 1)
            ),
            None => wide.test(&value),
        };
        let purpose = format!("Lists the values of {table}.{name} that do not fit the new width.");
        let program = abl::scan(&Scan {
            purpose: &purpose,
            table,
            order: String::new(),
            prepare: format!("  cText = \"\".\n{}", indented(&each, 1)),
            test: "cText = \"wide\"".to_string(),
            show: format!("STRING(ROWID({table}))"),
            found: "Too wide:",
            total: "values too wide.",
        });
        out.push(table, &["width", table.text(), name.text()], program);
    }
}

enum Wide {
    Length(u32),
    Format(String),
}

impl Wide {
    /// Statements that set `cText` to `wide` when `value` does not fit.
    fn test(&self, value: &str) -> String {
        match self {
            Wide::Length(limit) => {
                format!("IF LENGTH({value}) > {limit} THEN\n  cText = \"wide\".\n")
            }
            Wide::Format(format) => format!(
                "cKey = STRING({value}, {}) NO-ERROR.\nIF ERROR-STATUS:ERROR THEN\n  cText = \"wide\".\n",
                string(format)
            ),
        }
    }
}

fn too_wide(from: &Field, to: &Field) -> Option<Wide> {
    let old = from.format.as_deref().map(display_width);
    let new = to.format.as_deref().map(display_width);
    let narrower = matches!((old, new), (Some(old), Some(new)) if new < old);
    let width = match (from.stored_max_width(), to.stored_max_width()) {
        (Some(old), Some(new)) if new < old => Some(new),
        _ => None,
    };
    if to.data_type == SchemaType::Character {
        let format = narrower.then_some(new).flatten();
        return [width, format]
            .into_iter()
            .flatten()
            .min()
            .map(Wide::Length);
    }
    let format = to.format.as_deref().filter(|_| narrower)?;
    Some(Wide::Format(format.to_string()))
}

/// The characters that a format shows: `x(8)` shows 8.
fn display_width(format: &str) -> u32 {
    let mut width: u32 = 0;
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        if chars.peek() != Some(&'(') {
            width = width.saturating_add(u32::from(ch != '('));
            continue;
        }
        chars.next();
        let digits: String = chars.by_ref().take_while(|c| *c != ')').collect();
        width = width.saturating_add(digits.parse::<u32>().unwrap_or(1));
    }
    width
}
