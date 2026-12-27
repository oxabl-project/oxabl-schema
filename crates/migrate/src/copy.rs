//! The script that copies the data of a field to the field that replaces it.

use oxabl_schema::{Field, SchemaType};

use crate::abl::{self, Batch, TextForm, extent_of, fill_body, fill_value, indented, string};
use crate::convert::conversion;
use crate::names::{Name, type_name};

/// The decimal places that `field` keeps: a field whose `.df` gives none has none.
pub(crate) fn places(field: &Field) -> u32 {
    field.decimals.unwrap_or(0)
}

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
            Some("the decimal places".to_string())
        }
        (SchemaType::Decimal, SchemaType::Decimal) if places(to) < places(from) => {
            Some(format!("the decimal places beyond {}", places(to)))
        }
        (SchemaType::Datetime, SchemaType::Date) => Some("the time".to_string()),
        (SchemaType::DatetimeTz, SchemaType::Date) => Some("the time and the zone".to_string()),
        (SchemaType::DatetimeTz, SchemaType::Datetime) => Some("the time zone".to_string()),
        _ => None,
    };
    parts.extend(kind);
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

/// The decimal places of a number in text, with no trailing zero, and whether
/// its groups of digits are groups of thousands, in the format of the session.
const NUMBER_FUNCTIONS: &str = concat!(
    "FUNCTION placesOf RETURNS INTEGER (INPUT pcText AS CHARACTER, INPUT pcPoint AS CHARACTER):\n",
    "  IF NUM-ENTRIES(pcText, pcPoint) < 2 THEN\n",
    "    RETURN 0.\n",
    "  RETURN LENGTH(RIGHT-TRIM(TRIM(ENTRY(2, pcText, pcPoint), \" -+\"), \"0\")).\n",
    "END FUNCTION.\n",
    "FUNCTION groupsOk RETURNS LOGICAL (INPUT pcText AS CHARACTER, INPUT pcSeparator AS CHARACTER, INPUT pcPoint AS CHARACTER):\n",
    "  DEFINE VARIABLE cWhole AS CHARACTER NO-UNDO.\n",
    "  DEFINE VARIABLE i AS INTEGER NO-UNDO.\n",
    "  cWhole = ENTRY(1, TRIM(pcText), pcPoint).\n",
    "  DO i = 2 TO NUM-ENTRIES(cWhole, pcSeparator):\n",
    "    IF LENGTH(TRIM(ENTRY(i, cWhole, pcSeparator), \" -+\")) <> 3 THEN\n",
    "      RETURN FALSE.\n",
    "  END.\n",
    "  RETURN TRUE.\n",
    "END FUNCTION.\n"
);

/// `dayOf` reads the day of a text by itself, or gives unknown when the text does not say one day
/// with a year of four digits: the conversions of ABL take many texts for another day with no
/// error. `hasZone` tells a time zone, which a datetime moves to the zone of the session.
const DATE_FUNCTIONS: &str = concat!(
    "FUNCTION dayOf RETURNS DATE (INPUT pcText AS CHARACTER, INPUT pcOrder AS CHARACTER):\n",
    "  DEFINE VARIABLE cDay AS CHARACTER NO-UNDO.\n",
    "  DEFINE VARIABLE dDay AS DATE NO-UNDO.\n",
    "  cDay = ENTRY(1, pcText, \" \").\n",
    "  IF INDEX(cDay, \"T\") > 0 THEN\n",
    "    cDay = SUBSTRING(cDay, 1, INDEX(cDay, \"T\") - 1).\n",
    "  cDay = REPLACE(REPLACE(cDay, \"-\", \"/\"), \".\", \"/\").\n",
    "  IF LENGTH(cDay) = 8 AND NUM-ENTRIES(cDay, \"/\") = 1 THEN\n",
    "    cDay = IF pcOrder BEGINS \"y\"\n",
    "      THEN SUBSTRING(cDay, 1, 4) + \"/\" + SUBSTRING(cDay, 5, 2) + \"/\" + SUBSTRING(cDay, 7, 2)\n",
    "      ELSE SUBSTRING(cDay, 1, 2) + \"/\" + SUBSTRING(cDay, 3, 2) + \"/\" + SUBSTRING(cDay, 5, 4).\n",
    "  IF NUM-ENTRIES(cDay, \"/\") <> 3 OR TRIM(REPLACE(cDay, \"/\", \"\"), \"0123456789\") <> \"\" THEN\n",
    "    RETURN ?.\n",
    "  IF LENGTH(ENTRY(INDEX(pcOrder, \"y\"), cDay, \"/\")) < 4 THEN\n",
    "    RETURN ?.\n",
    "  dDay = DATE(\n",
    "    INTEGER(ENTRY(INDEX(pcOrder, \"m\"), cDay, \"/\")),\n",
    "    INTEGER(ENTRY(INDEX(pcOrder, \"d\"), cDay, \"/\")),\n",
    "    INTEGER(ENTRY(INDEX(pcOrder, \"y\"), cDay, \"/\"))) NO-ERROR.\n",
    "  RETURN dDay.\n",
    "END FUNCTION.\n",
    "FUNCTION hasZone RETURNS LOGICAL (INPUT pcText AS CHARACTER):\n",
    "  DEFINE VARIABLE cTime AS CHARACTER NO-UNDO.\n",
    "  cTime = REPLACE(pcText, \"T\", \" \").\n",
    "  cTime = SUBSTRING(cTime, LENGTH(ENTRY(1, cTime, \" \")) + 1).\n",
    "  RETURN INDEX(cTime, \"-\") > 0 OR INDEX(cTime, \"+\") > 0 OR INDEX(cTime, \"Z\") > 0.\n",
    "END FUNCTION.\n"
);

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
        let dates = text_form(self.from, self.to) == Some(TextForm::Dates);
        // A blank after eight digits makes DATE read six of them.
        let (clean, value) = if dates {
            let clean = format!("cText = TRIM(REPLACE({read}, CHR(9), \" \")).\n");
            (clean, "cText".to_string())
        } else {
            (String::new(), read.clone())
        };
        let call = if function.is_empty() {
            value.clone()
        } else {
            format!("{function}({value})")
        };
        let present = if self.from.data_type == SchemaType::Character {
            format!("{read} <> ? AND TRIM({read}) <> \"\"")
        } else {
            format!("{read} <> ?")
        };
        let label = string(&format!("{table}.{source}"));
        let mut out = format!(
            "{clean}vNew = ?.\nASSIGN vNew = {call} NO-ERROR.\nIF (ERROR-STATUS:ERROR OR vNew = ?) AND {present} THEN DO:\n  MESSAGE \"Does not convert:\" {label} STRING({read}) \"in the row\" STRING(rRow).\n  RETURN ERROR \"A value does not convert.\".\nEND.\n"
        );
        if let Some(fits) = self.fits(&value) {
            out.push_str(&format!(
                "IF vNew <> ? AND NOT ({fits}) THEN DO:\n  MESSAGE \"Does not fit:\" {label} STRING({read}) \"in the row\" STRING(rRow).\n  RETURN ERROR \"A value does not fit.\".\nEND.\n"
            ));
        }
        if self.to.mandatory {
            if let Some(value) = fill_value(self.to) {
                out.push_str(&format!("IF vNew = ? THEN\n  vNew = {value}.\n"));
            }
        }
        out
    }

    /// A logical expression that says whether the text `read` has no more than
    /// the new type keeps, for the conversions that ABL does with no error: a
    /// fraction that an integer rounds, places beyond the field, a group of
    /// digits that is not a group of thousands, a time that a date drops, a zone that a datetime
    /// drops, a day that is not the one that the text says.
    fn fits(&self, read: &str) -> Option<String> {
        match (text_form(self.from, self.to), &self.to.data_type) {
            (Some(TextForm::Numbers), SchemaType::Decimal) => Some(format!(
                "placesOf({read}, SESSION:NUMERIC-DECIMAL-POINT) <= iPlaces AND groupsOk({read}, SESSION:NUMERIC-SEPARATOR, SESSION:NUMERIC-DECIMAL-POINT)"
            )),
            (Some(TextForm::Numbers), _) => Some(format!(
                "placesOf({read}, SESSION:NUMERIC-DECIMAL-POINT) = 0 AND groupsOk({read}, SESSION:NUMERIC-SEPARATOR, SESSION:NUMERIC-DECIMAL-POINT)"
            )),
            (Some(TextForm::Dates), SchemaType::Date) => Some(format!(
                "NUM-ENTRIES({read}, \" \") = 1 AND INDEX({read}, \"T\") = 0 AND dayOf({read}, cDateFormat) = vNew"
            )),
            (Some(TextForm::Dates), SchemaType::Datetime) => Some(format!(
                "NOT hasZone({read}) AND dayOf({read}, cDateFormat) = DATE(vNew)"
            )),
            (Some(TextForm::Dates), _) => Some(format!("dayOf({read}, cDateFormat) = DATE(vNew)")),
            _ => None,
        }
    }

    /// The definitions that the statements of the copy use.
    fn declare(&self, variable: &str) -> String {
        let mut out = format!("DEFINE VARIABLE vNew AS {variable} NO-UNDO.\n");
        if self.to.data_type == SchemaType::Decimal {
            let temp = self.temp;
            out.push_str("DEFINE VARIABLE iPlaces AS INTEGER NO-UNDO.\n");
            out.push_str(&format!(
                "iPlaces = BUFFER bRead:BUFFER-FIELD({}):DECIMALS.\n",
                string(temp.text())
            ));
        }
        match text_form(self.from, self.to) {
            Some(TextForm::Numbers) => out.push_str(NUMBER_FUNCTIONS),
            Some(TextForm::Dates) => {
                out.push_str("DEFINE VARIABLE cText AS CHARACTER NO-UNDO.\n");
                out.push_str(DATE_FUNCTIONS);
            }
            None => {}
        }
        out.push('\n');
        out
    }

    /// A logical expression that says whether `vNew` is what the new field holds.
    fn same(&self, buffer: &str, at: &str) -> String {
        let held = format!("{buffer}.{}{at}", self.temp);
        match self.to.data_type {
            SchemaType::Character => format!("COMPARE(vNew, \"EQ\", {held}, \"RAW\")"),
            SchemaType::Decimal => format!("ROUND(vNew, iPlaces) = {held}"),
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
        declare: copy.declare(variable),
        skip: copy.skip(function, &elements),
        body: copy.body(function, &elements),
    }))
}

/// The name of the type of `field`, with its extent.
pub(crate) fn shape(field: &Field) -> String {
    describe(field)
}
