use oxabl_schema::{Field, Index, SchemaType, Sequence, Table, Trigger};
use oxabl_schema_api::{
    ChangeKind, FieldView, IndexFieldView, IndexView, SequenceView, TableSummary, TableView,
    TriggerView,
};

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[must_use]
pub fn table_summary(table: &Table, changed: Option<ChangeKind>, findings: u32) -> TableSummary {
    TableSummary {
        name: table.display_name.clone(),
        label: table.label.clone(),
        description: table.description.clone(),
        area: table.area.clone(),
        field_count: count(table.fields.len()),
        index_count: count(table.indexes.len()),
        changed,
        finding_count: findings,
    }
}

#[must_use]
pub fn table_view(table: &Table, df: &str) -> TableView {
    TableView {
        name: table.display_name.clone(),
        label: table.label.clone(),
        description: table.description.clone(),
        area: table.area.clone(),
        dump_name: table.dump_name.clone(),
        validation: table.valexp.clone(),
        validation_message: table.valmsg.clone(),
        frozen: table.frozen,
        hidden: table.hidden,
        fields: table.fields.iter().map(|f| field_view(table, f)).collect(),
        indexes: table.indexes.iter().map(index_view).collect(),
        triggers: table.triggers.iter().map(trigger_view).collect(),
        df: df.to_string(),
    }
}

#[must_use]
pub fn sequence_view(sequence: &Sequence, changed: Option<ChangeKind>) -> SequenceView {
    SequenceView {
        name: sequence.display_name.clone(),
        initial: sequence.initial,
        increment: sequence.increment,
        minimum: sequence.min_val,
        maximum: sequence.max_val,
        cycles: sequence.cycle_on_limit,
        changed,
    }
}

fn field_view(table: &Table, field: &Field) -> FieldView {
    let indexes = table
        .indexes
        .iter()
        .filter(|index| index.fields.iter().any(|part| part.name == field.name))
        .map(|index| index.display_name.clone())
        .collect();
    FieldView {
        name: field.display_name.clone(),
        data_type: type_text(&field.data_type).to_string(),
        extent: field.extent,
        mandatory: field.mandatory,
        case_sensitive: field.case_sensitive,
        format: field.format.clone(),
        label: field.label.clone(),
        column_label: field.column_label.clone(),
        initial: field.initial.clone(),
        description: field.description.clone(),
        help: field.help.clone(),
        validation: field.valexp.clone(),
        validation_message: field.valmsg.clone(),
        decimals: field.decimals,
        order: field.order,
        position: field.position,
        max_width: field.max_width,
        triggers: field.triggers().iter().map(trigger_view).collect(),
        indexes,
    }
}

fn index_view(index: &Index) -> IndexView {
    IndexView {
        name: index.display_name.clone(),
        primary: index.primary,
        unique: index.unique,
        word: index.word,
        inactive: index.inactive,
        area: index.area.clone(),
        description: index.description.clone(),
        fields: index
            .fields
            .iter()
            .map(|part| IndexFieldView {
                name: part.display_name.clone(),
                ascending: part.ascending,
                abbreviated: part.abbreviated,
            })
            .collect(),
    }
}

fn trigger_view(trigger: &Trigger) -> TriggerView {
    TriggerView {
        event: trigger.event.clone(),
        procedure: trigger.procedure.clone(),
        overridable: trigger.overridable,
        crc: trigger.crc.clone(),
    }
}

/// The type word of an `AS` clause.
#[must_use]
pub fn type_text(data_type: &SchemaType) -> &str {
    match data_type {
        SchemaType::Integer => "integer",
        SchemaType::Int64 => "int64",
        SchemaType::Decimal => "decimal",
        SchemaType::Character => "character",
        SchemaType::Longchar => "longchar",
        SchemaType::Logical => "logical",
        SchemaType::Date => "date",
        SchemaType::Datetime => "datetime",
        SchemaType::DatetimeTz => "datetime-tz",
        SchemaType::Handle => "handle",
        SchemaType::Raw => "raw",
        SchemaType::Recid => "recid",
        SchemaType::Rowid => "rowid",
        SchemaType::Blob => "blob",
        SchemaType::Clob => "clob",
        SchemaType::Unknown(word) => word.as_ref(),
        SchemaType::Error => "unknown",
    }
}
