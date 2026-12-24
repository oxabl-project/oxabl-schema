use std::collections::BTreeMap;

use oxabl_schema::{
    NameHint, ObjectChange, RenameHints, Schema, Sequence, SequenceDiff, Table, print_sequence,
    print_table,
};
use oxabl_schema_api::SectionKind;
use oxabl_schema_image::{Compared, Image, ObjectKey};

use crate::hints::member_hint;
use crate::names::fold;
use crate::table::{Level, TablePlan};

/// One delta of the plan: the image that it leads to, and the renames of it.
pub(crate) struct Step {
    pub kind: SectionKind,
    pub image: Image,
    pub hints: RenameHints,
}

pub(crate) struct Stages {
    pub steps: Vec<Step>,
    /// What the steps give.
    pub target: Image,
}

/// The objects of one image as canonical texts.
#[derive(Clone, Default)]
struct Texts(BTreeMap<ObjectKey, String>);

impl Texts {
    fn of(image: &Image) -> Texts {
        Texts(
            image
                .objects()
                .map(|object| (object.key().clone(), object.text().to_string()))
                .collect(),
        )
    }

    fn put_table(&mut self, table: &Table) {
        self.0
            .insert(ObjectKey::table(&table.display_name), print_table(table));
    }

    fn put_sequence(&mut self, sequence: &Sequence) {
        let key = ObjectKey::sequence(&sequence.display_name);
        self.0.insert(key, print_sequence(sequence));
    }

    fn remove(&mut self, key: &ObjectKey) {
        self.0.remove(key);
    }

    fn image(&self) -> Result<Image, Vec<String>> {
        let text: String = self.0.values().map(String::as_str).collect();
        let loaded = Image::from_df(&text).map_err(|error| vec![error.to_string()])?;
        if loaded.problems.is_empty() {
            Ok(loaded.image)
        } else {
            Err(loaded.problems)
        }
    }
}

/// The texts of the image after each level, and of the target and its
/// temporary form.
struct Levels {
    before: [Texts; 3],
    temp: Option<Texts>,
    target: Texts,
    temp_hints: RenameHints,
    /// The field renames of the post-deploy section.
    post_hints: RenameHints,
    /// Renames of the user that the temporary form makes void.
    void: Vec<(String, String)>,
}

const LEVELS: [Level; 3] = [Level::Pre, Level::Trigger, Level::Post];

/// The images that the sections of a plan lead to, one after the other.
pub(crate) fn stages(
    from: &Image,
    to: &Image,
    compared: &Compared,
    plans: &[TablePlan<'_>],
    hints: &RenameHints,
) -> Result<Stages, Vec<String>> {
    let start = Texts::of(from);
    let mut levels = Levels {
        before: [start.clone(), start.clone(), start],
        temp: None,
        target: Texts::of(to),
        temp_hints: RenameHints::default(),
        post_hints: RenameHints::default(),
        void: Vec::new(),
    };
    for diff in &compared.diff.tables {
        levels.table(compared, diff, from)?;
    }
    for plan in plans {
        levels.paired(plan);
    }
    for diff in &compared.diff.sequences {
        levels.sequence(compared, diff, from);
    }
    levels.steps(hints)
}

impl Levels {
    fn table(
        &mut self,
        compared: &Compared,
        diff: &oxabl_schema::TableDiff,
        from: &Image,
    ) -> Result<(), Vec<String>> {
        match &diff.change {
            ObjectChange::Added => {
                if from.object(&ObjectKey::table(&diff.name)).is_none() {
                    let table = table_of(&compared.to, &diff.name)?;
                    self.before.iter_mut().for_each(|t| t.put_table(table));
                }
            }
            ObjectChange::Removed => self.before[2].remove(&ObjectKey::table(&diff.name)),
            _ => {}
        }
        Ok(())
    }

    fn paired(&mut self, plan: &TablePlan<'_>) {
        let old = ObjectKey::table(&plan.from.display_name);
        for (texts, level) in self.before.iter_mut().zip(LEVELS) {
            texts.remove(&old);
            texts.put_table(&plan.shaped(level));
        }
        let target = plan.target();
        self.target.put_table(&target);
        for (old, new) in plan.post_renames() {
            (self.post_hints.fields).push(member_hint(&plan.from.display_name, old, new));
        }
        let Some(form) = plan.temp_form() else {
            return;
        };
        let temp = self.temp.get_or_insert_with(Texts::default);
        temp.put_table(&form.table);
        let table = fold(&plan.to.display_name);
        for (field, hint) in form.hints {
            self.void.push((table.clone(), fold(&hint.new)));
            if field {
                self.temp_hints.fields.push(hint);
            } else {
                self.temp_hints.indexes.push(hint);
            }
        }
    }

    fn sequence(&mut self, compared: &Compared, diff: &SequenceDiff, from: &Image) {
        let key = ObjectKey::sequence(&diff.name);
        match &diff.change {
            ObjectChange::Added => {
                if from.object(&key).is_some() {
                    return;
                }
                if let Some(sequence) = compared.to.sequence(&diff.name) {
                    self.before
                        .iter_mut()
                        .for_each(|t| t.put_sequence(sequence));
                }
            }
            ObjectChange::Removed => self.before[2].remove(&key),
            change => {
                let old = match change {
                    ObjectChange::Renamed { from } => from.as_str(),
                    _ => diff.name.as_str(),
                };
                let (Some(old), Some(new)) = (
                    compared.from.sequence(old),
                    compared.to.sequence(&diff.name),
                ) else {
                    return;
                };
                let mut sequence = new.clone();
                sequence.name = old.name.clone();
                sequence.display_name.clone_from(&old.display_name);
                self.before
                    .iter_mut()
                    .for_each(|t| t.put_sequence(&sequence));
            }
        }
    }

    fn steps(self, hints: &RenameHints) -> Result<Stages, Vec<String>> {
        let kinds = [
            SectionKind::PreDeploy,
            SectionKind::Trigger,
            SectionKind::PostDeploy,
        ];
        let mut steps = Vec::with_capacity(5);
        for (texts, kind) in self.before.iter().zip(kinds) {
            let hints = if kind == SectionKind::PostDeploy {
                self.post_hints.clone()
            } else {
                RenameHints::default()
            };
            steps.push(Step {
                kind,
                image: texts.image()?,
                hints,
            });
        }
        let hints = &after_post(hints, &self.post_hints);
        let target = self.target.image()?;
        if let Some(temp) = &self.temp {
            let mut texts = self.target.clone();
            texts.0.extend(temp.0.clone());
            steps.push(Step {
                kind: SectionKind::Offline,
                image: texts.image()?,
                hints: without(hints, &self.void),
            });
        }
        let last = if self.temp.is_some() {
            self.temp_hints
        } else {
            hints.clone()
        };
        steps.push(Step {
            kind: SectionKind::Offline,
            image: target.clone(),
            hints: last,
        });
        Ok(Stages { steps, target })
    }
}

fn table_of<'s>(schema: &'s Schema, name: &str) -> Result<&'s Table, Vec<String>> {
    schema
        .table(name)
        .ok_or_else(|| vec![format!("The table {name} is not there.")])
}

/// `hints` less the field renames that the post-deploy section made.
fn after_post(hints: &RenameHints, post: &RenameHints) -> RenameHints {
    let done = |hint: &NameHint| {
        (post.fields.iter()).any(|p| {
            fold(&p.old) == fold(&hint.old)
                && fold(&p.new) == fold(&hint.new)
                && hint.table.as_deref().is_some_and(|t| {
                    fold(t) == fold(p.table.as_deref().unwrap_or_default())
                        || (hints.tables.iter()).any(|r| {
                            fold(&r.new) == fold(t)
                                && fold(&r.old) == fold(p.table.as_deref().unwrap_or_default())
                        })
                })
        })
    };
    RenameHints {
        tables: hints.tables.clone(),
        fields: hints.fields.iter().filter(|h| !done(h)).cloned().collect(),
        indexes: hints.indexes.clone(),
        sequences: hints.sequences.clone(),
    }
}

/// `hints` less the field and index renames whose new name the temporary
/// form takes.
fn without(hints: &RenameHints, void: &[(String, String)]) -> RenameHints {
    let keep = |hint: &NameHint| {
        let table = fold(hint.table.as_deref().unwrap_or_default());
        let new = fold(&hint.new);
        let renamed_table = (hints.tables.iter())
            .find(|t| fold(&t.old) == table)
            .map(|t| fold(&t.new));
        !void.iter().any(|(t, n)| {
            *n == new && (*t == table || renamed_table.as_ref().is_some_and(|r| r == t))
        })
    };
    RenameHints {
        tables: hints.tables.clone(),
        fields: hints.fields.iter().filter(|h| keep(h)).cloned().collect(),
        indexes: hints.indexes.iter().filter(|h| keep(h)).cloned().collect(),
        sequences: hints.sequences.clone(),
    }
}
