use oxabl_schema::{DfEdit, ObjectRef, Verb, parse_df_tree};
use oxabl_schema_api::{Edit, Event, Failure, FailureKind, ObjectKind, ObjectName, Origin, Reply};
use oxabl_schema_image::{Image, not_kept_sentence};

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

/// Whether the text changes objects that it does not add.
#[must_use]
pub fn is_delta(text: &str) -> bool {
    let tree = parse_df_tree(text, oxabl_common::FileId::new(1));
    let mut tables = std::collections::HashSet::new();
    for directive in tree.directives() {
        match (directive.verb, directive.object) {
            (Verb::Update | Verb::Drop | Verb::Rename, _) => return true,
            (Verb::Add, oxabl_schema::ObjectKind::Table) => {
                if let Some(name) = directive.names.first() {
                    tables.insert(unquote(tree.token_text(*name)));
                }
            }
            (Verb::Add, oxabl_schema::ObjectKind::Field | oxabl_schema::ObjectKind::Index) => {
                let owner = directive.names.get(1).map(|n| unquote(tree.token_text(*n)));
                if owner.is_none_or(|owner| !tables.contains(&owner)) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn unquote(text: &str) -> String {
    text.trim_matches('"').to_ascii_lowercase()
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
        let Some(image) = work.undo.pop_back() else {
            return Err(invalid("There is nothing to undo.").into());
        };
        let current = std::mem::replace(&mut work.draft, image);
        work.redo.push(current);
        work.unsaved = true;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn redo(&mut self, events: &mut Vec<Event>) -> Answer {
        let work = self.work_mut()?;
        let Some(image) = work.redo.pop() else {
            return Err(invalid("There is nothing to redo.").into());
        };
        let current = std::mem::replace(&mut work.draft, image);
        if work.undo.len() == crate::UNDO_MAX {
            work.undo.pop_front();
        }
        work.undo.push_back(current);
        work.unsaved = true;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn discard(&mut self, events: &mut Vec<Event>) -> Answer {
        let head = self.work()?.head_image.clone();
        self.replace_draft(head, Origin::Edit, events)?;
        Ok(Reply::Done)
    }

    pub fn import_df(&mut self, path: &str, events: &mut Vec<Event>) -> Answer {
        let draft = self.work()?.draft.clone();
        let text = self.read_text(path)?;
        let base = if is_delta(&text) {
            draft
        } else {
            Image::default()
        };
        let delta = is_delta(&text);
        let loaded = base
            .apply_df(&text)
            .map_err(|error| invalid(error.to_string()))?;
        if let Some(problem) = loaded.problems.into_iter().next() {
            return Err(invalid(format!("The file has an error: {problem}")).into());
        }
        let image = loaded.image;
        let note = std::thread::scope(|scope| {
            let note = scope.spawn(|| not_kept_sentence(&image.not_kept(&text)));
            let origin = Origin::File(path.to_string());
            let replaced = self.replace_draft(image.clone(), origin, events);
            replaced.map(|()| note.join().ok().flatten())
        })?;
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
