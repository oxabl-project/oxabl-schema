//! What some tools change in a reply before it goes to a model.

use oxabl_schema_api::{Command, VersionRef};
use serde_json::{Value, json};

use crate::answer;
use crate::protocol::{self, Call};
use crate::tools::Args;

/// The most tables of one call of `table`.
pub const TABLES_MAX: usize = 20;

const LEVELS: [&str; 3] = ["hint", "warning", "problem"];

/// Drops what the arguments did not ask for.
pub fn adjust(tool: &str, args: &Args<'_>, data: &mut Value) -> Result<(), String> {
    match tool {
        "table" => {
            if !include_df(args)? {
                drop_df(data);
            }
            Ok(())
        }
        "findings" => findings(args, data),
        "measure" => {
            quiet(data);
            Ok(())
        }
        "history" => history(args, data),
        _ => Ok(()),
    }
}

/// Several tables in one answer. `None` when the client went away.
pub fn tables(call: &Call<'_>, args: &Args<'_>, offset: usize) -> Option<Value> {
    let names: Vec<String> = match args.parsed("names") {
        Ok(names) => names,
        Err(message) => return Some(answer::error("invalid", &message)),
    };
    if names.is_empty() || names.len() > TABLES_MAX {
        let message = format!("names holds 1 to {TABLES_MAX} tables.");
        return Some(answer::error("invalid", &message));
    }
    let (version, keep_df) = match (args.version("version", VersionRef::Draft), include_df(args)) {
        (Ok(version), Ok(keep_df)) => (version, keep_df),
        (Err(message), _) | (_, Err(message)) => return Some(answer::error("invalid", &message)),
    };
    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        let command = Command::Table {
            version: version.clone(),
            name: name.clone(),
        };
        let mut data = match protocol::run(call, command)? {
            Ok(reply) => answer::data(&reply).unwrap_or(Value::Null),
            Err(failure) => json!({ "name": name, "error": failure.message }),
        };
        if !keep_df {
            drop_df(&mut data);
        }
        tables.push(data);
    }
    Some(answer::shaped(
        Value::Array(tables),
        Some(""),
        offset,
        false,
    ))
}

fn include_df(args: &Args<'_>) -> Result<bool, String> {
    match args.present("include_df") {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err("include_df must be true or false.".into()),
    }
}

fn drop_df(table: &mut Value) {
    if let Some(fields) = table.as_object_mut() {
        fields.remove("df");
    }
}

fn findings(args: &Args<'_>, data: &mut Value) -> Result<(), String> {
    let codes: Vec<String> = args.parsed("codes")?;
    let lowest = match args.optional_text("level")? {
        None => 0,
        Some(level) => LEVELS
            .iter()
            .position(|known| *known == level)
            .ok_or("level is hint, warning or problem.")?,
    };
    let table = args.optional_text("table")?;
    let Some(list) = data.as_array_mut() else {
        return Ok(());
    };
    list.retain(|finding| {
        let code = finding["code"].as_str().unwrap_or("");
        let level = finding["level"].as_str().unwrap_or("");
        let rank = LEVELS.iter().position(|known| *known == level).unwrap_or(0);
        let coded =
            codes.is_empty() || codes.iter().any(|prefix| code.starts_with(prefix.as_str()));
        coded
            && rank >= lowest
            && table
                .as_deref()
                .is_none_or(|table| owned_by(finding, table))
    });
    for finding in list.iter_mut() {
        let count = finding["fix"].as_array().map_or(0, Vec::len);
        if let Some(fields) = finding.as_object_mut() {
            fields.remove("fix");
            if count > 0 {
                fields.insert("fix_edits".into(), json!(count));
            }
        }
    }
    Ok(())
}

fn owned_by(finding: &Value, table: &str) -> bool {
    let object = &finding["object"];
    let owner = object["table"].as_str().or_else(|| {
        let is_table = object["kind"] == "table";
        if is_table {
            object["name"].as_str()
        } else {
            None
        }
    });
    owner.is_some_and(|owner| owner.eq_ignore_ascii_case(table))
}

/// Leaves out the tables and indexes with no counted activity.
fn quiet(telemetry: &mut Value) {
    for list in ["tables", "indexes"] {
        if let Some(rows) = telemetry[list].as_array_mut() {
            rows.retain(|row| {
                let counts = row.as_object().into_iter().flatten();
                counts
                    .filter(|(key, _)| *key != "table" && *key != "index")
                    .any(|(_, count)| count.as_u64().is_some_and(|count| count > 0))
            });
        }
    }
}

/// Every sample with its activity, areas, sessions and lock waits; the newest one in full.
fn history(args: &Args<'_>, data: &mut Value) -> Result<(), String> {
    let full = match args.present("full") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err("full must be true or false.".into()),
    };
    let Some(samples) = data.as_array_mut() else {
        return Ok(());
    };
    let newest = samples.len().saturating_sub(1);
    for (at, sample) in samples.iter_mut().enumerate() {
        quiet(sample);
        if full || at == newest {
            continue;
        }
        if let Some(fields) = sample.as_object_mut() {
            for detail in ["tables", "indexes", "sizes", "sequences"] {
                fields.remove(detail);
            }
        }
    }
    Ok(())
}
