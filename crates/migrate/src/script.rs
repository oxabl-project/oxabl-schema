use std::collections::BTreeSet;

use oxabl_schema::{Field, Index, ObjectChange, SchemaType, Table};
use oxabl_schema_api::{MigrationScript, ScriptPhase};
use oxabl_schema_image::Compared;

use crate::abl::{self, Batch, Scan, fill_value, string};
use crate::convert::{conversion, needs_new_field};
use crate::names::type_name;
use crate::table::{FieldWay, TablePlan};

/// The longest name of a script.
const SCRIPT_NAME_MAX: usize = 64;
/// The longest name of a file that an export writes, without its extension.
const FILE_STEM_MAX: usize = 64;

struct Scripts {
    list: Vec<MigrationScript>,
    names: BTreeSet<String>,
    /// The files that the export scripts write, in lower case.
    files: BTreeSet<String>,
    /// The phase of the scripts pushed from now on.
    phase: ScriptPhase,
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

    fn push(&mut self, parts: &[&str], abl: String) {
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
            name,
            phase: self.phase,
            abl,
            generated: true,
        });
    }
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
) -> Vec<MigrationScript> {
    let mut out = Scripts {
        list: Vec::new(),
        names: BTreeSet::new(),
        files: BTreeSet::new(),
        phase: ScriptPhase::Before,
    };
    for diff in &compared.diff.tables {
        if diff.change == ObjectChange::Removed {
            if let Some(table) = compared.from.table(&diff.name) {
                export_table(&mut out, table);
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
    out.list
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

fn export_table(out: &mut Scripts, table: &Table) {
    let stem = match table.dump_name.as_deref() {
        Some(dump) if plain_file_name(dump) => dump,
        _ => &table.display_name,
    };
    let file = out.file(stem);
    let purpose = format!(
        "Writes the rows of {} to {file} before the table is dropped.",
        table.display_name
    );
    let abl = abl::export(&purpose, &table.display_name, &file, &table.display_name);
    out.push(&["export", &table.display_name], abl);
}

/// One offline delta drops and adds each field that it cannot update, staged or not.
fn exports(out: &mut Scripts, plan: &TablePlan<'_>, offline: bool) {
    let lost = (plan.fields.iter())
        .filter(|pair| match pair.way {
            FieldWay::Late => needs_new_field(pair.from, pair.to),
            FieldWay::Staged { .. } | FieldWay::Int64 => offline,
            FieldWay::Normal => false,
        })
        .map(|pair| pair.from);
    for field in plan.dropped_fields.iter().copied().chain(lost) {
        let table = &plan.from.display_name;
        let keys = primary_keys(plan.from);
        let values = format!("{keys} {table}.{}", field.display_name);
        let file = out.file(&format!("{table}-{}", field.display_name));
        let purpose = format!(
            "Writes {table}.{} with the key of each row to {file} before its data is lost.",
            field.display_name
        );
        let abl = abl::export(&purpose, table, &file, values.trim());
        out.push(&["export", table, &field.display_name], abl);
    }
}

fn primary_keys(table: &Table) -> String {
    let primary = table
        .indexes
        .iter()
        .find(|index| index.primary && !index.word);
    match primary {
        Some(index) => (index.fields.iter())
            .map(|part| format!("{}.{}", table.display_name, part.display_name))
            .collect::<Vec<_>>()
            .join(" "),
        None => format!("STRING(ROWID({}))", table.display_name),
    }
}

fn copies(out: &mut Scripts, plan: &TablePlan<'_>) {
    for pair in &plan.fields {
        let FieldWay::Staged { temp, .. } = &pair.way else {
            continue;
        };
        let Some(function) = conversion(&pair.from.data_type, &pair.to.data_type) else {
            continue;
        };
        let (from, to) = (pair.from, pair.to);
        let table = &plan.from.display_name;
        let mut body = copy_body(from, to, temp, function);
        if to.mandatory {
            body.push_str(&fill_body(to, temp));
        }
        let purpose = format!(
            "Copies {table}.{} ({}) to {table}.{temp} ({}).",
            from.display_name,
            describe(from),
            describe(to)
        );
        let program = abl::batch(&Batch {
            purpose: &purpose,
            table,
            filter: None,
            body,
        });
        out.push(&["copy", table, &from.display_name], program);
    }
}

fn describe(field: &Field) -> String {
    match field.extent {
        Some(extent) if extent > 0 => format!("{} extent {extent}", type_name(&field.data_type)),
        _ => type_name(&field.data_type).to_string(),
    }
}

fn copy_body(from: &Field, to: &Field, temp: &str, function: &str) -> String {
    let convert = |value: String| {
        if function.is_empty() {
            value
        } else {
            format!("{function}({value})")
        }
    };
    let (source, target) = (extent_of(from), extent_of(to));
    let (read, write, indent) = match (source, target) {
        (Some(a), Some(b)) => (
            format!("bWrite.{}[iElement]", from.display_name),
            format!("bWrite.{temp}[iElement]"),
            Some(a.min(b)),
        ),
        (Some(_), None) => (
            format!("bWrite.{}[1]", from.display_name),
            format!("bWrite.{temp}"),
            None,
        ),
        (None, Some(_)) => (
            format!("bWrite.{}", from.display_name),
            format!("bWrite.{temp}[1]"),
            None,
        ),
        (None, None) => (
            format!("bWrite.{}", from.display_name),
            format!("bWrite.{temp}"),
            None,
        ),
    };
    let assign = format!(
        "ASSIGN {write} = {} NO-ERROR.\nIF ERROR-STATUS:ERROR THEN\n  iFailed = iFailed + 1.\n",
        convert(read)
    );
    match indent {
        Some(count) => indented(
            &format!(
                "DO iElement = 1 TO {count}:\n{}END.\n",
                indented(&assign, 1)
            ),
            3,
        ),
        None => indented(&assign, 3),
    }
}

fn extent_of(field: &Field) -> Option<u32> {
    field.extent.filter(|extent| *extent > 0)
}

fn indented(text: &str, depth: usize) -> String {
    let pad = "  ".repeat(depth);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// Statements that put the fill value of `field` in each unknown value of
/// `name` of `bWrite`.
fn fill_body(field: &Field, name: &str) -> String {
    let Some(value) = fill_value(field) else {
        return String::new();
    };
    let text = match extent_of(field) {
        Some(_) => format!(
            "DO iElement = 1 TO EXTENT(bWrite.{name}):\n  IF bWrite.{name}[iElement] = ? THEN\n    bWrite.{name}[iElement] = {value}.\nEND.\n"
        ),
        None => format!("IF bWrite.{name} = ? THEN\n  bWrite.{name} = {value}.\n"),
    };
    indented(&text, 3)
}

fn fills(out: &mut Scripts, plan: &TablePlan<'_>, staged: bool) {
    let table = &plan.from.display_name;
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
        let body = fill_body(field, name);
        if body.is_empty() {
            continue;
        }
        let filter = extent_of(field)
            .is_none()
            .then(|| format!("bRead.{name} = ?"));
        let purpose = format!(
            "Fills the unknown values of {table}.{name} before the field becomes mandatory."
        );
        let program = abl::batch(&Batch {
            purpose: &purpose,
            table,
            filter,
            body,
        });
        out.push(&["fill", table, name], program);
    }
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
        if let Some(program) = unique_check(plan, index, staged) {
            out.push(
                &["check", &plan.from.display_name, &index.display_name],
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

fn unique_check(plan: &TablePlan<'_>, index: &Index, staged: bool) -> Option<String> {
    let table = &plan.from.display_name;
    let mut order = String::new();
    let mut unknown = Vec::with_capacity(index.fields.len());
    let mut key = Vec::with_capacity(index.fields.len());
    for part in &index.fields {
        let name = plan.current_name(part.name.as_str(), staged)?;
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
    let table = &plan.from.display_name;
    for pair in &plan.fields {
        if !matches!(pair.way, FieldWay::Normal | FieldWay::Int64) {
            continue;
        }
        let Some(wide) = too_wide(pair.from, pair.to) else {
            continue;
        };
        let name = &pair.from.display_name;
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
        out.push(&["width", table, name], program);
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
