use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use oxabl_schema_api::{Event, Failure, FailureKind, Origin, Project, Reply, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{NewVersion, Store};

use crate::schema::{Answer, SchemaSide, Work, storage};

/// The most bytes of a commit message or a tag.
pub const MESSAGE_BYTES_MAX: usize = 4_096;

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl SchemaSide {
    pub fn create(&mut self, path: &str, df: Option<&str>, events: &mut Vec<Event>) -> Answer {
        let first = match df {
            Some(df) => Some((df, self.read_df(df)?.0)),
            None => None,
        };
        self.save_draft()?;
        self.work = None;
        let mut store = self.shelf.create(Path::new(path)).map_err(storage)?;
        if let Some((df, image)) = &first {
            let (created_ms, author) = {
                let world = self.shared.world();
                (world.now_ms(), world.author())
            };
            let version = NewVersion {
                created_ms,
                author,
                message: format!("Imported {}", file_name(df)),
                origin: Origin::File((*df).to_string()),
            };
            store.commit(image, &version).map_err(storage)?;
        }
        self.start(path, store, events)
    }

    pub fn open(&mut self, path: &str, events: &mut Vec<Event>) -> Answer {
        self.save_draft()?;
        self.work = None;
        let store = self.shelf.open(Path::new(path)).map_err(storage)?;
        self.start(path, store, events)
    }

    fn start(&mut self, path: &str, mut store: Box<dyn Store>, events: &mut Vec<Event>) -> Answer {
        let head = store.head();
        let head_image = match head {
            Some(id) => store.image(id).map_err(storage)?,
            None => Image::default(),
        };
        let draft = store.draft().map_err(storage)?;
        self.work = Some(Work {
            path: PathBuf::from(path),
            store,
            head,
            draft: draft.unwrap_or_else(|| head_image.clone()),
            head_image,
            undo: VecDeque::new(),
            redo: Vec::new(),
            origin: Origin::Edit,
            unsaved: false,
            versions: HashMap::new(),
        });
        self.caches.history = None;
        self.changed(events);
        Ok(Reply::Project(self.project()))
    }

    pub fn close(&mut self, events: &mut Vec<Event>) -> Answer {
        if self.work.is_none() {
            return Ok(Reply::Done);
        }
        self.save_draft()?;
        self.work = None;
        self.caches.history = None;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn project(&mut self) -> Option<Project> {
        let finding_count = self.findings().map_or(0, |list| list.len());
        let revision = self.revision;
        let work = self.work.as_ref()?;
        let path = work.path.to_string_lossy().into_owned();
        let name = work
            .path
            .file_stem()
            .map_or_else(|| path.clone(), |stem| stem.to_string_lossy().into_owned());
        let tables = work.draft.objects().filter(|o| o.key().is_table()).count();
        Some(Project {
            name,
            path,
            head: work.head,
            changed_objects: count(work.head_image.changed_keys(&work.draft).len()),
            can_undo: !work.undo.is_empty(),
            can_redo: !work.redo.is_empty(),
            table_count: count(tables),
            finding_count: count(finding_count),
            revision,
        })
    }

    pub fn commit(&mut self, message: &str, tag: Option<&str>, events: &mut Vec<Event>) -> Answer {
        let message = message.trim();
        if message.is_empty() || message.len() > MESSAGE_BYTES_MAX {
            return Err(Failure::new(FailureKind::Invalid, "Write a short message.").into());
        }
        if let Some(tag) = tag {
            check_tag(tag)?;
        }
        let (now, author) = {
            let world = self.shared.world();
            (world.now_ms(), world.author())
        };
        let work = self.work_mut()?;
        if work.head.is_some() && work.draft == work.head_image {
            return Err(Failure::new(FailureKind::Invalid, "Nothing changed.").into());
        }
        let version = NewVersion {
            created_ms: now,
            author,
            message: message.to_string(),
            origin: work.origin.clone(),
        };
        let id = work.store.commit(&work.draft, &version).map_err(storage)?;
        work.head = Some(id);
        work.head_image = work.draft.clone();
        work.origin = Origin::Edit;
        work.unsaved = false;
        let tagged = match tag {
            Some(tag) => work.store.tag(id, tag).map_err(|error| {
                let reason = storage(error).message;
                Failure::new(
                    FailureKind::Storage,
                    format!("Version {} is saved, but not its tag. {reason}", id.0),
                )
            }),
            None => Ok(()),
        };
        self.changed(events);
        tagged?;
        Ok(Reply::Committed(id))
    }

    pub fn tag(&mut self, version: VersionId, tag: &str, events: &mut Vec<Event>) -> Answer {
        check_tag(tag)?;
        self.work_mut()?.store.tag(version, tag).map_err(storage)?;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn restore(&mut self, version: VersionId, events: &mut Vec<Event>) -> Answer {
        let image = self.version_image(version)?;
        self.replace_draft(image, Origin::Restore(version), events)?;
        Ok(Reply::Done)
    }

    /// Makes `image` the working copy, as one step of undo.
    pub fn replace_draft(
        &mut self,
        image: Image,
        origin: Origin,
        events: &mut Vec<Event>,
    ) -> Result<(), Failure> {
        let work = self.work_mut()?;
        if image == work.draft {
            return Ok(());
        }
        let old = std::mem::replace(&mut work.draft, image);
        if work.undo.len() == crate::UNDO_MAX {
            work.undo.pop_front();
        }
        work.undo.push_back(old);
        work.redo.clear();
        work.origin = origin;
        work.unsaved = true;
        self.changed(events);
        Ok(())
    }
}

fn check_tag(tag: &str) -> Result<(), Failure> {
    let fine = !tag.trim().is_empty() && tag.len() <= 128 && !tag.chars().any(char::is_control);
    if fine {
        Ok(())
    } else {
        Err(Failure::new(FailureKind::Invalid, "Write a short tag."))
    }
}

pub fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
