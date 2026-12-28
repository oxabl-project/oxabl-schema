use oxabl_schema_api::{Finding, FindingLevel, ObjectKind, ObjectName};

use FindingLevel::{Hint, Problem, Warning};

/// One check: a stable code, how serious it is and what to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub code: &'static str,
    pub level: FindingLevel,
    pub title: &'static str,
    pub advice: &'static str,
    /// Whether the rule reads measurements of the database.
    pub measured: bool,
}

const fn schema(
    code: &'static str,
    level: FindingLevel,
    title: &'static str,
    advice: &'static str,
) -> Rule {
    Rule {
        code,
        level,
        title,
        advice,
        measured: false,
    }
}

const fn measured(
    code: &'static str,
    level: FindingLevel,
    title: &'static str,
    advice: &'static str,
) -> Rule {
    Rule {
        code,
        level,
        title,
        advice,
        measured: true,
    }
}

pub(crate) const AR001: Rule = schema(
    "AR001",
    Warning,
    "Object is in the Schema Area",
    "Move it to an area of its own.",
);
pub(crate) const AR002: Rule = schema(
    "AR002",
    Hint,
    "Table and indexes share an area",
    "Keep the indexes in an area of their own.",
);
pub(crate) const AR003: Rule = schema(
    "AR003",
    Hint,
    "Large object shares the table area",
    "Give large objects an area of their own.",
);

pub(crate) const IX001: Rule = schema(
    "IX001",
    Warning,
    "Index repeats another index",
    "Drop it to save space and speed up writes.",
);
pub(crate) const IX002: Rule = schema(
    "IX002",
    Warning,
    "Table has many indexes",
    "Drop the indexes that no query needs.",
);
pub(crate) const IX003: Rule = schema(
    "IX003",
    Hint,
    "Index starts with a yes/no field",
    "Two values split the rows poorly. Start with a more selective field.",
);
pub(crate) const IX004: Rule = schema(
    "IX004",
    Warning,
    "Table has no unique index",
    "Add a unique key so each record can be found.",
);
pub(crate) const IX005: Rule = schema(
    "IX005",
    Hint,
    "Primary index is not unique",
    "A unique primary index makes lookups exact.",
);
pub(crate) const IX006: Rule = schema(
    "IX006",
    Warning,
    "Table has no index of its own",
    "Reads scan the whole table. Add an index on the key fields.",
);
pub(crate) const IX007: Rule = schema(
    "IX007",
    Hint,
    "Index is inactive",
    "It is not kept up to date. Rebuild it or drop it.",
);
pub(crate) const IX008: Rule = schema(
    "IX008",
    Problem,
    "Primary index is inactive",
    "Queries lose their default path. Activate it or pick another primary index.",
);
pub(crate) const IX009: Rule = schema(
    "IX009",
    Problem,
    "Index has too many fields",
    "Split it, as an index holds at most 16 fields.",
);
pub(crate) const IX010: Rule = schema(
    "IX010",
    Warning,
    "Index entry may be too long",
    "Shorten the fields or their widths, as entries near 2,000 bytes fail.",
);

pub(crate) const FD001: Rule = schema(
    "FD001",
    Problem,
    "Table has too many fields",
    "Split it, as a table holds at most 1,000 fields.",
);
pub(crate) const FD002: Rule = schema(
    "FD002",
    Hint,
    "Table has too many fields for SQL",
    "SQL reads at most 500 fields of a table.",
);
pub(crate) const FD003: Rule = schema(
    "FD003",
    Problem,
    "Mandatory field starts unknown",
    "New records fail until a value is set. Give the field an initial value.",
);
pub(crate) const FD004: Rule = schema(
    "FD004",
    Hint,
    "Trigger has no checksum",
    "Compile the trigger program again.",
);
pub(crate) const FD005: Rule = schema(
    "FD005",
    Hint,
    "Text field has no useful width",
    "Set a format that fits the data.",
);
pub(crate) const FD006: Rule = schema(
    "FD006",
    Warning,
    "Maximum width is below the format",
    "Raise the maximum width to fit the format.",
);
pub(crate) const FD007: Rule = schema(
    "FD007",
    Hint,
    "Fields have no label",
    "Labels name fields in screens and reports.",
);
pub(crate) const FD008: Rule = schema(
    "FD008",
    Hint,
    "Fields have no description",
    "Descriptions help the next person who reads the schema.",
);
pub(crate) const FD009: Rule = schema(
    "FD009",
    Hint,
    "Tables have no description",
    "Descriptions help the next person who reads the schema.",
);
pub(crate) const FD010: Rule = schema(
    "FD010",
    Hint,
    "Tables have no dump name",
    "Dump names keep data files predictable.",
);
pub(crate) const FD011: Rule = schema(
    "FD011",
    Problem,
    "Dump name is used twice",
    "Give each table its own.",
);
pub(crate) const FD012: Rule = schema(
    "FD012",
    Hint,
    "Dates or numbers may be kept as text",
    "Check the types, as typed fields sort and compare correctly.",
);
pub(crate) const FD013: Rule = schema(
    "FD013",
    Hint,
    "Text may need a word index",
    "Word searches on these fields read every record.",
);
pub(crate) const FD014: Rule = schema(
    "FD014",
    Warning,
    "Field has the settings of a large object",
    "Remove them: LOB-BYTES sets the width of the field, and a database drops the others.",
);

pub(crate) const NM001: Rule = schema(
    "NM001",
    Problem,
    "OpenEdge refuses this name",
    "Rename it, as the Data Dictionary does not load an ABL reserved word as a name.",
);
pub(crate) const NM002: Rule = schema(
    "NM002",
    Hint,
    "Names have hyphens",
    "SQL reads hyphens as underscores, so two names can collide.",
);
pub(crate) const NM003: Rule = schema(
    "NM003",
    Warning,
    "Name is longer than 32 characters",
    "Shorten it, as the dictionary and SQL refuse it.",
);
pub(crate) const NM004: Rule = schema(
    "NM004",
    Hint,
    "Field name starts another field name",
    "Abbreviated names in code may pick the wrong field.",
);

pub(crate) const SQ001: Rule = schema(
    "SQ001",
    Warning,
    "Integer key may run out",
    "Make the field INT64, as its sequence has no 32-bit limit.",
);

pub(crate) const SC001: Rule = schema(
    "SC001",
    Hint,
    "Field may hold a secret",
    "Check that it is hashed or encrypted.",
);
pub(crate) const SC002: Rule = schema(
    "SC002",
    Hint,
    "Table is frozen",
    "The dictionary blocks changes to it. Unfreeze it before a migration.",
);

pub(crate) const US001: Rule = measured(
    "US001",
    Hint,
    "Index has no reads",
    "Check for month-end jobs before you drop it.",
);
pub(crate) const US002: Rule = measured(
    "US002",
    Hint,
    "Table takes most reads",
    "Check its queries and consider caching its rows.",
);
pub(crate) const US003: Rule = measured(
    "US003",
    Hint,
    "Table is read far more than written",
    "Consider caching its rows.",
);
pub(crate) const US004: Rule = measured(
    "US004",
    Hint,
    "Reads may scan the table",
    "Check the queries for a missing index.",
);
pub(crate) const US005: Rule = measured(
    "US005",
    Warning,
    "Index blocks split often",
    "Rebuild the index or review its area.",
);
pub(crate) const US006: Rule = measured(
    "US006",
    Warning,
    "Buffer hit ratio is low",
    "Raise the buffer pool or look for table scans.",
);
pub(crate) const US007: Rule = measured(
    "US007",
    Warning,
    "Area is nearly full",
    "Add extents before it fills.",
);
pub(crate) const US008: Rule = measured(
    "US008",
    Hint,
    "Records per block is too high",
    "Blocks hold far fewer records than the area allows.",
);
pub(crate) const US009: Rule = measured(
    "US009",
    Hint,
    "Records per block is too low",
    "Blocks fill with record slots before they fill with data.",
);
pub(crate) const US010: Rule = measured(
    "US010",
    Hint,
    "Area is Type I",
    "Type II areas keep the blocks of one table together.",
);
pub(crate) const US011: Rule = measured(
    "US011",
    Warning,
    "Sequence is near its limit",
    "Raise the limit or make the key INT64.",
);
pub(crate) const US012: Rule = measured(
    "US012",
    Warning,
    "Transactions run long",
    "They hold locks and the before-image file.",
);
pub(crate) const US013: Rule = measured(
    "US013",
    Warning,
    "Record lock waits are high",
    "Shorten transactions or lock fewer records.",
);
pub(crate) const US014: Rule = measured(
    "US014",
    Hint,
    "Sessions wait on locks",
    "Find the session that holds the record.",
);
pub(crate) const US015: Rule = measured(
    "US015",
    Warning,
    "Tables are outside the statistics range",
    "The server counts reads of the tables it covers only.",
);
pub(crate) const US016: Rule = measured(
    "US016",
    Warning,
    "Indexes are outside the statistics range",
    "The server counts reads of the indexes it covers only.",
);

/// Every rule, in the order of codes.
pub const RULES: &[Rule] = &[
    AR001, AR002, AR003, FD001, FD002, FD003, FD004, FD005, FD006, FD007, FD008, FD009, FD010,
    FD011, FD012, FD013, FD014, IX001, IX002, IX003, IX004, IX005, IX006, IX007, IX008, IX009,
    IX010, NM001, NM002, NM003, NM004, SC001, SC002, SQ001, US001, US002, US003, US004, US005,
    US006, US007, US008, US009, US010, US011, US012, US013, US014, US015, US016,
];

impl Rule {
    /// A finding of this rule. `note` is a sentence about this case.
    pub(crate) fn finding(&self, object: Option<ObjectName>, note: Option<String>) -> Finding {
        let advice = match note {
            Some(note) => format!("{note} {}", self.advice),
            None => self.advice.to_string(),
        };
        Finding {
            code: self.code.to_string(),
            level: self.level,
            object,
            title: self.title.to_string(),
            advice,
            measured: self.measured,
            fix: Vec::new(),
        }
    }
}

pub(crate) fn table_object(table: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Table,
        table: None,
        name: table.to_string(),
    }
}

pub(crate) fn field_object(table: &str, field: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some(table.to_string()),
        name: field.to_string(),
    }
}

pub(crate) fn index_object(table: &str, index: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Index,
        table: Some(table.to_string()),
        name: index.to_string(),
    }
}

pub(crate) fn sequence_object(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Sequence,
        table: None,
        name: name.to_string(),
    }
}
