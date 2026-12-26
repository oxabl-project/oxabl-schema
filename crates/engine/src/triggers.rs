use oxabl_schema::{Table, Trigger};
use oxabl_schema_api::{ObjectKind, RenameHint};
use oxabl_schema_image::ObjectKey;

use crate::Leg;
use crate::catalog::Parsed;
use crate::schema::SchemaSide;

/// The name that an object had before the renames.
fn old_name<'n>(
    renames: &'n [RenameHint],
    kind: ObjectKind,
    table: Option<&str>,
    name: &'n str,
) -> &'n str {
    let same_table = |hint: &RenameHint| match (hint.object.table.as_deref(), table) {
        (Some(hinted), Some(table)) => hinted.eq_ignore_ascii_case(table),
        (hinted, table) => hinted.is_none() && table.is_none(),
    };
    renames
        .iter()
        .find(|hint| {
            hint.object.kind == kind && same_table(hint) && hint.new_name.eq_ignore_ascii_case(name)
        })
        .map_or(name, |hint| hint.object.name.as_str())
}

/// Adds "FIND of Item" for each trigger that `old` does not hold as it is.
fn collect(found: &mut Vec<String>, object: &str, old: &[Trigger], new: &[Trigger]) {
    for trigger in new.iter().filter(|trigger| !old.contains(trigger)) {
        let text = format!("{} of {object}", trigger.event);
        if !found.contains(&text) {
            found.push(text);
        }
    }
}

fn table_triggers(found: &mut Vec<String>, old: Option<&Table>, new: &Table, hints: &[RenameHint]) {
    let name = &new.display_name;
    let kept = old.map_or(&[][..], |table| &table.triggers);
    collect(found, name, kept, &new.triggers);
    for field in &new.fields {
        let field_name = &field.display_name;
        let kept = old
            .and_then(|table| {
                let table_name = Some(table.display_name.as_str());
                let before = old_name(hints, ObjectKind::Field, table_name, field_name);
                table
                    .fields
                    .iter()
                    .find(|field| field.display_name.eq_ignore_ascii_case(before))
            })
            .map_or(&[][..], |field| field.triggers());
        collect(
            found,
            &format!("{name}.{field_name}"),
            kept,
            field.triggers(),
        );
    }
}

impl SchemaSide {
    /// The trigger programs that `legs` add to the database or change.
    pub fn new_triggers(&mut self, legs: &[Leg]) -> Vec<String> {
        let mut found = Vec::new();
        for leg in legs {
            let hints = &leg.migration.renames;
            for key in leg.from.changed_keys(&leg.to) {
                let Some(new) = leg.to.object(&key).filter(|_| key.is_table()) else {
                    continue;
                };
                let new = self.caches.catalog.table(new);
                let Some(Parsed::Table(new)) = new.as_deref() else {
                    continue;
                };
                let before = old_name(hints, ObjectKind::Table, None, &new.display_name);
                let old = leg.from.object(&ObjectKey::table(before));
                let old = old.and_then(|object| self.caches.catalog.table(object));
                let old = match old.as_deref() {
                    Some(Parsed::Table(old)) => Some(&**old),
                    _ => None,
                };
                table_triggers(&mut found, old, new, hints);
            }
        }
        found
    }
}
