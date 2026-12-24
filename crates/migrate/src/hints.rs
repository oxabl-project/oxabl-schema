use oxabl_schema::{MAX_HINT_LINES, NameHint, RenameHints};
use oxabl_schema_api::{ObjectKind, RenameHint};

pub(crate) fn rename_hints(renames: &[RenameHint]) -> RenameHints {
    let mut hints = RenameHints::default();
    for (at, rename) in renames.iter().take(MAX_HINT_LINES).enumerate() {
        let hint = NameHint {
            line: u32::try_from(at + 1).unwrap_or(u32::MAX),
            table: rename.object.table.clone(),
            old: rename.object.name.clone(),
            new: rename.new_name.clone(),
        };
        match rename.object.kind {
            ObjectKind::Table => hints.tables.push(hint),
            ObjectKind::Field => hints.fields.push(hint),
            ObjectKind::Index => hints.indexes.push(hint),
            ObjectKind::Sequence => hints.sequences.push(hint),
        }
    }
    hints
}

pub(crate) fn member_hint(table: &str, old: &str, new: &str) -> NameHint {
    NameHint {
        line: 0,
        table: Some(table.to_string()),
        old: old.to_string(),
        new: new.to_string(),
    }
}
