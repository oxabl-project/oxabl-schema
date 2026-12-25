//! The names of the arguments of a call, checked against the schema that the tool shows.

use serde_json::{Map, Value};

/// The first name in `arguments` that `tool` does not have, and those that it has.
pub fn unknown(tool: &str, schema: &Value, arguments: &Map<String, Value>) -> Option<String> {
    in_object(tool, schema, arguments)
}

fn in_object(place: &str, schema: &Value, fields: &Map<String, Value>) -> Option<String> {
    let known = schema["properties"].as_object()?;
    if schema["additionalProperties"] == false {
        if let Some(name) = fields.keys().find(|name| !known.contains_key(*name)) {
            let mut names: Vec<&str> = known.keys().map(String::as_str).collect();
            names.sort_unstable();
            let takes = if names.is_empty() {
                "nothing".to_string()
            } else {
                names.join(", ")
            };
            return Some(format!("{place} has no {name}. It takes {takes}."));
        }
    }
    fields
        .iter()
        .find_map(|(name, value)| in_value(name, known.get(name)?, value))
}

/// A schema is a few levels deep and never holds itself, so this ends with it.
fn in_value(place: &str, schema: &Value, value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => {
            let schema = schema.get("items")?;
            items.iter().find_map(|item| in_value(place, schema, item))
        }
        Value::Object(fields) => in_object(place, variant(schema, fields)?, fields),
        _ => None,
    }
}

/// The schema of one kind of edit, or the schema itself when it has no kinds.
fn variant<'s>(schema: &'s Value, fields: &Map<String, Value>) -> Option<&'s Value> {
    let Some(variants) = schema["oneOf"].as_array() else {
        return Some(schema);
    };
    let edit = fields.get("edit")?;
    variants
        .iter()
        .find(|variant| variant["properties"]["edit"]["const"] == *edit)
}
