use std::collections::BTreeSet;

use oxabl_schema::{
    Field, FieldDetails, Index, NameHint, ObjectChange, SchemaType, Table, TableDiff, Trigger,
    fold_atom,
};

use oxabl_schema_image::Compared;

use crate::convert::{can_copy, needs_new_field, widens_to_int64};
use crate::hints::member_hint;
use crate::names::{fold, temp_name};

/// The sections that run before the offline one, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Pre,
    Trigger,
    Post,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FieldWay {
    Normal,
    /// `integer` to `int64`, which an `UPDATE FIELD` makes in place.
    Int64,
    /// The data moves to a new field, which then takes the name.
    Staged {
        temp: String,
        order: u32,
    },
    /// The change runs offline: the case, or a type with no conversion.
    Late,
}

pub(crate) struct FieldPair<'a> {
    pub from: &'a Field,
    pub to: &'a Field,
    pub way: FieldWay,
}

pub(crate) struct NewField<'a> {
    pub field: &'a Field,
    /// Whether it goes in before the new code runs.
    pub early: bool,
    pub order: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexWay {
    Normal,
    Activate,
    Late,
}

pub(crate) struct IndexPair<'a> {
    pub from: &'a Index,
    pub to: &'a Index,
    pub way: IndexWay,
}

pub(crate) struct NewIndex<'a> {
    pub index: &'a Index,
    /// The names of its fields before the offline section, when it goes in
    /// early.
    pub early: Option<Vec<String>>,
}

/// How one table that is in both schemas changes, section by section.
pub(crate) struct TablePlan<'a> {
    pub from: &'a Table,
    pub to: &'a Table,
    pub fields: Vec<FieldPair<'a>>,
    pub dropped_fields: Vec<&'a Field>,
    pub new_fields: Vec<NewField<'a>>,
    pub indexes: Vec<IndexPair<'a>>,
    pub dropped_indexes: Vec<&'a Index>,
    pub new_indexes: Vec<NewIndex<'a>>,
}

/// The temporary form of a table in the offline section, and the renames
/// that end it.
pub(crate) struct TempForm {
    pub table: Table,
    pub hints: Vec<(bool, NameHint)>,
}

const ORDER_STEP: u32 = 10;

impl<'a> TablePlan<'a> {
    pub fn new(from: &'a Table, to: &'a Table, diff: &TableDiff) -> TablePlan<'a> {
        let mut plan = TablePlan {
            from,
            to,
            fields: Vec::new(),
            dropped_fields: Vec::new(),
            new_fields: Vec::new(),
            indexes: Vec::new(),
            dropped_indexes: Vec::new(),
            new_indexes: Vec::new(),
        };
        plan.pair_fields(diff);
        plan.pair_indexes(diff);
        plan
    }

    fn pair_fields(&mut self, diff: &TableDiff) {
        let mut taken: BTreeSet<String> = self
            .from
            .fields
            .iter()
            .chain(&self.to.fields)
            .map(|field| fold(&field.display_name))
            .collect();
        let orders: BTreeSet<u32> = self.from.fields.iter().filter_map(|f| f.order).collect();
        let highest = self
            .from
            .fields
            .iter()
            .chain(&self.to.fields)
            .filter_map(|field| field.order)
            .max()
            .unwrap_or(0);
        let mut next_order = highest.saturating_add(ORDER_STEP);
        let mut used = BTreeSet::new();
        for to in &self.to.fields {
            let Some(from) = counterpart_field(self.from, diff, to) else {
                let early = self.from.field(&to.display_name).is_none();
                let clash = to.order.is_some_and(|order| orders.contains(&order));
                let order = if early && clash {
                    next_order = next_order.saturating_add(ORDER_STEP);
                    Some(next_order)
                } else {
                    to.order
                };
                self.new_fields.push(NewField {
                    field: to,
                    early,
                    order,
                });
                continue;
            };
            used.insert(from.name.as_str());
            let way = field_way(from, to, &mut taken, &mut next_order);
            self.fields.push(FieldPair { from, to, way });
        }
        self.dropped_fields = (self.from.fields.iter())
            .filter(|field| !used.contains(field.name.as_str()))
            .collect();
    }

    fn pair_indexes(&mut self, diff: &TableDiff) {
        let mut used = BTreeSet::new();
        for to in &self.to.indexes {
            match counterpart_index(self.from, diff, to) {
                Some(from) => {
                    used.insert(from.name.as_str());
                    let way = self.index_way(from, to);
                    self.indexes.push(IndexPair { from, to, way });
                }
                None => {
                    let early = self.early_parts(to);
                    self.new_indexes.push(NewIndex { index: to, early });
                }
            }
        }
        self.dropped_indexes = (self.from.indexes.iter())
            .filter(|index| !used.contains(index.name.as_str()))
            .collect();
    }

    fn index_way(&self, from: &Index, to: &Index) -> IndexWay {
        let late = from
            .fields
            .iter()
            .any(|part| self.late_from(part.name.as_str()))
            || to
                .fields
                .iter()
                .any(|part| self.late_to(part.name.as_str()));
        let reshaped = from.unique != to.unique
            || from.word != to.word
            || from.is_local != to.is_local
            || !self.same_parts(from, to);
        if late || reshaped {
            return IndexWay::Late;
        }
        match (from.inactive, to.inactive, to.primary) {
            (true, false, true) => IndexWay::Late,
            (true, false, false) => IndexWay::Activate,
            _ => IndexWay::Normal,
        }
    }

    fn same_parts(&self, from: &Index, to: &Index) -> bool {
        from.fields.len() == to.fields.len()
            && from.fields.iter().zip(&to.fields).all(|(a, b)| {
                self.pair_of_to(b.name.as_str())
                    .is_some_and(|pair| pair.from.name == a.name)
                    && a.ascending == b.ascending
                    && a.abbreviated == b.abbreviated
                    && a.unsorted == b.unsorted
            })
    }

    /// The names that the fields of a new index have before the offline
    /// section, or `None` when the index must wait for it.
    fn early_parts(&self, index: &Index) -> Option<Vec<String>> {
        if index.primary || self.from.get_index(&index.name).is_some() {
            return None;
        }
        index
            .fields
            .iter()
            .map(|part| self.early_name(part.name.as_str()))
            .collect()
    }

    fn early_name(&self, to_name: &str) -> Option<String> {
        if let Some(pair) = self.pair_of_to(to_name) {
            return matches!(pair.way, FieldWay::Normal | FieldWay::Int64)
                .then(|| pair.from.display_name.clone());
        }
        self.new_fields
            .iter()
            .find(|new| new.early && new.field.name.as_str() == to_name)
            .map(|new| new.field.display_name.clone())
    }

    /// The name under which the data of a field of the target can be read
    /// before the offline section. `staged` says whether the copies ran.
    pub fn current_name(&self, to_name: &str, staged: bool) -> Option<String> {
        if let Some(pair) = self.pair_of_to(to_name) {
            return match &pair.way {
                FieldWay::Staged { temp, .. } => staged.then(|| temp.clone()),
                FieldWay::Late if needs_new_field(pair.from, pair.to) => None,
                _ => Some(pair.from.display_name.clone()),
            };
        }
        self.new_fields
            .iter()
            .find(|new| staged && new.early && new.field.name.as_str() == to_name)
            .map(|new| new.field.display_name.clone())
    }

    pub fn pair_of_to(&self, to_name: &str) -> Option<&FieldPair<'a>> {
        self.fields.iter().find(|p| p.to.name.as_str() == to_name)
    }

    fn pair_of_from(&self, field: &Field) -> Option<&FieldPair<'a>> {
        self.fields.iter().find(|p| std::ptr::eq(p.from, field))
    }

    fn late_from(&self, from_name: &str) -> bool {
        self.fields.iter().any(|p| {
            p.from.name.as_str() == from_name
                && matches!(p.way, FieldWay::Staged { .. } | FieldWay::Late)
        })
    }

    fn late_to(&self, to_name: &str) -> bool {
        let paired = self.fields.iter().any(|p| {
            p.to.name.as_str() == to_name
                && matches!(p.way, FieldWay::Staged { .. } | FieldWay::Late)
        });
        let new_late =
            (self.new_fields.iter()).any(|new| !new.early && new.field.name.as_str() == to_name);
        paired || new_late
    }

    /// The table after the sections up to `level`, with its old names.
    pub fn shaped(&self, level: Level) -> Table {
        let mut table = self.from.clone();
        let to = self.to;
        table.label.clone_from(&to.label);
        table.description.clone_from(&to.description);
        table.dump_name.clone_from(&to.dump_name);
        table.hidden = to.hidden;
        table.frozen = self.from.frozen && to.frozen;
        if level >= Level::Trigger {
            table.triggers.clone_from(&to.triggers);
        }
        if level >= Level::Post {
            table.frozen = to.frozen;
            table.valexp.clone_from(&to.valexp);
            table.valmsg.clone_from(&to.valmsg);
        }
        table.fields = self.fields_at(level);
        table.indexes = self.indexes_at(level);
        if level >= Level::Post {
            self.switch_primary(&mut table);
        }
        table
    }

    /// The fields that take their new name in the post-deploy section, old
    /// name first. Programs compiled with either name read the field.
    pub fn post_renames(&self) -> Vec<(&'a str, &'a str)> {
        (self.fields.iter())
            .filter(|p| matches!(p.way, FieldWay::Normal | FieldWay::Int64))
            .filter(|p| p.from.display_name != p.to.display_name)
            .filter(|p| {
                !(self.from.fields.iter()).any(|other| {
                    !std::ptr::eq(other, p.from)
                        && fold(&other.display_name) == fold(&p.to.display_name)
                })
            })
            .map(|p| (p.from.display_name.as_str(), p.to.display_name.as_str()))
            .collect()
    }

    fn fields_at(&self, level: Level) -> Vec<Field> {
        let mut out = Vec::with_capacity(self.from.fields.len() + self.new_fields.len());
        let renames = if level >= Level::Post {
            self.post_renames()
        } else {
            Vec::new()
        };
        for from in &self.from.fields {
            out.push(match self.pair_of_from(from) {
                Some(pair) if matches!(pair.way, FieldWay::Normal | FieldWay::Int64) => {
                    let mut field = paired_field(pair, level);
                    if let Some((_, new)) =
                        renames.iter().find(|(old, _)| *old == from.display_name)
                    {
                        rename_field(&mut field, new);
                    }
                    field
                }
                _ => from.clone(),
            });
        }
        for new in self.new_fields.iter().filter(|new| new.early) {
            let mut field = new.field.clone();
            field.order = new.order;
            if level < Level::Trigger {
                set_triggers(&mut field, &[]);
            }
            if level < Level::Post {
                field.mandatory = false;
            }
            out.push(field);
        }
        for pair in &self.fields {
            if let FieldWay::Staged { temp, order } = &pair.way {
                out.push(temp_field(pair.to, temp, *order));
            }
        }
        out
    }

    fn indexes_at(&self, level: Level) -> Vec<Index> {
        let mut out = Vec::with_capacity(self.from.indexes.len() + self.new_indexes.len());
        for from in &self.from.indexes {
            let pair = self.indexes.iter().find(|p| std::ptr::eq(p.from, from));
            match pair {
                Some(pair) if pair.way == IndexWay::Late => out.push(from.clone()),
                Some(pair) => {
                    let mut index = from.clone();
                    index.description.clone_from(&pair.to.description);
                    if level >= Level::Post && pair.way == IndexWay::Normal {
                        index.inactive = pair.to.inactive;
                    }
                    out.push(index);
                }
                None if level < Level::Post || from.primary || !self.others_stay(from) => {
                    out.push(from.clone());
                }
                None => {}
            }
        }
        for new in &self.new_indexes {
            if let Some(names) = &new.early {
                out.push(early_index(new.index, names));
            }
        }
        if level >= Level::Post {
            let renames = self.post_renames();
            for part in out.iter_mut().flat_map(|index| index.fields.iter_mut()) {
                if let Some((_, new)) = renames
                    .iter()
                    .find(|(old, _)| fold(old) == part.name.as_str())
                {
                    part.name = fold_atom(new);
                    part.display_name = (*new).to_string();
                }
            }
        }
        out
    }

    /// Whether the table keeps an index that is not a word index when
    /// `index` goes.
    fn others_stay(&self, index: &Index) -> bool {
        self.from.indexes.iter().any(|other| {
            !std::ptr::eq(other, index)
                && !other.word
                && !self.dropped_indexes.iter().any(|d| std::ptr::eq(*d, other))
        })
    }

    fn switch_primary(&self, table: &mut Table) {
        let Some(pair) = self.indexes.iter().find(|p| p.to.primary) else {
            return;
        };
        if pair.from.primary || pair.way != IndexWay::Normal || pair.to.inactive {
            return;
        }
        for index in &mut table.indexes {
            index.primary = index.name == pair.from.name;
        }
    }

    /// Whether `index` of the target is built by the person after the
    /// sections, and is inactive until then.
    pub fn activated(&self, index: &Index) -> bool {
        let paired =
            (self.indexes.iter()).any(|p| std::ptr::eq(p.to, index) && p.way == IndexWay::Activate);
        let new = (self.new_indexes.iter())
            .any(|new| std::ptr::eq(new.index, index) && new.early.is_some() && !index.inactive);
        paired || new
    }

    /// The indexes that the person activates after the post-deploy section:
    /// the name of each before the offline section, and in the target.
    pub fn activations(&self) -> Vec<(String, String)> {
        (self.to.indexes.iter())
            .filter(|index| self.activated(index))
            .map(|index| {
                let pair = self.indexes.iter().find(|p| std::ptr::eq(p.to, index));
                let before = pair.map_or(&index.display_name, |p| &p.from.display_name);
                (before.clone(), index.display_name.clone())
            })
            .collect()
    }

    /// The table that the sections give: the target, less what a `.df`
    /// cannot do.
    pub fn target(&self) -> Table {
        let mut table = self.to.clone();
        for field in &mut table.fields {
            match self.pair_of_to(field.name.as_str()).map(|p| &p.way) {
                Some(FieldWay::Int64) => field.data_type = SchemaType::Integer,
                Some(FieldWay::Staged { .. }) => field.position = None,
                _ => {}
            }
        }
        let activated: Vec<bool> = self.to.indexes.iter().map(|i| self.activated(i)).collect();
        for (index, activated) in table.indexes.iter_mut().zip(activated) {
            index.inactive |= activated;
        }
        table
    }

    /// The target with each staged field and its indexes under a temporary
    /// name. The flag of a hint says whether it names a field.
    pub fn temp_form(&self) -> Option<TempForm> {
        let staged: Vec<(&str, &str, u32)> = (self.fields.iter())
            .filter_map(|p| match &p.way {
                FieldWay::Staged { temp, order } => {
                    Some((p.to.name.as_str(), temp.as_str(), *order))
                }
                _ => None,
            })
            .collect();
        if staged.is_empty() {
            return None;
        }
        let mut table = self.target();
        let name = self.to.display_name.clone();
        let mut hints = Vec::with_capacity(staged.len() * 2);
        for field in &mut table.fields {
            if let Some((_, temp, order)) = staged.iter().find(|s| s.0 == field.name.as_str()) {
                hints.push((true, member_hint(&name, temp, &field.display_name)));
                rename_field(field, temp);
                field.order = Some(*order);
            }
        }
        let mut taken: BTreeSet<String> = (self.from.indexes.iter())
            .chain(&self.to.indexes)
            .map(|index| fold(&index.display_name))
            .collect();
        for index in &mut table.indexes {
            let mut touched = false;
            for part in &mut index.fields {
                if let Some((_, temp, _)) = staged.iter().find(|s| s.0 == part.name.as_str()) {
                    part.name = fold_atom(temp);
                    part.display_name = (*temp).to_string();
                    touched = true;
                }
            }
            if touched {
                let temp = temp_name(&index.display_name, &taken);
                taken.insert(fold(&temp));
                hints.push((false, member_hint(&name, &temp, &index.display_name)));
                index.name = fold_atom(&temp);
                index.display_name = temp;
            }
        }
        Some(TempForm { table, hints })
    }
}

/// The plans of the tables that are in both images.
pub(crate) fn table_plans(compared: &Compared) -> Vec<TablePlan<'_>> {
    (compared.diff.tables.iter())
        .filter_map(|diff| {
            let old = match &diff.change {
                ObjectChange::Added | ObjectChange::Removed => return None,
                ObjectChange::Renamed { from } => from.as_str(),
                ObjectChange::Changed | ObjectChange::Same => diff.name.as_str(),
            };
            let from = compared.from.table(old)?;
            let to = compared.to.table(&diff.name)?;
            Some(TablePlan::new(from, to, diff))
        })
        .collect()
}

fn field_way(
    from: &Field,
    to: &Field,
    taken: &mut BTreeSet<String>,
    next_order: &mut u32,
) -> FieldWay {
    if needs_new_field(from, to) {
        if !can_copy(from, to) {
            return FieldWay::Late;
        }
        let temp = temp_name(&to.display_name, taken);
        taken.insert(fold(&temp));
        *next_order = next_order.saturating_add(ORDER_STEP);
        return FieldWay::Staged {
            temp,
            order: *next_order,
        };
    }
    if widens_to_int64(from, to) {
        return FieldWay::Int64;
    }
    if from.case_sensitive != to.case_sensitive {
        return FieldWay::Late;
    }
    FieldWay::Normal
}

fn counterpart_field<'a>(from: &'a Table, diff: &TableDiff, to: &Field) -> Option<&'a Field> {
    let entry = (diff.fields.iter()).find(|d| fold(&d.name) == to.name.as_str());
    match entry.map(|d| &d.change) {
        Some(ObjectChange::Added) => None,
        Some(ObjectChange::Renamed { from: old }) => from.field(old),
        _ => from.get_field(&to.name),
    }
}

fn counterpart_index<'a>(from: &'a Table, diff: &TableDiff, to: &Index) -> Option<&'a Index> {
    let entry = (diff.indexes.iter()).find(|d| fold(&d.name) == to.name.as_str());
    match entry.map(|d| &d.change) {
        Some(ObjectChange::Added) => None,
        Some(ObjectChange::Renamed { from: old }) => from.get_index(&fold_atom(old)),
        _ => from.get_index(&to.name),
    }
}

fn paired_field(pair: &FieldPair<'_>, level: Level) -> Field {
    let (from, to) = (pair.from, pair.to);
    let mut field = to.clone();
    field.name = from.name.clone();
    field.display_name.clone_from(&from.display_name);
    field.data_type = from.data_type.clone();
    field.extent = from.extent;
    field.case_sensitive = from.case_sensitive;
    field.position = from.position;
    let storage = from.details.as_deref().cloned().unwrap_or_default();
    with_details(&mut field, |details| {
        details.lob_area = storage.lob_area;
        details.lob_bytes = storage.lob_bytes;
        details.lob_size = storage.lob_size;
    });
    if level < Level::Trigger {
        set_triggers(&mut field, from.triggers());
    }
    if level < Level::Post {
        field.mandatory = from.mandatory && to.mandatory;
        field.valexp.clone_from(&from.valexp);
        field.valmsg.clone_from(&from.valmsg);
    }
    field
}

fn temp_field(to: &Field, temp: &str, order: u32) -> Field {
    let mut field = to.clone();
    rename_field(&mut field, temp);
    field.position = None;
    field.order = Some(order);
    field.mandatory = false;
    field.valexp = None;
    field.valmsg = None;
    set_triggers(&mut field, &[]);
    field
}

fn early_index(to: &Index, names: &[String]) -> Index {
    assert_eq!(to.fields.len(), names.len(), "one name for each part");
    let mut index = to.clone();
    index.primary = false;
    index.inactive = true;
    for (part, name) in index.fields.iter_mut().zip(names) {
        part.name = fold_atom(name);
        part.display_name.clone_from(name);
    }
    index
}

fn rename_field(field: &mut Field, name: &str) {
    field.name = fold_atom(name);
    field.display_name = name.to_string();
}

fn set_triggers(field: &mut Field, triggers: &[Trigger]) {
    with_details(field, |details| details.triggers = triggers.to_vec());
}

fn with_details(field: &mut Field, change: impl FnOnce(&mut FieldDetails)) {
    let mut details = field.details.take().map(|d| *d).unwrap_or_default();
    change(&mut details);
    field.details = (details != FieldDetails::default()).then(|| Box::new(details));
}
