use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Sequence,
    Table,
    Field,
    Index,
}

/// An object by name. `table` is set for a field and an index only.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectName {
    pub kind: ObjectKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaSummary {
    pub tables: Vec<TableSummary>,
    pub sequences: Vec<SequenceView>,
    pub field_count: u32,
    pub index_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSummary {
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub area: Option<String>,
    pub field_count: u32,
    pub index_count: u32,
    /// Whether the working copy differs from the current version.
    pub changed: Option<ChangeKind>,
    pub finding_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableView {
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub area: Option<String>,
    pub dump_name: Option<String>,
    pub validation: Option<String>,
    pub validation_message: Option<String>,
    pub frozen: bool,
    pub hidden: bool,
    pub fields: Vec<FieldView>,
    pub indexes: Vec<IndexView>,
    pub triggers: Vec<TriggerView>,
    /// The canonical `.df` text of the table.
    pub df: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldView {
    pub name: String,
    pub data_type: String,
    pub extent: Option<u32>,
    pub mandatory: bool,
    pub case_sensitive: bool,
    pub format: Option<String>,
    pub label: Option<String>,
    pub column_label: Option<String>,
    pub initial: Option<String>,
    pub description: Option<String>,
    pub help: Option<String>,
    pub validation: Option<String>,
    pub validation_message: Option<String>,
    pub decimals: Option<u32>,
    pub order: Option<u32>,
    pub position: Option<u32>,
    pub max_width: Option<u32>,
    pub triggers: Vec<TriggerView>,
    /// The indexes that hold the field.
    pub indexes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerView {
    pub event: String,
    pub procedure: Option<String>,
    pub overridable: bool,
    pub crc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexView {
    pub name: String,
    pub primary: bool,
    pub unique: bool,
    pub word: bool,
    pub inactive: bool,
    pub area: Option<String>,
    pub description: Option<String>,
    pub fields: Vec<IndexFieldView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexFieldView {
    pub name: String,
    pub ascending: bool,
    pub abbreviated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceView {
    pub name: String,
    pub initial: Option<i64>,
    pub increment: Option<i64>,
    pub minimum: Option<i64>,
    pub maximum: Option<i64>,
    pub cycles: bool,
    pub changed: Option<ChangeKind>,
}

/// A likely join of two tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relation {
    pub parent: String,
    pub child: String,
    pub fields: Vec<String>,
    /// From 0 to 1000.
    pub confidence: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    pub object: ObjectName,
    /// The text that matched: a name, a label or a description.
    pub text: String,
    /// Byte ranges of `text` that matched.
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Renamed,
    Changed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaChanges {
    /// Tables and sequences, each with the changes of its fields and indexes.
    pub objects: Vec<ObjectChange>,
    /// Rename hints that name an object that is not there.
    pub problems: Vec<String>,
    /// A removed and an added object that look the same, which a person may
    /// accept as a rename.
    #[serde(default)]
    pub likely_renames: Vec<RenameHint>,
    /// What a `.df` file of the comparison did not keep, as one sentence. A
    /// difference in it is not among the changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_kept: Option<String>,
    /// The changes that only a `.df` holds, such as `CATEGORY`: the database does not store
    /// them, so they are not among the changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_stored: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectChange {
    pub object: ObjectName,
    /// `None` when only a member of the object changed.
    pub kind: Option<ChangeKind>,
    pub old_name: Option<String>,
    pub attributes: Vec<AttributeChange>,
    pub members: Vec<ObjectChange>,
    pub old_df: Option<String>,
    pub new_df: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeChange {
    pub keyword: String,
    pub old: Option<String>,
    pub new: Option<String>,
    /// Whether the change is of storage only, such as `AREA`.
    pub physical: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameHint {
    pub object: ObjectName,
    pub new_name: String,
}

/// One `.df` attribute with a plain value, as a person writes it: `LABEL` with `Customer`,
/// `FORMAT` with `x(8)`, `ORDER` with `10`, `MANDATORY` with no value. The engine adds the quotes
/// that the attribute needs, and `?` alone is the unknown value of an `INITIAL`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeEdit {
    pub keyword: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum Edit {
    /// The `.df` text of one or more new objects.
    Add {
        df: String,
    },
    Remove {
        object: ObjectName,
    },
    Rename {
        object: ObjectName,
        new_name: String,
    },
    Set {
        object: ObjectName,
        attribute: AttributeEdit,
    },
    Unset {
        object: ObjectName,
        keyword: String,
    },
    /// Replaces a whole table or sequence by its `.df` text.
    Replace {
        object: ObjectName,
        df: String,
    },
    /// Changes the data type of a field in place, such as `int64`. Every other attribute stays
    /// when it fits the new type.
    SetType {
        object: ObjectName,
        data_type: String,
    },
}
