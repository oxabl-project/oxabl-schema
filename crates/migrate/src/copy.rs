//! The script that copies the data of a field to the field that replaces it.

use oxabl_schema::{Field, SchemaType};

use crate::abl::{self, Batch, TextForm, extent_of, fill_body, fill_value, indented, string};
use crate::convert::conversion;
use crate::names::{Name, type_name};

/// The places that a decimal field has when its `.df` gives none.
const DECIMALS_DEFAULT: u32 = 10;

/// What a copy from `from` to `to` leaves behind that the new field cannot
/// hold, or `None` when it keeps everything.
pub(crate) fn lost(from: &Field, to: &Field) -> Option<String> {
    let mut parts = Vec::new();
    match (extent_of(from), extent_of(to)) {
        (Some(old), Some(new)) if new < old => {
            parts.push(format!("the elements {} to {old}", new + 1));
        }
        (Some(old), None) if old > 1 => parts.push(format!("the elements 2 to {old}")),
        _ => {}
    }
    let kind = match (&from.data_type, &to.data_type) {
        (SchemaType::Decimal, SchemaType::Integer | SchemaType::Int64) => {
            Some("the decimal places")
        }
        (SchemaType::Datetime, SchemaType::Date) => Some("the time"),
        (SchemaType::DatetimeTz, SchemaType::Date) => Some("the time and the zone"),
        (SchemaType::DatetimeTz, SchemaType::Datetime) => Some("the time zone"),
        _ => None,
    };
    parts.extend(kind.map(str::to_string));
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// The text format that the copy reads, when the old field is text.
pub(crate) fn text_form(from: &Field, to: &Field) -> Option<TextForm> {
    if from.data_type != SchemaType::Character {
        return None;
    }
    match to.data_type {
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => Some(TextForm::Numbers),
        SchemaType::Date | SchemaType::Datetime | SchemaType::DatetimeTz => Some(TextForm::Dates),
        _ => None,
    }
}

fn variable_type(data_type: &SchemaType) -> Option<&'static str> {
    Some(match data_type {
        SchemaType::Character => "CHARACTER",
        SchemaType::Integer => "INTEGER",
        SchemaType::Int64 => "INT64",
        SchemaType::Decimal => "DECIMAL",
        SchemaType::Logical => "LOGICAL",
        SchemaType::Date => "DATE",
        SchemaType::Datetime => "DATETIME",
        SchemaType::DatetimeTz => "DATETIME-TZ",
        _ => return None,
    })
}

fn describe(field: &Field) -> String {
    match extent_of(field) {
        Some(extent) => format!("{} extent {extent}", type_name(&field.data_type)),
        None => type_name(&field.data_type).to_string(),
    }
}

/// The field that holds the data now, and the new field that takes it.
pub(crate) struct Copy<'f> {
    pub table: Name<'f>,
    pub from: &'f Field,
    pub to: &'f Field,
    pub source: Name<'f>,
    pub temp: Name<'f>,
}

/// How the elements of the old field meet those of the new one.
struct Elements {
    /// The `DO` loop over both extents.
    count: Option<u32>,
    read_at: &'static str,
    write_at: &'static str,
}

fn elements(from: &Field, to: &Field) -> Elements {
    match (extent_of(from), extent_of(to)) {
        (Some(old), Some(new)) => Elements {
            count: Some(old.min(new)),
            read_at: "[iElement]",
            write_at: "[iElement]",
        },
        (Some(_), None) => Elements {
            count: None,
            read_at: "[1]",
            write_at: "",
        },
        (None, Some(_)) => Elements {
            count: None,
            read_at: "",
            write_at: "[1]",
        },
        (None, None) => Elements {
            count: None,
            read_at: "",
            write_at: "",
        },
    }
}

impl Copy<'_> {
    /// Statements that put the converted value of one element of `buffer`
    /// in `vNew`, or stop the script when it does not convert.
    fn convert(&self, buffer: &str, at: &str, function: &str) -> String {
        let (table, source) = (self.table, self.source);
        let read = format!("{buffer}.{source}{at}");
        let call = if function.is_empty() {
            read.clone()
        } else {
            format!("{function}({read})")
        };
        let present = if self.from.data_type == SchemaType::Character {
            format!("{read} <> ? AND TRIM({read}) <> \"\"")
        } else {
            format!("{read} <> ?")
        };
        let label = string(&format!("{table}.{source}"));
        let mut out = format!(
            "vNew = ?.\nASSIGN vNew = {call} NO-ERROR.\nIF (ERROR-STATUS:ERROR OR vNew = ?) AND {present} THEN DO:\n  MESSAGE \"Does not convert:\" {label} STRING({read}) \"in the row\" STRING(rRow).\n  RETURN ERROR \"A value does not convert.\".\nEND.\n"
        );
        if self.to.mandatory {
            if let Some(value) = fill_value(self.to) {
                out.push_str(&format!("IF vNew = ? THEN\n  vNew = {value}.\n"));
            }
        }
        out
    }

    /// A logical expression that says whether `vNew` is what the new field holds.
    fn same(&self, buffer: &str, at: &str) -> String {
        let held = format!("{buffer}.{}{at}", self.temp);
        match self.to.data_type {
            SchemaType::Character => format!("COMPARE(vNew, \"EQ\", {held}, \"RAW\")"),
            SchemaType::Decimal => {
                let places = self.to.decimals.unwrap_or(DECIMALS_DEFAULT);
                format!("ROUND(vNew, {places}) = {held}")
            }
            _ => format!("vNew = {held}"),
        }
    }

    fn each(&self, text: &str, elements: &Elements) -> String {
        match elements.count {
            Some(count) => format!("DO iElement = 1 TO {count}:\n{}END.\n", indented(text, 1)),
            None => text.to_string(),
        }
    }

    /// Statements on `bRead` that run `NEXT` for a row whose new field is
    /// already what the copy writes.
    fn skip(&self, function: &str, elements: &Elements) -> String {
        let at = elements.write_at;
        let compare = format!(
            "{}IF NOT {} THEN\n  lChange = YES.\n",
            self.convert("bRead", elements.read_at, function),
            self.same("bRead", at)
        );
        let mut text = format!("lChange = NO.\n{}", self.each(&compare, elements));
        if self.to.mandatory && extent_of(self.to).is_some() && fill_value(self.to).is_some() {
            let temp = self.temp;
            text.push_str(&format!(
                "DO iElement = 1 TO EXTENT(bRead.{temp}):\n  IF bRead.{temp}[iElement] = ? THEN\n    lChange = YES.\nEND.\n"
            ));
        }
        text.push_str("IF NOT lChange THEN\n  NEXT.\n");
        indented(&text, 1)
    }

    fn body(&self, function: &str, elements: &Elements) -> String {
        let temp = self.temp;
        let assign = format!(
            "{}ASSIGN bWrite.{temp}{} = vNew.\n",
            self.convert("bWrite", elements.read_at, function),
            elements.write_at
        );
        let mut body = indented(&self.each(&assign, elements), 3);
        if self.to.mandatory {
            body.push_str(&fill_body(self.to, temp));
        }
        body
    }
}

/// The script that copies `from` to `to`, or `None` when ABL has no
/// conversion between their types.
pub(crate) fn script(copy: &Copy<'_>) -> Option<String> {
    let function = conversion(&copy.from.data_type, &copy.to.data_type)?;
    let variable = variable_type(&copy.to.data_type)?;
    let elements = elements(copy.from, copy.to);
    let purpose = format!(
        "Copies {}.{} ({}) to {}.{} ({}).",
        copy.table,
        copy.source,
        describe(copy.from),
        copy.table,
        copy.temp,
        describe(copy.to)
    );
    Some(abl::batch(&Batch {
        purpose: &purpose,
        table: copy.table,
        text: text_form(copy.from, copy.to),
        filter: None,
        declare: format!("DEFINE VARIABLE vNew AS {variable} NO-UNDO.\n\n"),
        skip: copy.skip(function, &elements),
        body: copy.body(function, &elements),
    }))
}

/// The name of the type of `field`, with its extent.
pub(crate) fn shape(field: &Field) -> String {
    describe(field)
}
