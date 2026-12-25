use oxabl_schema::{Field, SchemaType};

use crate::convert::conversion;

/// Rows in one transaction of a script that writes.
const BATCH_ROWS: u32 = 100;
/// Rows between two progress lines of a script that reads.
const PROGRESS_ROWS: u32 = 10_000;
/// The most problems that a check lists one by one.
const LISTED_MAX: u32 = 1_000;

/// An ABL string literal.
pub(crate) fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '~' => out.push_str("~~"),
            '"' => out.push_str("~\""),
            '\\' => out.push_str("~\\"),
            '{' => out.push_str("~{"),
            '\n' => out.push_str("~n"),
            '\r' => out.push_str("~r"),
            '\t' => out.push_str("~t"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// The value that a script writes in place of the unknown value: the
/// initial value of the field, or a plain value of its type.
pub(crate) fn fill_value(field: &Field) -> Option<String> {
    let initial = (field.initial.as_deref()).filter(|_| !field.initial_is_unknown());
    let Some(initial) = initial else {
        return plain_value(&field.data_type).map(str::to_string);
    };
    let word = initial.to_ascii_lowercase();
    Some(match &field.data_type {
        SchemaType::Character => string(initial),
        SchemaType::Date if word == "today" => "TODAY".to_string(),
        SchemaType::Datetime | SchemaType::DatetimeTz if word == "now" => "NOW".to_string(),
        SchemaType::Logical => match &field.format {
            Some(format) => format!("LOGICAL({}, {})", string(initial), string(format)),
            None => format!("LOGICAL({})", string(initial)),
        },
        data_type => {
            let function = conversion(&SchemaType::Character, data_type)?;
            format!("{function}({})", string(initial))
        }
    })
}

fn plain_value(data_type: &SchemaType) -> Option<&'static str> {
    Some(match data_type {
        SchemaType::Character => "\"\"",
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => "0",
        SchemaType::Logical => "NO",
        SchemaType::Date => "TODAY",
        SchemaType::Datetime | SchemaType::DatetimeTz => "NOW",
        _ => return None,
    })
}

/// A program that changes the rows of `table` in small transactions, with
/// the schema triggers of the table off.
pub(crate) struct Batch<'s> {
    pub purpose: &'s str,
    pub table: &'s str,
    /// A `WHERE` condition on `bRead`.
    pub filter: Option<String>,
    /// Statements on `bWrite`, which holds an `EXCLUSIVE-LOCK`.
    pub body: String,
}

pub(crate) fn batch(batch: &Batch<'_>) -> String {
    let filter = (batch.filter.as_deref()).map_or(String::new(), |f| format!(" WHERE {f}"));
    let mut out = String::with_capacity(2048);
    out.push_str(&head(batch.purpose, "Safe to run again."));
    out.push_str("DEFINE TEMP-TABLE ttBatch NO-UNDO\n  FIELD rRow AS ROWID.\n\n");
    for name in ["iSeen", "iDone", "iFailed"] {
        put(
            &mut out,
            &format!("DEFINE VARIABLE {name} AS INT64 NO-UNDO."),
        );
    }
    out.push_str("DEFINE VARIABLE iElement AS INTEGER NO-UNDO.\n\n");
    put(
        &mut out,
        &format!("DEFINE BUFFER bRead FOR {}.", batch.table),
    );
    put(
        &mut out,
        &format!("DEFINE BUFFER bWrite FOR {}.\n", batch.table),
    );
    put(
        &mut out,
        &format!("DISABLE TRIGGERS FOR LOAD OF {}.\n", batch.table),
    );
    put(&mut out, &format!("FOR EACH bRead NO-LOCK{filter}:"));
    out.push_str("  CREATE ttBatch.\n  ttBatch.rRow = ROWID(bRead).\n  iSeen = iSeen + 1.\n");
    put(
        &mut out,
        &format!("  IF iSeen MODULO {BATCH_ROWS} = 0 THEN\n    RUN writeBatch."),
    );
    out.push_str("END.\nRUN writeBatch.\n");
    out.push_str("MESSAGE \"Done:\" iDone \"rows,\" iFailed \"values not converted.\".\n");
    out.push_str(TAIL);
    out.push('\n');
    out.push_str("PROCEDURE writeBatch:\n  DO TRANSACTION:\n    FOR EACH ttBatch:\n");
    out.push_str("      FIND bWrite WHERE ROWID(bWrite) = ttBatch.rRow EXCLUSIVE-LOCK NO-ERROR.\n");
    out.push_str("      IF NOT AVAILABLE bWrite THEN\n        NEXT.\n");
    out.push_str(&batch.body);
    out.push_str("      iDone = iDone + 1.\n    END.\n  END.\n");
    out.push_str("  EMPTY TEMP-TABLE ttBatch.\n  MESSAGE \"Rows done:\" iDone.\nEND PROCEDURE.\n");
    out
}

/// The start of a script: its purpose, and the formats that it reads and
/// writes numbers and dates in, whatever the session uses.
fn head(purpose: &str, note: &str) -> String {
    let purpose = purpose.replace("*/", "* /");
    format!(
        "/* {purpose} {note} */\nBLOCK-LEVEL ON ERROR UNDO, THROW.\n\n{}",
        concat!(
            "DEFINE VARIABLE cSeparator AS CHARACTER NO-UNDO.\n",
            "DEFINE VARIABLE cPoint AS CHARACTER NO-UNDO.\n",
            "DEFINE VARIABLE cDates AS CHARACTER NO-UNDO.\n",
            "ASSIGN cSeparator = SESSION:NUMERIC-SEPARATOR cPoint = SESSION:NUMERIC-DECIMAL-POINT\n",
            "       cDates = SESSION:DATE-FORMAT.\n",
            "SESSION:NUMERIC-FORMAT = \"AMERICAN\".\n",
            "SESSION:DATE-FORMAT = \"mdy\".\n\n",
        )
    )
}

/// Gives the session its formats back.
const TAIL: &str =
    "SESSION:SET-NUMERIC-FORMAT(cSeparator, cPoint).\nSESSION:DATE-FORMAT = cDates.\n";

/// A program that reads every row of `table` and counts the rows for which
/// `test` (a logical expression on `table`) is true.
pub(crate) struct Scan<'s> {
    pub purpose: &'s str,
    pub table: &'s str,
    /// `BY` phrases, with their leading space.
    pub order: String,
    /// Statements that run first for each row, such as `NEXT`.
    pub prepare: String,
    pub test: String,
    /// What a listed row shows.
    pub show: String,
    pub found: &'s str,
    /// The words after the count of rows found, such as `duplicates.`.
    pub total: &'s str,
}

pub(crate) fn scan(scan: &Scan<'_>) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(&head(scan.purpose, "Changes nothing."));
    for name in ["iRows", "iFound"] {
        put(
            &mut out,
            &format!("DEFINE VARIABLE {name} AS INT64 NO-UNDO."),
        );
    }
    out.push_str("DEFINE VARIABLE iElement AS INTEGER NO-UNDO.\n");
    out.push_str("DEFINE VARIABLE cText AS CHARACTER NO-UNDO.\n");
    out.push_str("DEFINE VARIABLE cKey AS CHARACTER NO-UNDO.\n");
    out.push_str("DEFINE VARIABLE cLast AS CHARACTER NO-UNDO INITIAL ?.\n\n");
    put(
        &mut out,
        &format!("FOR EACH {} NO-LOCK{}:", scan.table, scan.order),
    );
    out.push_str("  iRows = iRows + 1.\n");
    put(
        &mut out,
        &format!("  IF iRows MODULO {PROGRESS_ROWS} = 0 THEN\n    MESSAGE \"Rows read:\" iRows."),
    );
    out.push_str(&scan.prepare);
    put(
        &mut out,
        &format!("  IF {} THEN DO:\n    iFound = iFound + 1.", scan.test),
    );
    put(&mut out, &format!("    IF iFound <= {LISTED_MAX} THEN"));
    put(
        &mut out,
        &format!("      MESSAGE {} {}.", string(scan.found), scan.show),
    );
    out.push_str("  END.\n");
    out.push_str("END.\n");
    put(
        &mut out,
        &format!(
            "MESSAGE \"Done:\" iRows \"rows read,\" iFound {}.",
            string(scan.total)
        ),
    );
    out.push_str(TAIL);
    out
}

/// A program that writes rows to a file with `EXPORT`.
pub(crate) fn export(purpose: &str, table: &str, file: &str, values: &str) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str(&head(purpose, "Optional."));
    out.push_str("DEFINE VARIABLE iRows AS INT64 NO-UNDO.\nDEFINE STREAM sOut.\n\n");
    put(
        &mut out,
        &format!("OUTPUT STREAM sOut TO VALUE({}).", string(file)),
    );
    put(&mut out, &format!("FOR EACH {table} NO-LOCK:"));
    put(&mut out, &format!("  EXPORT STREAM sOut {values}."));
    out.push_str("  iRows = iRows + 1.\n");
    put(
        &mut out,
        &format!(
            "  IF iRows MODULO {PROGRESS_ROWS} = 0 THEN\n    MESSAGE \"Rows written:\" iRows."
        ),
    );
    out.push_str("END.\nOUTPUT STREAM sOut CLOSE.\n");
    put(
        &mut out,
        &format!(
            "MESSAGE \"Done:\" iRows \"rows written to\" {}.",
            string(file)
        ),
    );
    out.push_str(TAIL);
    out
}

fn put(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}
