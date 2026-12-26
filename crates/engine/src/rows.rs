//! The test rows of a simulation.

use std::collections::BTreeMap;

use oxabl_schema::{Field, SchemaType, Table};
use oxabl_schema_api::{ChangeKind, ObjectChange};
use oxabl_schema_link::is_object_name;
use oxabl_schema_migrate::changes;

use crate::Leg;
use crate::migration::SIMULATED_ROWS;

/// The type that a field takes, by table and field name in lower case,
/// before the first change of it.
pub(crate) type Wanted = BTreeMap<(String, String), String>;

/// The new type of each field that a leg retypes, by its names at the start.
pub(crate) fn wanted(legs: &[Leg]) -> Wanted {
    let mut found = Wanted::new();
    for leg in legs {
        let all = changes(&leg.from, &leg.to, &leg.migration.renames);
        for table in all
            .objects
            .iter()
            .filter(|t| t.kind != Some(ChangeKind::Added))
        {
            let before = table.old_name.as_deref().unwrap_or(&table.object.name);
            for field in table.members.iter().filter(|member| retyped(member)) {
                let name = field.old_name.as_deref().unwrap_or(&field.object.name);
                let new = field
                    .attributes
                    .iter()
                    .find(|attribute| attribute.keyword == "AS")
                    .and_then(|attribute| attribute.new.clone());
                let key = (before.to_ascii_lowercase(), name.to_ascii_lowercase());
                if let Some(new) = new {
                    found.entry(key).or_insert_with(|| new.to_ascii_lowercase());
                }
            }
        }
    }
    found
}

fn retyped(change: &ObjectChange) -> bool {
    change.kind != Some(ChangeKind::Added)
        && change
            .attributes
            .iter()
            .any(|attribute| attribute.keyword == "AS")
}

/// The text of a date that a copy reads as month, day and year.
const DATE_TEXT: &str = "STRING(MONTH(TODAY + i), \"99\") + \"/\" + STRING(DAY(TODAY + i), \"99\") + \"/\" + STRING(YEAR(TODAY + i), \"9999\")";

/// An ABL expression for the value of `field` in row `i`, or `None` for a
/// type that has no plain value. `target` is the type that the field takes.
fn value(field: &Field, target: Option<&str>) -> Option<String> {
    Some(match field.data_type {
        SchemaType::Character => match target {
            Some("integer" | "int64" | "decimal") => "STRING(i)".to_string(),
            Some("logical") => "STRING(i MODULO 2 = 0, \"yes/no\")".to_string(),
            Some("date") => DATE_TEXT.to_string(),
            Some("datetime") => format!("{DATE_TEXT} + \" 10:11:12.123\""),
            Some("datetime-tz") => format!("{DATE_TEXT} + \" 10:11:12.123+00:00\""),
            _ => "\"r\" + STRING(i)".to_string(),
        },
        SchemaType::Longchar => "\"r\" + STRING(i)".to_string(),
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => "i".to_string(),
        SchemaType::Logical => "(i MODULO 2 = 0)".to_string(),
        SchemaType::Date => "TODAY + i".to_string(),
        SchemaType::Datetime | SchemaType::DatetimeTz => "NOW".to_string(),
        _ => return None,
    })
}

/// The statements that make the rows of `table`. A table or a field whose
/// name OpenEdge does not allow has none, so that no such name reaches code.
pub(crate) fn write_rows(abl: &mut String, table: &Table, wanted: &Wanted) {
    let name = &table.display_name;
    if !is_object_name(name) {
        return;
    }
    let mut assigns = String::new();
    for field in table.fields.iter().filter(|field| field.extent.is_none()) {
        let key = (
            name.to_ascii_lowercase(),
            field.display_name.to_ascii_lowercase(),
        );
        let target = wanted.get(&key).map(String::as_str);
        let Some(value) = value(field, target).filter(|_| is_object_name(&field.display_name))
        else {
            continue;
        };
        assigns.push_str(&format!("\n      {name}.{} = {value}", field.display_name));
    }
    abl.push_str(&format!(
        "  DO i = 1 TO {SIMULATED_ROWS}:\n    CREATE {name}\n      .\n"
    ));
    if !assigns.is_empty() {
        abl.push_str(&format!("    ASSIGN{assigns}.\n"));
    }
    abl.push_str("  END.\n");
}
