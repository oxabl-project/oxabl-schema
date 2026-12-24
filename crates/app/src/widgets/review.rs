//! The changes between two schemas as Markdown, to paste into a review.

use oxabl_schema_api::{ChangeKind, ObjectChange, ObjectKind, SchemaChanges};

/// The most characters of one value in the text. A longer one is cut.
const VALUE_CHARS_MAX: usize = 120;

fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Sequence => "sequence",
        ObjectKind::Table => "table",
        ObjectKind::Field => "field",
        ObjectKind::Index => "index",
    }
}

fn change_word(kind: Option<ChangeKind>) -> &'static str {
    match kind {
        Some(ChangeKind::Added) => "added",
        Some(ChangeKind::Removed) => "removed",
        Some(ChangeKind::Renamed) => "renamed",
        Some(ChangeKind::Changed) | None => "changed",
    }
}

/// A value as code, or _none_.
fn value(text: Option<&str>) -> String {
    let Some(text) = text else {
        return "_none_".to_string();
    };
    let inner = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(|| text.to_string(), |inner| inner.replace("\"\"", "\""));
    let mut shown: String = inner.chars().take(VALUE_CHARS_MAX).collect();
    if inner.chars().count() > VALUE_CHARS_MAX {
        shown.push('…');
    }
    let shown = shown.replace('\n', " ");
    if shown.contains('`') {
        format!("`` {shown} ``")
    } else {
        format!("`{shown}`")
    }
}

fn name(change: &ObjectChange) -> String {
    match &change.old_name {
        Some(old) => format!("{old} → {}", change.object.name),
        None => change.object.name.clone(),
    }
}

fn object_lines(change: &ObjectChange, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    out.push_str(&format!(
        "{pad}- **{}** {} ({})\n",
        name(change),
        kind_word(change.object.kind),
        change_word(change.kind)
    ));
    for attribute in &change.attributes {
        let storage = if attribute.physical { " (storage)" } else { "" };
        out.push_str(&format!(
            "{pad}  - {}{storage}: {} → {}\n",
            attribute.keyword,
            value(attribute.old.as_deref()),
            value(attribute.new.as_deref())
        ));
    }
    for member in &change.members {
        object_lines(member, depth + 1, out);
    }
}

/// The changes as Markdown, with a title that names both sides.
#[must_use]
pub fn markdown(changes: &SchemaChanges, from: &str, to: &str) -> String {
    let mut out = format!("## Schema changes: {from} → {to}\n\n");
    if changes.objects.is_empty() {
        out.push_str("No changes.\n");
        return out;
    }
    let count = |kind: ChangeKind| {
        (changes.objects.iter())
            .filter(|o| o.kind.unwrap_or(ChangeKind::Changed) == kind)
            .count()
    };
    out.push_str(&format!(
        "{} added, {} changed, {} renamed, {} removed.\n\n",
        count(ChangeKind::Added),
        count(ChangeKind::Changed),
        count(ChangeKind::Renamed),
        count(ChangeKind::Removed)
    ));
    for object in &changes.objects {
        object_lines(object, 0, &mut out);
    }
    out
}
