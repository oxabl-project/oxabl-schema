use oxabl_schema::{DfEdit, ObjectRef, Table};
use oxabl_schema_api::{
    Edit, Event, Failure, FailureKind, ImportMode, ObjectKind, ObjectName, Origin, Reply,
};
use oxabl_schema_image::{Image, ObjectKey, not_kept_sentence};

use crate::codepage::{Decoded, first_unwritable};
use crate::schema::{Answer, Miss, SchemaSide};

/// What the loads of schemas did not keep, as sentences.
#[derive(Default)]
pub struct Notes {
    /// The latest load into the working copy that left something out.
    pub loaded: Option<String>,
    /// The schema of the database, while a command that needs it runs.
    pub database: Option<String>,
    /// The `.df` files that the running comparison read.
    pub file: Option<String>,
}

/// The sentences that are there, as one text.
pub fn joined<const N: usize>(sentences: [Option<String>; N]) -> Option<String> {
    let there: Vec<String> = sentences.into_iter().flatten().collect();
    (!there.is_empty()).then(|| there.join(" "))
}

/// `image` with the code page that `file` was read in, when its text gave none.
pub fn read_as(image: Image, file: &Decoded) -> Image {
    match image.codepage() {
        Some(_) => image,
        None => image.with_codepage(Some(file.codepage.clone())),
    }
}

/// The most names that the refusal of an import lists.
const REMOVED_NAMES_MAX: usize = 3;

/// What an import would remove from the working copy.
#[derive(Default)]
struct Removed {
    tables: Vec<String>,
    sequences: Vec<String>,
    fields: Vec<String>,
    indexes: Vec<String>,
}

impl Removed {
    fn of(draft: &Image, image: &Image) -> Removed {
        let mut removed = Removed::default();
        for object in draft.objects() {
            let key = object.key();
            let Some(kept) = image.object(key) else {
                match key {
                    ObjectKey::Table(name) => removed.tables.push(
                        draft
                            .table(name)
                            .map_or_else(|| name.clone(), |table| table.display_name),
                    ),
                    ObjectKey::Sequence(name) => removed.sequences.push(name.clone()),
                };
                continue;
            };
            if let ObjectKey::Table(name) = key
                && kept.digest() != object.digest()
                && let (Some(was), Some(is)) = (draft.table(name), image.table(name))
            {
                removed.parts_of(&was, &is);
            }
        }
        removed
    }

    fn parts_of(&mut self, was: &Table, is: &Table) {
        let owned = |part: &str| format!("{}.{part}", was.display_name);
        self.fields.extend(
            (was.fields.iter())
                .filter(|field| is.fields.iter().all(|other| other.name != field.name))
                .map(|field| owned(&field.display_name)),
        );
        self.indexes.extend(
            (was.indexes.iter())
                .filter(|index| is.indexes.iter().all(|other| other.name != index.name))
                .map(|index| owned(&index.display_name)),
        );
    }

    fn names(&self) -> Vec<&String> {
        let all = (self.tables.iter())
            .chain(&self.sequences)
            .chain(&self.fields)
            .chain(&self.indexes);
        all.collect()
    }

    fn what(&self) -> String {
        let count = |list: &[String], one: &str, many: &str| {
            (!list.is_empty()).then(|| {
                format!(
                    "{} {}",
                    list.len(),
                    if list.len() == 1 { one } else { many }
                )
            })
        };
        let mut parts: Vec<String> = [
            count(&self.tables, "table", "tables"),
            count(&self.sequences, "sequence", "sequences"),
            count(&self.fields, "field", "fields"),
            count(&self.indexes, "index", "indexes"),
        ]
        .into_iter()
        .flatten()
        .collect();
        match parts.pop() {
            Some(last) if parts.is_empty() => last,
            Some(last) => format!("{} and {last}", parts.join(", ")),
            None => String::new(),
        }
    }
}

/// Fails when `image` lacks an object, a field or an index of `draft`, and names what would go.
fn refuse_removal(draft: &Image, image: &Image) -> Result<(), Failure> {
    let removed = Removed::of(draft, image);
    let all = removed.names();
    if all.is_empty() {
        return Ok(());
    }
    let mut names: Vec<String> = all
        .iter()
        .take(REMOVED_NAMES_MAX)
        .map(|n| (*n).clone())
        .collect();
    if all.len() > REMOVED_NAMES_MAX {
        names.push(format!("{} more", all.len() - REMOVED_NAMES_MAX));
    }
    Err(Failure::new(
        FailureKind::Removes,
        format!(
            "The file would remove {} from the working copy: {}.",
            removed.what(),
            names.join(", ")
        ),
    ))
}

/// The place that a line of an object text belongs to: `Table`, `Table.field` or `Table.index`.
fn place_of(text: &str, c: char) -> String {
    let mut header = "";
    for line in text.lines() {
        if line.starts_with("ADD ") {
            header = line;
        }
        if line.contains(c) {
            break;
        }
    }
    let names: Vec<&str> = header.split('"').skip(1).step_by(2).collect();
    match names.as_slice() {
        [name, table, ..] => format!("{table}.{name}"),
        [name] => (*name).to_string(),
        [] => String::new(),
    }
}

/// Says which character of an object that an import changed the code page of the project lacks.
fn unwritable_note(draft: &Image, image: &Image) -> Option<String> {
    let codepage = image.codepage()?;
    for object in image.objects() {
        let same = draft
            .object(object.key())
            .is_some_and(|before| before.digest() == object.digest());
        if same {
            continue;
        }
        if let Some(c) = first_unwritable(object.text(), codepage) {
            return Some(format!(
                "The character {} in {} is not in the code page {codepage} of the project. \
                 An export or an apply fails until it is gone.",
                oxabl_schema_link::describe(c),
                place_of(object.text(), c)
            ));
        }
    }
    None
}

/// Says that an import gives the working copy another code page.
fn moved_codepage(from: &Image, to: &Image) -> Option<String> {
    let (from, to) = (from.codepage()?, to.codepage()?);
    (!from.eq_ignore_ascii_case(to))
        .then(|| format!("The code page of the project is now {to}. It was {from}."))
}

impl Notes {
    pub fn add_file(&mut self, note: Option<String>) {
        if let Some(note) = note {
            self.file = Some(match self.file.take() {
                Some(first) => format!("{first} {note}"),
                None => note,
            });
        }
    }
}

/// The most edits of one command.
pub const EDITS_MAX: usize = 1_000;

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Invalid, message)
}

fn object_ref(object: &ObjectName) -> ObjectRef {
    let kind = match object.kind {
        ObjectKind::Sequence => oxabl_schema::ObjectKind::Sequence,
        ObjectKind::Table => oxabl_schema::ObjectKind::Table,
        ObjectKind::Field => oxabl_schema::ObjectKind::Field,
        ObjectKind::Index => oxabl_schema::ObjectKind::Index,
    };
    ObjectRef {
        kind,
        table: object.table.clone(),
        name: object.name.clone(),
    }
}

fn edit_one(image: &Image, df_edit: DfEdit) -> Result<Image, Failure> {
    image
        .edit(&[df_edit])
        .map_err(|problem| invalid(problem.to_string()))
}

fn add(image: &Image, df: &str) -> Result<Image, Failure> {
    let loaded = image
        .apply_df(df)
        .map_err(|error| invalid(error.to_string()))?;
    match loaded.problems.into_iter().next() {
        Some(problem) => Err(invalid(problem)),
        None => Ok(loaded.image),
    }
}

/// What the image of a text of `ADD` directives alone does not keep of it.
fn added_note(df: &str) -> Option<String> {
    let loaded = Image::from_df(df).ok()?;
    if !loaded.problems.is_empty() {
        return None;
    }
    not_kept_sentence(&loaded.image.not_kept(df))
}

/// The image after one edit.
pub fn apply(image: &Image, edit: &Edit) -> Result<Image, Failure> {
    match edit {
        Edit::Add { df } => add(image, df),
        Edit::Remove { object } => edit_one(
            image,
            DfEdit::RemoveDirective {
                object: object_ref(object),
            },
        ),
        Edit::Rename { object, new_name } => edit_one(
            image,
            DfEdit::Rename {
                object: object_ref(object),
                new_name: new_name.clone(),
            },
        ),
        Edit::Set { object, attribute } => image
            .set_attribute(
                &object_ref(object),
                &attribute.keyword,
                attribute.value.as_deref(),
            )
            .map_err(|problem| invalid(problem.to_string())),
        Edit::SetType { object, data_type } => {
            if object.kind != ObjectKind::Field {
                return Err(invalid("Only a field has a data type."));
            }
            image
                .set_type(&object_ref(object), data_type)
                .map_err(|problem| invalid(problem.to_string()))
        }
        Edit::Unset { object, keyword } => edit_one(
            image,
            DfEdit::RemoveAttribute {
                object: object_ref(object),
                keyword: keyword.to_ascii_uppercase(),
            },
        ),
        Edit::Replace { object, df } => {
            if !matches!(object.kind, ObjectKind::Table | ObjectKind::Sequence) {
                return Err(invalid("Only a table or a sequence can be replaced."));
            }
            let removed = edit_one(
                image,
                DfEdit::RemoveDirective {
                    object: object_ref(object),
                },
            )?;
            add(&removed, df)
        }
    }
}

impl SchemaSide {
    pub fn edit(&mut self, edits: &[Edit], events: &mut Vec<Event>) -> Answer {
        if edits.is_empty() || edits.len() > EDITS_MAX {
            return Err(invalid(format!("Send from 1 to {EDITS_MAX} edits.")).into());
        }
        let mut image = self.work()?.draft.clone();
        let mut note = None;
        for edit in edits {
            image = apply(&image, edit)?;
            if let Edit::Add { df } = edit {
                note = added_note(df).or(note);
            }
        }
        self.replace_draft(image, Origin::Edit, events)?;
        self.notes.loaded = note.or(self.notes.loaded.take());
        Ok(Reply::Done)
    }

    pub fn undo(&mut self, events: &mut Vec<Event>) -> Answer {
        let work = self.work_mut()?;
        let Some(step) = work.undo.pop_back() else {
            return Err(invalid("There is nothing to undo.").into());
        };
        let current = work.swap(step);
        work.redo.push(current);
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn redo(&mut self, events: &mut Vec<Event>) -> Answer {
        let work = self.work_mut()?;
        let Some(step) = work.redo.pop() else {
            return Err(invalid("There is nothing to redo.").into());
        };
        let current = work.swap(step);
        work.remember(current);
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn discard(&mut self, events: &mut Vec<Event>) -> Answer {
        let head = self.work()?.head_image.clone();
        self.replace_draft(head, Origin::Edit, events)?;
        Ok(Reply::Done)
    }

    pub fn import_df(&mut self, path: &str, mode: ImportMode, events: &mut Vec<Event>) -> Answer {
        let draft = self.work()?.draft.clone();
        let file = self.read_file(path)?;
        let text = &file.text;
        let read = |base: &Image| {
            let loaded = match mode {
                ImportMode::Replace => base.apply_df(text),
                ImportMode::Ask | ImportMode::Add => base.add_df(text),
            };
            loaded.map_err(|error| invalid(error.to_string()))
        };
        let alone = read(&Image::default())?;
        let delta = alone.is_delta || mode == ImportMode::Add;
        let loaded = if delta { read(&draft)? } else { alone };
        if let Some(problem) = loaded.problems.into_iter().next() {
            return Err(invalid(format!("The file has an error: {problem}")).into());
        }
        // A file that names no code page takes that of the project.
        let named = file.guessed.is_none();
        let own = draft.codepage().map(str::to_string);
        let image = match own {
            Some(own) if !named => loaded.image.with_codepage(Some(own)),
            _ => read_as(loaded.image, &file),
        };
        if !delta && mode == ImportMode::Ask {
            refuse_removal(&draft, &image)?;
        }
        let moved = moved_codepage(&draft, &image);
        let note = std::thread::scope(|scope| {
            let note = scope.spawn(|| not_kept_sentence(&image.not_kept(text)));
            let origin = Origin::File(path.to_string());
            let replaced = self.replace_draft(image.clone(), origin, events);
            replaced.map(|()| note.join().ok().flatten())
        })?;
        let note = joined([file.guessed, moved, unwritable_note(&draft, &image), note]);
        self.notes.loaded = if delta {
            note.or(self.notes.loaded.take())
        } else {
            note
        };
        Ok(Reply::Project(self.project()))
    }

    pub fn import_database(&mut self, events: &mut Vec<Event>) -> Answer {
        self.work()?;
        let Some(image) = self.database.clone() else {
            return Err(Miss::Database);
        };
        let name = self
            .shared
            .connected()
            .map_or_else(String::new, |connected| connected.connection.name);
        self.replace_draft(image, Origin::Database(name), events)?;
        self.notes.loaded = self.notes.database.take();
        Ok(Reply::Project(self.project()))
    }

    pub fn fix(&mut self, code: &str, object: &ObjectName, events: &mut Vec<Event>) -> Answer {
        let findings = self.findings()?;
        let finding = findings
            .iter()
            .find(|finding| finding.code == code && finding.object.as_ref() == Some(object))
            .ok_or_else(|| Failure::new(FailureKind::NotFound, "That finding is not there."))?;
        if finding.fix.is_empty() {
            return Err(invalid("This finding has no fix.").into());
        }
        let edits = finding.fix.clone();
        self.edit(&edits, events)
    }
}
