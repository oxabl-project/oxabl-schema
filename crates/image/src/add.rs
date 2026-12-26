use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use oxabl_schema::{
    Field, Index, ObjectKind, Schema, SchemaLoader, Table, Trigger, Verb, parse_df_tree,
    print_table,
};

use crate::{FILE, Image, ImageError, Loaded, Object, ObjectKey, canonical};

/// The tables that a text adds, each with whether the text names a primary index for it.
fn added_tables(text: &str) -> BTreeMap<String, bool> {
    let tree = parse_df_tree(text, FILE);
    let mut added = BTreeMap::new();
    for directive in tree.directives() {
        match directive.object {
            ObjectKind::Table if directive.verb == Verb::Add => {
                if let Some(name) = directive.names.first() {
                    added
                        .entry(unquote(tree.token_text(*name)))
                        .or_insert(false);
                }
            }
            ObjectKind::Index => {
                let named = directive.names.first().copied().unwrap_or_default();
                let words = (directive.tokens.start..named)
                    .chain(directive.attributes.iter().map(|attribute| attribute.name));
                let primary = (words)
                    .map(|token| tree.token_text(token))
                    .any(|word| word.eq_ignore_ascii_case("PRIMARY"));
                let table = directive.names.get(1).map(|n| unquote(tree.token_text(*n)));
                if let Some(slot) = table.and_then(|table| added.get_mut(&table)) {
                    *slot |= primary;
                }
            }
            _ => {}
        }
    }
    added
}

fn unquote(text: &str) -> String {
    text.trim_matches('"').to_ascii_lowercase()
}

/// `kept` with each item of `given` in place of the item of its name, and the others after.
fn merged<T: Clone>(kept: &[T], given: &[T], name: impl Fn(&T) -> String) -> Vec<T> {
    let mut all = kept.to_vec();
    for item in given {
        match all.iter().position(|other| name(other) == name(item)) {
            Some(at) => all[at] = item.clone(),
            None => all.push(item.clone()),
        }
    }
    all
}

/// The first number from `wanted` up that `taken` lacks, which it then holds.
fn free(taken: &mut BTreeSet<u32>, wanted: u32) -> u32 {
    let number = (wanted..=u32::MAX)
        .find(|number| !taken.contains(number))
        .unwrap_or(wanted);
    taken.insert(number);
    number
}

/// The fields of `old` with those that the text gives, where no two have one position or one
/// order: `OpenEdge` gives the second one another number, and then a database that took the
/// change differs from its version. A field that `old` has keeps its position, and its order when
/// the text gives it one that a field that stays has. A new field takes what is left.
fn merge_fields(old: &[Field], new: &[Field]) -> Vec<Field> {
    let held: BTreeMap<&str, &Field> = (old.iter())
        .map(|field| (field.name.as_str(), field))
        .collect();
    let given: BTreeSet<&str> = new.iter().map(|field| field.name.as_str()).collect();
    let stays: BTreeSet<u32> = (old.iter())
        .filter(|field| !given.contains(field.name.as_str()))
        .filter_map(|field| field.order)
        .collect();
    let clashes = |field: &Field| field.order.is_some_and(|order| stays.contains(&order));
    let rank = |field: &Field| match held.contains_key(field.name.as_str()) {
        true if clashes(field) => 0,
        true => 1,
        false => 2,
    };
    let mut positions: BTreeSet<u32> = old.iter().filter_map(|field| field.position).collect();
    let mut orders = stays.clone();
    let mut numbered = new.to_vec();
    let mut turns: Vec<&mut Field> = numbered.iter_mut().collect();
    turns.sort_by_key(|field| rank(field));
    for field in turns {
        let own = held.get(field.name.as_str());
        let position = own.and_then(|own| own.position);
        field.position =
            position.or_else(|| field.position.map(|wanted| free(&mut positions, wanted)));
        let order = own.and_then(|own| own.order);
        let wanted = match field.order {
            Some(wanted) if orders.contains(&wanted) => order.or(Some(wanted)),
            wanted => wanted.or(order),
        };
        field.order = wanted.map(|wanted| free(&mut orders, wanted));
    }
    merged(old, &numbered, |field| field.name.as_str().to_owned())
}

fn event(trigger: &Trigger) -> String {
    trigger.event.to_ascii_lowercase()
}

fn one_primary(indexes: &mut [Index], file: &[Index], old: &[Index], named: bool) {
    let name = |index: &Index| index.name.as_str().to_owned();
    let primary = if named {
        file.iter().rev().find(|index| index.primary).map(name)
    } else {
        old.iter().find(|index| index.primary).map(name)
    };
    let first = indexes.iter().position(|index| !index.word);
    let at = primary
        .and_then(|primary| indexes.iter().position(|index| name(index) == primary))
        .or(first);
    for (i, index) in indexes.iter_mut().enumerate() {
        index.primary = Some(i) == at;
    }
}

/// `new`, the table that the text gives, with what only `old` has: the attributes that the text
/// leaves out, and the fields, indexes and triggers that it does not name.
fn merge_table(old: &Table, new: &Table, primary_named: bool) -> Table {
    let mut table = new.clone();
    table.area = new.area.clone().or_else(|| old.area.clone());
    table.description = new.description.clone().or_else(|| old.description.clone());
    table.dump_name = new.dump_name.clone().or_else(|| old.dump_name.clone());
    table.label = new.label.clone().or_else(|| old.label.clone());
    table.valexp = new.valexp.clone().or_else(|| old.valexp.clone());
    table.valmsg = new.valmsg.clone().or_else(|| old.valmsg.clone());
    table.category = new.category.clone().or_else(|| old.category.clone());
    table.buffer_pool = new.buffer_pool.clone().or_else(|| old.buffer_pool.clone());
    table.cipher_name = new.cipher_name.clone().or_else(|| old.cipher_name.clone());
    table.encryption = new.encryption.or(old.encryption);
    table.frozen |= old.frozen;
    table.hidden |= old.hidden;
    table.multitenant |= old.multitenant;
    table.keep_default_area |= old.keep_default_area;
    table.fields = merge_fields(&old.fields, &new.fields);
    let index_name = |index: &Index| index.name.as_str().to_owned();
    table.indexes = merged(&old.indexes, &new.indexes, index_name);
    one_primary(
        &mut table.indexes,
        &new.indexes,
        &old.indexes,
        primary_named,
    );
    table.triggers = merged(&old.triggers, &new.triggers, event);
    table
}

/// Whether the text of a table loads with no problem.
fn loads_clean(text: &str) -> bool {
    SchemaLoader::load_file_after(text, FILE, Schema::empty())
        .diagnostics
        .is_empty()
}

impl Image {
    /// Reads `.df` text over this image like [`Image::apply_df`], but a table that the text adds
    /// and that this image has keeps what only this image holds: the fields, indexes and
    /// triggers that the text does not name, and the attributes that it leaves out. What the text
    /// names wins, and a primary index that it names is the only one.
    ///
    /// # Errors
    ///
    /// [`ImageError`] when the text passes a limit.
    pub fn add_df(&self, text: &str) -> Result<Loaded, ImageError> {
        let mut loaded = self.apply_df(text)?;
        if self.is_empty() || !loaded.problems.is_empty() {
            return Ok(loaded);
        }
        let changed: BTreeSet<ObjectKey> = (self.objects())
            .filter(|old| old.key().is_table())
            .filter(|old| {
                loaded
                    .image
                    .object(old.key())
                    .is_some_and(|new| new.digest() != old.digest())
            })
            .map(|old| old.key().clone())
            .collect();
        if changed.is_empty() {
            return Ok(loaded);
        }
        let text = text.replace("\r\n", "\n");
        for (name, primary_named) in added_tables(&text) {
            let key = ObjectKey::table(&name);
            if !changed.contains(&key) {
                continue;
            }
            let Some(new) = loaded.image.object(&key) else {
                continue;
            };
            let (Some(old_table), Some(new_table)) = (self.table(&name), loaded.image.table(&name))
            else {
                continue;
            };
            let printed = print_table(&merge_table(&old_table, &new_table, primary_named));
            if printed == new.text() {
                continue;
            }
            let object = canonical::settle(&key, printed, true)
                .filter(|settled| loads_clean(settled))
                .map(|settled| Object::new(key.clone(), settled));
            match object {
                Some(object) => {
                    loaded.image.objects.insert(key, Arc::new(object));
                }
                None => loaded.problems.push(format!(
                    "{} was left out: it does not load with the file added.",
                    new_table.display_name
                )),
            }
        }
        Ok(loaded)
    }
}
