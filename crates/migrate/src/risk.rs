use oxabl_schema::{
    AttrChange, AttrClass, Field, FieldDiff, IndexDiff, ObjectChange, SchemaDiff, SchemaType,
    SequenceDiff, TableDiff,
};
use oxabl_schema_api::RiskLevel::{Caution, DataLoss, Safe};
use oxabl_schema_api::{ObjectKind, ObjectName, Risk, RiskLevel};

use crate::abl::TextForm;
use crate::copy;
use crate::names::fold;
use crate::storage;
use crate::table::{FieldWay, TablePlan};

/// A rule of [`RISKS`], by its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Code {
    AllOffline,
    AddTable,
    AddSequence,
    AddField,
    AddInactiveIndex,
    ActivateIndex,
    FieldAttributes,
    Validation,
    Trigger,
    RenameField,
    Rename,
    DropField,
    DropTable,
    DropIndex,
    DropSequence,
    CopyType,
    LoseData,
    Int64,
    CopyExtent,
    Mandatory,
    CaseSensitive,
    Reshape,
    Primary,
    ActiveIndex,
    Deactivate,
    Storage,
    Narrower,
    TableAttributes,
    SequenceAttributes,
    Unique,
    Decimals,
    Range,
    Lossy,
}

/// What can go wrong with one kind of change of a migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiskRule {
    /// A stable code, such as `MG003`.
    pub code: &'static str,
    pub level: RiskLevel,
    /// Whether the change can run while users are connected.
    pub online: bool,
    /// Whether programs that use the object must be compiled again.
    pub recompile: bool,
    pub title: &'static str,
}

const fn rule(
    code: &'static str,
    level: RiskLevel,
    online: bool,
    recompile: bool,
    title: &'static str,
) -> RiskRule {
    RiskRule {
        code,
        level,
        online,
        recompile,
        title,
    }
}

/// Every risk rule, in the order of its code.
pub const RISKS: &[RiskRule] = &[
    rule(
        "MG000",
        Caution,
        false,
        false,
        "The changes do not load as steps, so they all run offline.",
    ),
    rule("MG001", Safe, true, false, "A new table."),
    rule("MG002", Safe, true, false, "A new sequence."),
    rule(
        "MG003",
        Safe,
        true,
        false,
        "A new field. Old programs keep working.",
    ),
    rule("MG004", Safe, true, false, "A new index that is inactive."),
    rule(
        "MG005",
        Caution,
        false,
        false,
        "A new index is built after the post-deploy step. The app shows the `proutil idxactivate` line to run. It may run online on recent releases.",
    ),
    rule(
        "MG006",
        Safe,
        true,
        false,
        "Labels, formats, help and other attributes of a field or an index change. This takes a short schema lock.",
    ),
    rule(
        "MG007",
        Caution,
        true,
        true,
        "A validation expression or message changes.",
    ),
    rule(
        "MG008",
        Caution,
        true,
        false,
        "A trigger changes. This is online only when every client runs OpenEdge 12.2 or later.",
    ),
    rule(
        "MG009",
        Caution,
        true,
        true,
        "A field is renamed, or its name changes case.",
    ),
    rule(
        "MG010",
        Caution,
        false,
        true,
        "A table, an index or a sequence is renamed, or its name changes case.",
    ),
    rule(
        "MG011",
        DataLoss,
        false,
        true,
        "A field and its data are dropped.",
    ),
    rule(
        "MG012",
        DataLoss,
        false,
        true,
        "A table and its rows are dropped.",
    ),
    rule(
        "MG013",
        Caution,
        true,
        true,
        "An index is dropped. Programs that name it must be compiled again.",
    ),
    rule(
        "MG014",
        DataLoss,
        true,
        true,
        "A sequence and its current value are dropped.",
    ),
    rule(
        "MG015",
        Caution,
        false,
        true,
        "A field gets another data type. The data moves through a new field with a copy script.",
    ),
    rule(
        "MG016",
        DataLoss,
        false,
        true,
        "A change that a `.df` file can make only by dropping and adding the field, so its data is lost.",
    ),
    rule(
        "MG017",
        Safe,
        true,
        false,
        "An integer field becomes `INT64`.",
    ),
    rule(
        "MG018",
        Caution,
        false,
        true,
        "The extent of a field changes. The data moves through a new field with a copy script.",
    ),
    rule(
        "MG019",
        Caution,
        true,
        true,
        "A field is new and mandatory, or becomes mandatory. A script fills the rows that are there.",
    ),
    rule(
        "MG020",
        Caution,
        false,
        true,
        "The case sensitivity of a field changes. Its indexes are built again offline.",
    ),
    rule(
        "MG021",
        Caution,
        false,
        true,
        "The fields or the kind of an index change. It is built again offline.",
    ),
    rule("MG022", Caution, true, false, "A new primary index."),
    rule(
        "MG023",
        Caution,
        false,
        false,
        "A new active index on a table that has rows, or an index that becomes active. It is built offline.",
    ),
    rule(
        "MG024",
        Caution,
        true,
        false,
        "An index becomes inactive. Programs that use it fail until it is built again.",
    ),
    rule(
        "MG025",
        Caution,
        false,
        false,
        "A `.df` file does not move an existing table or index to another area. The plan gives the `proutil tablemove` or `proutil idxmove` line, and a LOB field needs a dump and load.",
    ),
    rule(
        "MG026",
        Caution,
        true,
        false,
        "The format or the width of a field gets narrower. A script lists the values that do not fit.",
    ),
    rule(
        "MG027",
        Safe,
        true,
        false,
        "Attributes of a table change. This takes a short schema lock.",
    ),
    rule(
        "MG028",
        Safe,
        true,
        false,
        "Attributes of a sequence change. This takes a short schema lock.",
    ),
    rule(
        "MG029",
        Caution,
        true,
        false,
        "An index is new and unique, or becomes unique. A script lists the duplicate values first.",
    ),
    rule(
        "MG030",
        Caution,
        true,
        false,
        "A decimal field gets fewer decimal places. Values are rounded the next time they are written.",
    ),
    rule(
        "MG031",
        Caution,
        true,
        false,
        "The range of a sequence gets narrower, or its cycling changes. The next value can fail or repeat.",
    ),
    rule(
        "MG032",
        DataLoss,
        false,
        true,
        "A copy to the new field keeps less than the old field holds: elements, decimal places or time. A script exports the old values first.",
    ),
];

pub(crate) fn risk(code: Code, object: ObjectName, title: impl Into<String>) -> Risk {
    let rule = &RISKS[code as usize];
    assert_eq!(
        rule.code.get(2..).and_then(|n| n.parse::<usize>().ok()),
        Some(code as usize),
        "a code is the place of its rule"
    );
    Risk {
        code: rule.code.to_string(),
        level: rule.level,
        object,
        title: title.into(),
        online: rule.online,
        recompile: rule.recompile,
    }
}

fn named(kind: ObjectKind, table: Option<&str>, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: table.map(str::to_string),
        name: name.to_string(),
    }
}

/// The risks of the changes of `diff`. `staged` says whether the plan has
/// the sections in steps.
pub(crate) fn risks(diff: &SchemaDiff, plans: &[TablePlan<'_>], staged: bool) -> Vec<Risk> {
    let mut out = Vec::new();
    for table in &diff.tables {
        let plan = (plans.iter()).find(|p| fold(&p.to.display_name) == fold(&table.name));
        table_risks(&mut out, table, plan, staged);
    }
    for sequence in &diff.sequences {
        sequence_risks(&mut out, sequence);
    }
    out
}

fn table_risks(out: &mut Vec<Risk>, diff: &TableDiff, plan: Option<&TablePlan<'_>>, staged: bool) {
    let object = named(ObjectKind::Table, None, &diff.name);
    match &diff.change {
        ObjectChange::Added => {
            out.push(risk(Code::AddTable, object, "New table."));
            return;
        }
        ObjectChange::Removed => {
            let title = "The table and its rows are dropped.";
            out.push(risk(Code::DropTable, object, title));
            return;
        }
        ObjectChange::Renamed { from } => {
            let title = format!("Renamed from {from}. Recompile the programs that use it.");
            out.push(risk(Code::Rename, object.clone(), title));
        }
        ObjectChange::Changed | ObjectChange::Same => {}
    }
    attribute_risks(out, &object, &diff.attributes, Code::TableAttributes);
    let Some(plan) = plan else {
        return;
    };
    for field in &diff.fields {
        field_risks(out, &diff.name, field, plan, staged);
    }
    for index in &diff.indexes {
        index_risks(out, &diff.name, index, plan, staged);
    }
}

/// The risks of the attributes that every kind of object shares.
fn attribute_risks(out: &mut Vec<Risk>, object: &ObjectName, changes: &[AttrChange], rest: Code) {
    let has = |keywords: &[&str]| {
        changes
            .iter()
            .any(|c| keywords.contains(&c.keyword.as_str()))
    };
    if has(&["NAME"]) {
        let code = if object.kind == ObjectKind::Field {
            Code::RenameField
        } else {
            Code::Rename
        };
        out.push(risk(
            code,
            object.clone(),
            "The name changes case. Recompile the programs that use it.",
        ));
    }
    if has(&["VALEXP", "VALMSG"]) {
        out.push(risk(
            Code::Validation,
            object.clone(),
            "The validation changes. Recompile the programs that use it.",
        ));
    }
    if has(&["TABLE-TRIGGER", "FIELD-TRIGGER"]) {
        out.push(risk(
            Code::Trigger,
            object.clone(),
            "The triggers change. Online only when every client runs 12.2 or later.",
        ));
    }
    if changes.iter().any(|c| c.class == AttrClass::Physical) {
        out.push(risk(
            Code::Storage,
            object.clone(),
            storage_title(object, changes),
        ));
    }
    let shared = [
        "NAME",
        "VALEXP",
        "VALMSG",
        "TABLE-TRIGGER",
        "FIELD-TRIGGER",
        "AS",
        "EXTENT",
        "MANDATORY",
        "CASE-SENSITIVE",
        "UNIQUE",
        "WORD",
        "IS-LOCAL",
        "INDEX-FIELD",
        "PRIMARY",
        "INACTIVE",
    ];
    let guarded = guarded_risks(out, object, changes);
    let others: Vec<&str> = (changes.iter())
        .filter(|c| c.class == AttrClass::Logical && !shared.contains(&c.keyword.as_str()))
        .filter(|c| !guarded.contains(&c.keyword.as_str()))
        .map(|c| c.keyword.as_str())
        .collect();
    if !others.is_empty() {
        let title = format!(
            "{} changes. Online, with a short schema lock.",
            others.join(", ")
        );
        out.push(risk(rest, object.clone(), title));
    }
}

/// Raises the risks of the attributes that lose precision or stop programs
/// at run time, and gives the keywords that it covered.
fn guarded_risks<'c>(
    out: &mut Vec<Risk>,
    object: &ObjectName,
    changes: &'c [AttrChange],
) -> Vec<&'c str> {
    let mut covered = Vec::new();
    for change in changes {
        let (old, new) = (number(&change.old), number(&change.new));
        let found = match change.keyword.as_str() {
            "DECIMALS" => {
                let lower = new.unwrap_or(0) < old.unwrap_or(0);
                lower.then_some((
                    Code::Decimals,
                    "Fewer decimal places. Values are rounded the next time they are written.",
                ))
            }
            "MAX-VAL" => {
                let lower = matches!((old, new), (Some(old), Some(new)) if new < old)
                    || (old.is_none() && new.is_some());
                lower.then_some((
                    Code::Range,
                    "The largest value gets lower. The next value can fail.",
                ))
            }
            "MIN-VAL" => {
                let higher = matches!((old, new), (Some(old), Some(new)) if new > old);
                higher.then_some((
                    Code::Range,
                    "The smallest value gets higher. The next value can fail.",
                ))
            }
            "CYCLE-ON-LIMIT" => Some((
                Code::Range,
                "Cycling changes. A sequence that cycles repeats its values.",
            )),
            _ => None,
        };
        let Some((code, title)) = found else {
            continue;
        };
        covered.push(change.keyword.as_str());
        let raised = out
            .iter()
            .any(|r| r.code == RISKS[code as usize].code && r.object == *object);
        if !raised {
            out.push(risk(code, object.clone(), title));
        }
    }
    covered
}

fn number(value: &Option<String>) -> Option<i64> {
    value
        .as_deref()
        .and_then(|v| v.trim_matches('"').parse().ok())
}

fn field_risks(
    out: &mut Vec<Risk>,
    table: &str,
    diff: &FieldDiff,
    plan: &TablePlan<'_>,
    staged: bool,
) {
    let object = named(ObjectKind::Field, Some(table), &diff.name);
    let to = plan.to.field(&diff.name);
    match &diff.change {
        ObjectChange::Added => {
            out.push(risk(
                Code::AddField,
                object.clone(),
                "New field. Old programs keep working.",
            ));
            if to.is_some_and(|field| field.mandatory) {
                let title = if staged {
                    "A new mandatory field. A script fills the rows that are there."
                } else {
                    "A new mandatory field. No script fills the rows that are there."
                };
                out.push(risk(Code::Mandatory, object, title));
            }
            return;
        }
        ObjectChange::Removed => {
            out.push(risk(
                Code::DropField,
                object,
                "The field and its data are dropped. It runs offline.",
            ));
            return;
        }
        ObjectChange::Renamed { from } => {
            let title = format!("Renamed from {from}. Recompile the programs that use it.");
            out.push(risk(Code::RenameField, object.clone(), title));
        }
        ObjectChange::Changed | ObjectChange::Same => {}
    }
    let pair = to.and_then(|field| plan.pair_of_to(field.name.as_str()));
    let recreated = pair.is_some_and(|p| crate::convert::needs_new_field(p.from, p.to));
    if let Some(pair) = pair {
        shape_risk(out, &object, pair, staged);
        if pair.to.mandatory && !pair.from.mandatory {
            out.push(risk(
                Code::Mandatory,
                object.clone(),
                "The field becomes mandatory. A script fills unknown values first.",
            ));
        }
        if pair.to.case_sensitive != pair.from.case_sensitive {
            out.push(risk(
                Code::CaseSensitive,
                object.clone(),
                "Case sensitivity changes. Its indexes are built again offline.",
            ));
        }
        if narrower(&diff.attributes) {
            out.push(risk(
                Code::Narrower,
                object.clone(),
                "The format or width gets narrower. A script lists the values that do not fit.",
            ));
        }
    }
    if !recreated {
        attribute_risks(out, &object, &diff.attributes, Code::FieldAttributes);
    }
}

fn shape_risk(
    out: &mut Vec<Risk>,
    object: &ObjectName,
    pair: &crate::table::FieldPair<'_>,
    staged: bool,
) {
    let (from, to) = (pair.from, pair.to);
    let change = format!("{} to {}", copy::shape(from), copy::shape(to));
    match &pair.way {
        FieldWay::Int64 if staged => out.push(risk(
            Code::Int64,
            object.clone(),
            "Integer to int64 runs online and keeps the values.",
        )),
        FieldWay::Int64 => {
            let title = format!("{change}. The field is dropped and added, and its data is lost.");
            out.push(risk(Code::LoseData, object.clone(), title));
        }
        FieldWay::Staged { temp, .. } if staged => {
            out.push(copy_risk(object, (from, to), (&change, temp)));
        }
        FieldWay::Staged { .. } | FieldWay::Late if crate::convert::needs_new_field(from, to) => {
            let title = format!("{change}. The field is dropped and added, and its data is lost.");
            out.push(risk(Code::LoseData, object.clone(), title));
        }
        _ => {}
    }
}

/// The risk of a copy to a new field: data loss when the new field keeps less.
fn copy_risk(
    object: &ObjectName,
    (from, to): (&Field, &Field),
    (change, temp): (&str, &str),
) -> Risk {
    let moves = format!(
        "The data moves through the new field {temp}; run the copy script between the steps."
    );
    if let Some(lost) = copy::lost(from, to) {
        let title =
            format!("{change}. The new field loses {lost}. Run the export script first. {moves}");
        return risk(Code::Lossy, object.clone(), title);
    }
    let code = if from.data_type == to.data_type {
        Code::CopyExtent
    } else {
        Code::CopyType
    };
    let form = match copy::text_form(from, to) {
        Some(TextForm::Numbers) => {
            " The script reads numbers as 1,234.5, with a line at its top to change that, and stops at a number that it would change, such as 1.5 for an integer."
        }
        Some(TextForm::Dates) if to.data_type == SchemaType::Date => {
            " The script reads dates as month, day, year, with a line at its top to change that, and stops at a date with a time and at a year of fewer than four digits."
        }
        Some(TextForm::Dates) if to.data_type == SchemaType::Datetime => {
            " The script reads dates as month, day, year, with a line at its top to change that, and stops at a time zone and at a year of fewer than four digits."
        }
        Some(TextForm::Dates) => {
            " The script reads dates as month, day, year, with a line at its top to change that, and stops at a year of fewer than four digits."
        }
        None => "",
    };
    risk(code, object.clone(), format!("{change}. {moves}{form}"))
}

fn narrower(changes: &[AttrChange]) -> bool {
    changes.iter().any(|change| {
        let number = |value: &Option<String>| value.as_deref().and_then(|v| v.parse::<u64>().ok());
        match change.keyword.as_str() {
            "MAX-WIDTH" => matches!((number(&change.old), number(&change.new)), (Some(old), Some(new)) if new < old),
            "FORMAT" => match (&change.old, &change.new) {
                (Some(old), Some(new)) => width(new) < width(old),
                _ => false,
            },
            _ => false,
        }
    })
}

fn width(format: &str) -> usize {
    let format = format.trim_matches('"');
    let digits: String = format
        .chars()
        .skip_while(|c| *c != '(')
        .skip(1)
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse::<usize>().unwrap_or(format.chars().count())
}

fn index_risks(
    out: &mut Vec<Risk>,
    table: &str,
    diff: &IndexDiff,
    plan: &TablePlan<'_>,
    staged: bool,
) {
    let object = named(ObjectKind::Index, Some(table), &diff.name);
    let to = plan
        .to
        .indexes
        .iter()
        .find(|i| fold(&i.display_name) == fold(&diff.name));
    let activated = to.is_some_and(|index| staged && plan.activated(index));
    match &diff.change {
        ObjectChange::Added => {
            let Some(index) = to else {
                return;
            };
            if activated {
                out.push(activation(
                    plan,
                    index.display_name.as_str(),
                    object.clone(),
                ));
            } else if index.inactive {
                out.push(risk(
                    Code::AddInactiveIndex,
                    object.clone(),
                    "New inactive index.",
                ));
            } else {
                out.push(risk(
                    Code::ActiveIndex,
                    object.clone(),
                    "New active index on a table that has rows. It is built offline.",
                ));
            }
            if index.unique && !index.word {
                out.push(risk(
                    Code::Unique,
                    object,
                    "A new unique index. A script lists duplicate values first.",
                ));
            }
            return;
        }
        ObjectChange::Removed => {
            out.push(risk(
                Code::DropIndex,
                object,
                "The index is dropped. Recompile the programs that name it.",
            ));
            return;
        }
        ObjectChange::Renamed { from } => {
            let title = format!("Renamed from {from}. Recompile the programs that name it.");
            out.push(risk(Code::Rename, object.clone(), title));
        }
        ObjectChange::Changed | ObjectChange::Same => {}
    }
    index_attribute_risks(out, &object, diff, plan, activated);
    attribute_risks(out, &object, &diff.attributes, Code::FieldAttributes);
}

fn index_attribute_risks(
    out: &mut Vec<Risk>,
    object: &ObjectName,
    diff: &IndexDiff,
    plan: &TablePlan<'_>,
    activated: bool,
) {
    let change = |keyword: &str| diff.attributes.iter().find(|c| c.keyword == keyword);
    let to_yes = |keyword: &str| change(keyword).is_some_and(|c| c.new.as_deref() == Some("yes"));
    if ["INDEX-FIELD", "UNIQUE", "WORD", "IS-LOCAL"]
        .iter()
        .any(|k| change(k).is_some())
    {
        out.push(risk(
            Code::Reshape,
            object.clone(),
            "The fields or the kind of the index change. It is built again offline.",
        ));
    }
    if to_yes("UNIQUE") {
        out.push(risk(
            Code::Unique,
            object.clone(),
            "The index becomes unique. A script lists duplicate values first.",
        ));
    }
    if to_yes("PRIMARY") {
        out.push(risk(Code::Primary, object.clone(), "New primary index."));
    }
    match change("INACTIVE").map(|c| c.new.as_deref() == Some("yes")) {
        Some(true) => out.push(risk(
            Code::Deactivate,
            object.clone(),
            "The index becomes inactive. Programs that use it fail until it is built again.",
        )),
        Some(false) if activated => out.push(activation(plan, &diff.name, object.clone())),
        Some(false) => out.push(risk(
            Code::ActiveIndex,
            object.clone(),
            "The index becomes active. It is built offline.",
        )),
        None => {}
    }
}

fn activation(plan: &TablePlan<'_>, index: &str, object: ObjectName) -> Risk {
    let before = (plan.activations().into_iter())
        .find(|(_, after)| fold(after) == fold(index))
        .map_or_else(|| index.to_string(), |(before, _)| before);
    let title = format!(
        "Build the index after the post-deploy step: proutil <db> -C idxactivate {}.{before}. It may run online on recent releases.",
        plan.from.display_name
    );
    risk(Code::ActivateIndex, object, title)
}

/// The `proutil` line that moves an existing table or index to its new
/// area, which a `.df` cannot do.
fn storage_title(object: &ObjectName, changes: &[AttrChange]) -> String {
    let area = (changes.iter())
        .find(|c| c.keyword == "AREA")
        .and_then(|c| c.new.as_deref());
    let line = match (object.kind, area) {
        (ObjectKind::Table, Some(area)) => Some(storage::command(&object.name, None, area)),
        (ObjectKind::Index, Some(area)) => object
            .table
            .as_deref()
            .map(|table| storage::command(table, Some(&object.name), area)),
        _ => None,
    };
    let lob = changes
        .iter()
        .any(|c| c.keyword == "LOB-AREA" && c.new.is_some());
    match line {
        Some(line) => format!("Move it after the offline step: {line}. A .df does not move data."),
        None if lob && object.kind == ObjectKind::Field => {
            "OpenEdge cannot move a LOB field to another area, and tablemove leaves it: dump and load the table.".to_string()
        }
        None => {
            "The storage changes. A .df does not move the data: proutil tablemove or idxmove does."
                .to_string()
        }
    }
}

fn sequence_risks(out: &mut Vec<Risk>, diff: &SequenceDiff) {
    let object = named(ObjectKind::Sequence, None, &diff.name);
    match &diff.change {
        ObjectChange::Added => out.push(risk(Code::AddSequence, object, "New sequence.")),
        ObjectChange::Removed => out.push(risk(
            Code::DropSequence,
            object,
            "The sequence and its current value are dropped.",
        )),
        ObjectChange::Renamed { from } => {
            let title = format!("Renamed from {from}. Recompile the programs that use it.");
            out.push(risk(Code::Rename, object.clone(), title));
            attribute_risks(out, &object, &diff.attributes, Code::SequenceAttributes);
        }
        ObjectChange::Changed | ObjectChange::Same => {
            attribute_risks(out, &object, &diff.attributes, Code::SequenceAttributes);
        }
    }
}
