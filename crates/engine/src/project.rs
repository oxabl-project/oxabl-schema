use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use oxabl_schema_api::{Event, Failure, FailureKind, Origin, Project, Reply, VersionId};
use oxabl_schema_image::{Image, not_kept_sentence};
use oxabl_schema_store::{NewVersion, Store, StoreError};

use crate::edits::joined;
use crate::schema::{Answer, Miss, SchemaSide, Work, WorkingCopy, storage};

/// Whether the working copy could be saved.
#[derive(Debug, Default)]
pub struct Saving {
    /// Why the last save failed.
    pub failed: Option<String>,
    /// The working copy that the person may close without saving.
    pub agreed: Option<oxabl_schema_image::Digest>,
    /// What the store repaired when it opened the file.
    pub repaired: Option<String>,
}

/// The most bytes of a commit message or a tag.
pub const MESSAGE_BYTES_MAX: usize = 4_096;

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Whether two paths name one file, also through a link.
fn is_same(one: &Path, other: &Path) -> bool {
    one == other
        || matches!((one.canonicalize(), other.canonicalize()), (Ok(one), Ok(other)) if one == other)
}

impl SchemaSide {
    /// Makes a project, from a `.df` file when `df` names one. What the image does not keep of
    /// the file is worked out while the first version is written.
    pub fn create(&mut self, path: &str, df: Option<&str>, events: &mut Vec<Event>) -> Answer {
        let first = match df {
            Some(df) => Some((df, self.load_df(df)?)),
            None => None,
        };
        self.leave(events)?;
        let loaded = first
            .as_ref()
            .map(|(_, (image, read))| (image, read.text.as_str()));
        std::thread::scope(|scope| {
            let note = loaded
                .map(|(image, text)| scope.spawn(move || not_kept_sentence(&image.not_kept(text))));
            let made = self.make(path, first.as_ref().map(|(df, (image, _))| (*df, image)));
            let note = note.and_then(|note| note.join().ok().flatten());
            let guessed = first
                .as_ref()
                .and_then(|(_, (_, read))| read.guessed.clone());
            made.map(|(store, work)| {
                self.notes.loaded = joined([guessed, note]);
                self.start(path, store, work, events)
            })
        })
    }

    /// A new project file, with a first version of `first` when it is given.
    fn make(
        &mut self,
        path: &str,
        first: Option<(&str, &Image)>,
    ) -> Result<(Box<dyn Store>, Opened), Miss> {
        let mut store = self.shelf.create(Path::new(path)).map_err(storage)?;
        let committed = match first {
            Some((df, image)) => {
                let (created_ms, author) = {
                    let world = self.shared.world();
                    (world.now_ms(), world.author())
                };
                let version = NewVersion {
                    created_ms,
                    author,
                    message: format!("Imported {}", file_name(df)),
                    origin: Origin::File((*df).to_string()),
                    tag: None,
                };
                store.commit(image, &version).map(|_| ())
            }
            None => Ok(()),
        };
        let read = committed.and_then(|()| read_work(&mut *store));
        match read {
            Ok(work) => Ok((store, work)),
            Err(error) => {
                let failure = storage(error);
                match self.shelf.discard(Path::new(path), store) {
                    Ok(()) => Err(failure.into()),
                    Err(error) => Err(Failure::new(
                        FailureKind::Storage,
                        format!("{} {}", failure.message, storage(error).message),
                    )
                    .into()),
                }
            }
        }
    }

    /// Opens a project in place of the one that is open, which stays when that fails.
    pub fn open(&mut self, path: &str, events: &mut Vec<Event>) -> Answer {
        self.leave(events)?;
        if self
            .work
            .as_ref()
            .is_some_and(|work| is_same(&work.path, Path::new(path)))
        {
            return Ok(Reply::Project(self.project()));
        }
        let mut store = self.shelf.open(Path::new(path)).map_err(storage)?;
        let work = read_work(&mut *store).map_err(storage)?;
        self.notes.loaded = None;
        Ok(self.start(path, store, work, events))
    }

    fn start(
        &mut self,
        path: &str,
        store: Box<dyn Store>,
        (head, head_image, draft): Opened,
        events: &mut Vec<Event>,
    ) -> Reply {
        self.saving.repaired = store.repaired();
        self.work = Some(Work {
            path: PathBuf::from(path),
            store: Arc::new(Mutex::new(store)),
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
        Reply::Project(self.project())
    }

    pub fn close(&mut self, events: &mut Vec<Event>) -> Answer {
        if self.work.is_none() {
            return Ok(Reply::Done);
        }
        self.leave(events)?;
        self.work = None;
        self.notes.loaded = None;
        self.caches.history = None;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn project(&mut self) -> Option<Project> {
        let finding_count = self.findings_shown().map_or(0, |list| list.len());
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
            save_failed: self.saving.failed.clone(),
            repaired: self.saving.repaired.clone(),
            not_kept: self.notes.loaded.clone(),
        })
    }

    /// The person agrees to lose the working copy as it is now, if it cannot
    /// be saved when the project closes.
    pub fn give_up(&mut self) -> Reply {
        if let Some(work) = self.work.as_ref() {
            self.saving.agreed = Some(work.draft.digest());
        }
        Reply::Done
    }

    /// Saves the working copy before the project closes. When the save fails,
    /// the close is refused with the reason, every time, until the person
    /// gives the working copy up.
    fn leave(&mut self, events: &mut Vec<Event>) -> Result<(), Failure> {
        let Some(work) = self.work.as_ref() else {
            return Ok(());
        };
        let digest = work.draft.digest();
        match self.save_draft() {
            Ok(()) => {
                self.saved(Ok(()), events);
                Ok(())
            }
            Err(_) if self.saving.agreed == Some(digest) => {
                self.saving = Saving::default();
                Ok(())
            }
            Err(failure) => {
                let message = format!(
                    "Your changes could not be saved. {} Export the working copy as a .df file first.",
                    failure.message
                );
                self.saved(Err(failure), events);
                Err(Failure::new(FailureKind::Storage, message))
            }
        }
    }

    /// Saves the working copy; on a failure the clients hear why, and the
    /// caller tries again later.
    pub fn autosave(&mut self, events: &mut Vec<Event>) -> bool {
        let result = self.save_draft();
        let saved = result.is_ok();
        self.saved(result, events);
        saved
    }

    /// Keeps whether the last save worked, and tells the clients when that changes.
    pub fn saved(&mut self, result: Result<(), Failure>, events: &mut Vec<Event>) {
        let failed = result.err().map(|failure| failure.message);
        if failed.is_none() {
            self.saving.agreed = None;
        }
        if failed != self.saving.failed {
            self.saving.failed = failed;
            self.changed(events);
        }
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
            tag: tag.map(str::to_string),
        };
        let id = work
            .store()
            .commit(&work.draft, &version)
            .map_err(storage)?;
        work.head = Some(id);
        work.head_image = work.draft.clone();
        work.origin = Origin::Edit;
        work.unsaved = false;
        self.saved(Ok(()), events);
        self.changed(events);
        Ok(Reply::Committed(id))
    }

    pub fn tag(&mut self, version: VersionId, tag: &str, events: &mut Vec<Event>) -> Answer {
        check_tag(tag)?;
        self.work()?.store().tag(version, tag).map_err(storage)?;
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
        let old = work.swap(WorkingCopy { image, origin });
        work.remember(old);
        work.redo.clear();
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

/// The head, its image and the saved draft of a project.
type Opened = (Option<VersionId>, Image, Option<Image>);

fn read_work(store: &mut dyn Store) -> Result<Opened, StoreError> {
    let head = store.head();
    let head_image = match head {
        Some(id) => store.image(id)?,
        None => Image::default(),
    };
    let draft = store.draft()?;
    Ok((head, head_image, draft))
}

pub fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
