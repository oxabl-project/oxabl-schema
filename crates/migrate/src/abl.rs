use oxabl_schema::{Field, SchemaType};

use crate::convert::conversion;
use crate::names::Name;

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

/// The formats that a script reads text in, named at its top so that a
/// person can change them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextForm {
    Numbers,
    Dates,
}

/// A program that changes the rows of `table` in small transactions, with
/// the schema triggers of the table off.
pub(crate) struct Batch<'s> {
    pub purpose: &'s str,
    pub table: Name<'s>,
    pub text: Option<TextForm>,
    /// A `WHERE` condition on `bRead`.
    pub filter: Option<String>,
    /// Functions and variables that `skip` and `body` use.
    pub declare: String,
    /// Statements on `bRead` that run `NEXT` for a row that stays as it is.
    pub skip: String,
    /// Statements on `bWrite`, which holds an `EXCLUSIVE-LOCK`.
    pub body: String,
}

pub(crate) fn batch(batch: &Batch<'_>) -> String {
    let filter = (batch.filter.as_deref()).map_or(String::new(), |f| format!(" WHERE {f}"));
    let table = batch.table;
    let mut out = String::with_capacity(4096);
    out.push_str(&head(batch.purpose, "Safe to run again.", batch.text));
    out.push_str("DEFINE TEMP-TABLE ttBatch NO-UNDO\n  FIELD rRow AS ROWID.\n\n");
    for name in ["iSeen", "iFound", "iDone"] {
        put(
            &mut out,
            &format!("DEFINE VARIABLE {name} AS INT64 NO-UNDO."),
        );
    }
    out.push_str("DEFINE VARIABLE iElement AS INTEGER NO-UNDO.\n");
    out.push_str("DEFINE VARIABLE lChange AS LOGICAL NO-UNDO.\n");
    out.push_str("DEFINE VARIABLE rRow AS ROWID NO-UNDO.\n\n");
    put(&mut out, &format!("DEFINE BUFFER bRead FOR {table}."));
    put(&mut out, &format!("DEFINE BUFFER bWrite FOR {table}.\n"));
    put(&mut out, &format!("DISABLE TRIGGERS FOR DUMP OF {table}."));
    put(
        &mut out,
        &format!("DISABLE TRIGGERS FOR LOAD OF {table}.\n"),
    );
    out.push_str(&batch.declare);
    put(&mut out, &format!("FOR EACH bRead NO-LOCK{filter}:"));
    out.push_str("  iSeen = iSeen + 1.\n");
    put(
        &mut out,
        &format!("  IF iSeen MODULO {PROGRESS_ROWS} = 0 THEN\n    MESSAGE \"Rows read:\" iSeen."),
    );
    out.push_str("  rRow = ROWID(bRead).\n");
    out.push_str(&batch.skip);
    out.push_str("  CREATE ttBatch.\n  ttBatch.rRow = rRow.\n  iFound = iFound + 1.\n");
    put(
        &mut out,
        &format!("  IF iFound MODULO {BATCH_ROWS} = 0 THEN\n    RUN writeBatch."),
    );
    out.push_str("END.\nRUN writeBatch.\n");
    out.push_str("MESSAGE \"Done:\" iSeen \"rows read,\" iDone \"rows written.\".\n");
    out.push_str(TAIL);
    out.push('\n');
    out.push_str("PROCEDURE writeBatch:\n  DO TRANSACTION:\n    FOR EACH ttBatch:\n");
    out.push_str("      rRow = ttBatch.rRow.\n");
    out.push_str("      FIND bWrite WHERE ROWID(bWrite) = rRow EXCLUSIVE-LOCK NO-ERROR.\n");
    out.push_str("      IF NOT AVAILABLE bWrite THEN\n        NEXT.\n");
    out.push_str(&batch.body);
    out.push_str("      iDone = iDone + 1.\n    END.\n  END.\n");
    out.push_str("  EMPTY TEMP-TABLE ttBatch.\nEND PROCEDURE.\n");
    out
}

/// The start of a script: its purpose, and the formats that it reads and
/// writes numbers and dates in, whatever the session uses.
fn head(purpose: &str, note: &str, text: Option<TextForm>) -> String {
    let purpose = purpose.replace("*/", "* /");
    let mut out = format!("/* {purpose} {note} */\nBLOCK-LEVEL ON ERROR UNDO, THROW.\n\n");
    let (mut numbers, mut dates) = ("\"AMERICAN\"", "\"mdy\"");
    match text {
        Some(TextForm::Numbers) => {
            numbers = "cNumberFormat";
            out.push_str("/* It reads numbers such as 1,234.5. Use EUROPEAN for 1.234,5. */\n");
            out.push_str(
                "DEFINE VARIABLE cNumberFormat AS CHARACTER NO-UNDO INITIAL \"AMERICAN\".\n\n",
            );
        }
        Some(TextForm::Dates) => {
            dates = "cDateFormat";
            out.push_str("/* It reads dates as month, day, year. Use dmy or ymd for others. */\n");
            out.push_str("DEFINE VARIABLE cDateFormat AS CHARACTER NO-UNDO INITIAL \"mdy\".\n\n");
        }
        None => {}
    }
    out.push_str(concat!(
        "DEFINE VARIABLE cSeparator AS CHARACTER NO-UNDO.\n",
        "DEFINE VARIABLE cPoint AS CHARACTER NO-UNDO.\n",
        "DEFINE VARIABLE cDates AS CHARACTER NO-UNDO.\n",
        "ASSIGN cSeparator = SESSION:NUMERIC-SEPARATOR cPoint = SESSION:NUMERIC-DECIMAL-POINT\n",
        "       cDates = SESSION:DATE-FORMAT.\n",
    ));
    out.push_str(&format!(
        "SESSION:NUMERIC-FORMAT = {numbers}.\nSESSION:DATE-FORMAT = {dates}.\n\n"
    ));
    out
}

/// Gives the session its formats back, also after an error.
const TAIL: &str = concat!(
    "FINALLY:\n",
    "  SESSION:SET-NUMERIC-FORMAT(cSeparator, cPoint).\n",
    "  SESSION:DATE-FORMAT = cDates.\n",
    "END FINALLY.\n"
);

/// A program that reads every row of `table`, lists the rows for which
/// `test` (a logical expression on `table`) is true, and fails when there is one.
pub(crate) struct Scan<'s> {
    pub purpose: &'s str,
    pub table: Name<'s>,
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
    out.push_str(&head(scan.purpose, "Changes nothing.", None));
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
        &format!("DISABLE TRIGGERS FOR DUMP OF {}.\n", scan.table),
    );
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
    out.push_str("IF iFound > 0 THEN RETURN ERROR.\n");
    out.push_str(TAIL);
    out
}

/// A program that writes rows to a file with `EXPORT`. It writes beside the file and puts the
/// new file in its place when it ends, so that a run that stops leaves the file of the run before.
pub(crate) fn export(purpose: &str, table: Name<'_>, file: &str, values: &str) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str(&head(purpose, "Optional. Safe to run again.", None));
    out.push_str("DEFINE VARIABLE iRows AS INT64 NO-UNDO.\nDEFINE STREAM sOut.\n");
    out.push_str("DEFINE VARIABLE cFile AS CHARACTER NO-UNDO.\n\n");
    put(&mut out, &format!("cFile = {}.", string(file)));
    put(
        &mut out,
        &format!("DISABLE TRIGGERS FOR DUMP OF {table}.\n"),
    );
    put(&mut out, "OUTPUT STREAM sOut TO VALUE(cFile + \".new\").");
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
    out.push_str(concat!(
        "OS-RENAME VALUE(cFile + \".new\") VALUE(cFile).\n",
        "IF OS-ERROR <> 0 THEN DO:\n",
        "  OS-DELETE VALUE(cFile).\n",
        "  OS-RENAME VALUE(cFile + \".new\") VALUE(cFile).\n",
        "END.\n",
        "IF OS-ERROR <> 0 THEN\n",
        "  RETURN ERROR \"The file \" + cFile + \" could not be replaced. The new one is in \" + cFile + \".new.\".\n",
    ));
    put(
        &mut out,
        "MESSAGE \"Done:\" iRows \"rows written to\" cFile.",
    );
    out.push_str(TAIL);
    out
}

fn put(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

/// The extent of `field`, or `None` for a scalar.
pub(crate) fn extent_of(field: &Field) -> Option<u32> {
    field.extent.filter(|extent| *extent > 0)
}

pub(crate) fn indented(text: &str, depth: usize) -> String {
    let pad = "  ".repeat(depth);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// Statements on `bWrite` that put the fill value of `field` in each unknown
/// value of the field `name`, at the depth of a statement of `writeBatch`.
pub(crate) fn fill_body(field: &Field, name: Name<'_>) -> String {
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
