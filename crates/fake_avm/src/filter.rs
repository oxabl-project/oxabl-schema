//! The filters of a page of rows, as the agent reads them.

use std::cmp::Ordering;

use oxabl_schema::{Index, SchemaType, Table};

use crate::data::{Record, compare};
use crate::wire::Request;

const FILTERS_MAX: usize = 8;
/// The word of the request where the filters start.
const FIRST_WORD: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equals,
    Begins,
    Contains,
    Greater,
    Less,
    Unknown,
}

pub struct Filter {
    /// The column, in lower case, as records keep it.
    column: String,
    field: String,
    data_type: SchemaType,
    op: Op,
    value: Option<String>,
}

fn op(word: &str) -> Option<Op> {
    Some(match word {
        "eq" => Op::Equals,
        "begins" => Op::Begins,
        "contains" => Op::Contains,
        "gt" => Op::Greater,
        "lt" => Op::Less,
        "unknown" => Op::Unknown,
        _ => return None,
    })
}

fn typed(name: &str, data_type: &SchemaType, op: Op, text: &str) -> Result<String, String> {
    let text = text.trim();
    let text_ops = matches!(op, Op::Begins | Op::Contains);
    match data_type {
        SchemaType::Character | SchemaType::Longchar => return Ok(text.to_string()),
        _ if text_ops => return Err(format!("{name} is not text. Use =, > or <.")),
        SchemaType::Integer | SchemaType::Int64 if text.parse::<i64>().is_err() => {
            return Err(format!("{name} holds whole numbers."));
        }
        SchemaType::Decimal if text.parse::<f64>().is_err() => {
            return Err(format!("{name} holds numbers, such as 1.50."));
        }
        SchemaType::Date if !is_date(text) => {
            return Err(format!("{name} holds dates, such as 2024-03-01."));
        }
        SchemaType::Logical => {
            if op != Op::Equals {
                return Err(format!("{name} is yes or no. Use =."));
            }
            return match text {
                "yes" | "true" => Ok("yes".into()),
                "no" | "false" => Ok("no".into()),
                _ => Err(format!("{name} is yes or no.")),
            };
        }
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal | SchemaType::Date => {}
        _ => return Err(format!("{name} can only be filtered with is unknown.")),
    }
    Ok(text.to_string())
}

fn is_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The filters of the request, or why they do not hold.
pub fn read(table: &Table, request: &Request) -> Result<Vec<Filter>, String> {
    let mut filters = Vec::new();
    for at in 0..FILTERS_MAX {
        let word = FIRST_WORD + at * 3;
        let name = request.field(word);
        if name.is_empty() {
            break;
        }
        let base = name.split('[').next().unwrap_or(name);
        let field = table
            .field(base)
            .ok_or_else(|| format!("There is no field {name}."))?;
        let array = field.extent.is_some_and(|extent| extent > 0);
        if array && base == name {
            return Err(format!("Pick one element of {base}, such as {base}[1]."));
        }
        let op = op(request.field(word + 1)).ok_or("The filter is not valid.")?;
        let value = match (op, request.field(word + 2).strip_prefix('=')) {
            (Op::Unknown, _) => None,
            (_, None) => return Err(format!("Give a value to compare {name} with.")),
            (_, Some(text)) => Some(typed(name, &field.data_type, op, text)?),
        };
        filters.push(Filter {
            column: name.to_lowercase(),
            field: field.display_name.to_lowercase(),
            data_type: field.data_type.clone(),
            op,
            value,
        });
    }
    Ok(filters)
}

impl Filter {
    fn holds(&self, record: &Record) -> bool {
        let stored = record.values.get(&self.column).and_then(Option::as_ref);
        let (Some(stored), Some(value)) = (stored, self.value.as_ref()) else {
            return self.op == Op::Unknown && stored.is_none();
        };
        let lower = stored.to_lowercase();
        let want = value.to_lowercase();
        let order = compare(&self.data_type, Some(stored), Some(value));
        match self.op {
            Op::Equals => order == Ordering::Equal,
            Op::Greater => order == Ordering::Greater,
            Op::Less => order == Ordering::Less,
            Op::Begins => lower.starts_with(&want),
            Op::Contains => lower.contains(&want),
            Op::Unknown => false,
        }
    }

    /// Whether an index that starts with this filter's field can answer it.
    fn keyed(&self) -> bool {
        matches!(
            self.op,
            Op::Equals | Op::Begins | Op::Greater | Op::Less | Op::Unknown
        )
    }
}

/// The index that the runtime reads by when the request names none: the first
/// active index that starts with a filtered field.
pub fn led_by<'t>(table: &'t Table, filters: &[Filter]) -> Option<&'t Index> {
    filters
        .iter()
        .filter(|filter| filter.keyed())
        .find_map(|filter| {
            table.indexes.iter().find(|index| {
                !index.word
                    && !index.inactive
                    && index
                        .fields
                        .first()
                        .is_some_and(|key| key.display_name.eq_ignore_ascii_case(&filter.field))
            })
        })
}

pub fn holds(filters: &[Filter], record: &Record) -> bool {
    filters.iter().all(|filter| filter.holds(record))
}

/// Whether an index answers the filters: the order index, or any index when
/// the request names none, starts with a filtered field.
pub fn indexed(table: &Table, chosen: Option<&Index>, named: bool, filters: &[Filter]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let leads = |index: &Index, field: &str| {
        index
            .fields
            .first()
            .is_some_and(|key| key.display_name.eq_ignore_ascii_case(field))
    };
    filters.iter().any(|filter| {
        if filter.op == Op::Contains {
            return !named
                && table
                    .indexes
                    .iter()
                    .any(|index| index.word && !index.inactive && leads(index, &filter.field));
        }
        if !filter.keyed() {
            return false;
        }
        match (named, chosen) {
            (true, Some(index)) => leads(index, &filter.field),
            _ => table
                .indexes
                .iter()
                .any(|index| !index.word && !index.inactive && leads(index, &filter.field)),
        }
    })
}
