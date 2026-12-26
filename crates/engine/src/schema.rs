use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};

use oxabl_schema_advise::Reading;

use oxabl_schema_api::{
    Command, Event, Failure, FailureKind, Finding, Origin, Reply, Telemetry, VersionId, VersionRef,
};
use oxabl_schema_image::{Digest, Image, not_kept_sentence};
use oxabl_schema_link::Cancel;
use oxabl_schema_store::{Shelf, Store, StoreError};

use crate::catalog::Catalog;
use crate::codepage::Decoded;
use crate::connections;
use crate::edits::{joined, read_as};
use crate::find::Finder;
use crate::migration::Agreed;
use crate::{DatabaseJob, SchemaJob, Shared, Step, StoreHandle, lock};

/// The most stored images that the engine keeps besides the head.
const VERSIONS_CACHED_MAX: usize = 16;

/// The most problems of a file that a refusal names.
const PROBLEMS_SHOWN_MAX: usize = 8;

/// The most measurements that findings and forecasts read.
pub const HISTORY_READ_MAX: u32 = 1_000;

/// Why a command could not end on this thread.
pub enum Miss {
    Failure(Failure),
    /// The command needs the schema of the database.
    Database,
    /// The command goes on in the database thread.
    Step(Box<DatabaseJob>),
}

impl From<Failure> for Miss {
    fn from(failure: Failure) -> Miss {
        Miss::Failure(failure)
    }
}

pub type Answer = Result<Reply, Miss>;

/// A working copy that undo or redo brings back, and where it came from.
pub struct WorkingCopy {
    pub image: Image,
    pub origin: Origin,
}

/// The open project and its working copy.
pub struct Work {
    pub path: PathBuf,
    pub store: StoreHandle,
    pub head: Option<VersionId>,
    pub head_image: Image,
    pub draft: Image,
    pub undo: VecDeque<WorkingCopy>,
    pub redo: Vec<WorkingCopy>,
    pub origin: Origin,
    pub unsaved: bool,
    pub versions: HashMap<VersionId, Image>,
}

impl Work {
    /// Makes `step` the working copy, and gives the one that it replaces.
    pub fn swap(&mut self, step: WorkingCopy) -> WorkingCopy {
        self.unsaved = true;
        WorkingCopy {
            image: std::mem::replace(&mut self.draft, step.image),
            origin: std::mem::replace(&mut self.origin, step.origin),
        }
    }

    /// Keeps `step` for undo, without the oldest one when there are too many.
    pub fn remember(&mut self, step: WorkingCopy) {
        if self.undo.len() == crate::UNDO_MAX {
            self.undo.pop_front();
        }
        self.undo.push_back(step);
    }

    pub fn store(&self) -> MutexGuard<'_, Box<dyn Store>> {
        lock(&self.store)
    }
}

/// The most images whose reading the engine keeps.
pub const READINGS_MAX: usize = 4;

#[derive(Default)]
pub struct Caches {
    pub readings: VecDeque<(Digest, Arc<Reading>)>,
    pub advising: Option<crate::advice::Advising>,
    /// The readings made so far, on any thread.
    pub readings_made: Arc<std::sync::atomic::AtomicU64>,
    pub catalog: Catalog,
    pub finder: Finder,
    pub findings: Option<(Digest, u64, Arc<Vec<Finding>>)>,
    pub relations: Option<(Digest, Arc<Vec<oxabl_schema_api::Relation>>)>,
    pub history: Option<(u64, Arc<Vec<Telemetry>>)>,
}

pub struct SchemaSide {
    pub shared: Arc<Shared>,
    pub shelf: Box<dyn Shelf>,
    pub work: Option<Work>,
    pub revision: u64,
    pub measures: u64,
    pub caches: Caches,
    /// The schema of the database, while a command that needs it runs.
    pub database: Option<Image>,
    pub saving: crate::project::Saving,
    pub notes: crate::edits::Notes,
}

pub fn storage(error: StoreError) -> Failure {
    match error {
        StoreError::Io(message) | StoreError::Cut(message) => {
            Failure::new(FailureKind::Storage, message)
        }
        StoreError::Exists(_) => Failure::new(FailureKind::Exists, error.to_string()),
        StoreError::NotAProject => {
            Failure::new(FailureKind::Invalid, "This file is not a project.")
        }
        StoreError::TooNew => Failure::new(
            FailureKind::Storage,
            "A newer version of the app wrote this project.",
        ),
        StoreError::Damaged(message) => Failure::new(
            FailureKind::Storage,
            format!("The project file is damaged: {message}"),
        ),
        StoreError::NoVersion(version) => Failure::new(
            FailureKind::NotFound,
            format!("There is no version {}.", version.0),
        ),
        StoreError::Locked => Failure::new(
            FailureKind::Storage,
            "Another window has this project open.",
        ),
        StoreError::Limit(_) => Failure::new(FailureKind::Storage, error.to_string()),
    }
}

pub fn no_project() -> Failure {
    Failure::new(FailureKind::NoProject, "Open a project first.")
}

impl SchemaSide {
    pub fn new(shared: Arc<Shared>, shelf: Box<dyn Shelf>) -> SchemaSide {
        SchemaSide {
            shared,
            shelf,
            work: None,
            revision: 0,
            measures: 0,
            caches: Caches::default(),
            database: None,
            saving: crate::project::Saving::default(),
            notes: crate::edits::Notes::default(),
        }
    }

    pub fn run(&mut self, job: SchemaJob, cancel: &Cancel, events: &mut Vec<Event>) -> Step {
        if cancel.is_cancelled() {
            return Step::Done(Err(Failure::new(FailureKind::Cancelled, "Cancelled.")));
        }
        let (command, answer) = match job {
            SchemaJob::Command(command) => {
                let answer = self.command(&command, events);
                (command, answer)
            }
            SchemaJob::WithDatabase(command, dumped) => {
                let (image, note) = *dumped;
                self.database = Some(image);
                self.notes.database = note;
                let answer = self.command(&command, events);
                self.database = None;
                self.notes.database = None;
                (command, answer)
            }
            SchemaJob::Measured(telemetry) => {
                return Step::Done(self.measured(*telemetry, events));
            }
        };
        match answer {
            Ok(reply) => Step::Done(Ok(reply)),
            Err(Miss::Failure(failure)) => Step::Done(Err(failure)),
            Err(Miss::Step(job)) => Step::Database(*job),
            Err(Miss::Database) => Step::Database(DatabaseJob::Dump(command)),
        }
    }

    fn command(&mut self, command: &Command, events: &mut Vec<Event>) -> Answer {
        match command {
            Command::CreateProject { path, df } => self.create(path, df.as_deref(), events),
            Command::OpenProject { path } => self.open(path, events),
            Command::CloseProject => self.close(events),
            Command::GiveUpChanges => Ok(self.give_up()),
            Command::Project => Ok(Reply::Project(self.project())),
            Command::Summary { version } => self.summary(version),
            Command::Table { version, name } => self.table(version, name),
            Command::Find { text, limit } => self.find(text, *limit),
            Command::Relations { table } => self.relations(table.as_deref()),
            Command::Edit { edits } => self.edit(edits, events),
            Command::Undo => self.undo(events),
            Command::Redo => self.redo(events),
            Command::Discard => self.discard(events),
            Command::DiscardChange { object, renames } => {
                self.discard_change(object, renames, events)
            }
            Command::ImportDf { path, mode } => self.import_df(path, *mode, events),
            Command::ImportDatabase => self.import_database(events),
            Command::ExportDf { version, path } => self.export_df(version, path),
            Command::ExportReport {
                version,
                path,
                findings,
            } => self.export_report(version, path, *findings),
            Command::Commit { message, tag } => self.commit(message, tag.as_deref(), events),
            Command::Versions => Ok(Reply::Versions(self.work()?.store().versions())),
            Command::ObjectHistory {
                object,
                before,
                limit,
            } => self.object_history(object, *before, *limit),
            Command::ConnectionState => Ok(Reply::ConnectionState(self.shared.state())),
            Command::Tag { version, tag } => self.tag(*version, tag, events),
            Command::Restore { version } => self.restore(*version, events),
            Command::Compare { from, to, renames } => self.compare(from, to, renames),
            _ => self.review(command, events),
        }
    }

    fn run_migration(&mut self, command: &Command) -> Answer {
        match command {
            Command::SimulateMigration {
                version,
                run_scripts,
                scripts,
                plan,
            } => self.simulate(
                *version,
                run_scripts.then_some(scripts.as_deref()),
                plan.as_deref(),
            ),
            Command::ApplyMigration {
                version,
                confirm,
                script_ran,
                plan,
            } => self.apply(
                *version,
                confirm,
                Agreed {
                    script_ran: *script_ran,
                    plan: plan.as_deref(),
                    foreign: true,
                },
            ),
            Command::ApplyGeneratedMigration {
                version,
                confirm,
                script_ran,
                plan,
            } => self.apply(
                *version,
                confirm,
                Agreed {
                    script_ran: *script_ran,
                    plan: plan.as_deref(),
                    foreign: false,
                },
            ),
            _ => Err(Failure::new(FailureKind::Invalid, "This command is not ready.").into()),
        }
    }

    fn review(&mut self, command: &Command, events: &mut Vec<Event>) -> Answer {
        match command {
            Command::PlanMigration { from, to, renames } => self.plan(from, to, renames),
            Command::SaveMigration {
                version,
                scripts,
                renames,
            } => self.save_migration(*version, scripts.as_deref(), renames.as_deref(), events),
            Command::Migration { version } => self.migration(*version),
            Command::ExportMigration { version, directory } => {
                self.export_migration(*version, directory)
            }
            Command::ExportPlan {
                from,
                to,
                renames,
                directory,
            } => self.export_plan(from, to, renames, directory),
            Command::EndApply { version, confirm } => self.end_apply(*version, confirm),
            Command::ReplaceConnection { name, connection } => {
                connections::replace(&self.shared, name, connection.clone()).map_err(Into::into)
            }
            Command::Findings => Ok(Reply::Findings(self.findings()?.to_vec())),
            Command::Fix { code, object } => self.fix(code, object, events),
            Command::Forecasts => self.forecasts(),
            Command::History { limit } => self.history(*limit),
            Command::StoreStats => Ok(Reply::StoreStats(self.work()?.store().stats())),
            Command::Applied => {
                let applied = self.work()?.store().applied().map_err(storage)?;
                let saved = self.shared.world().saved().map_err(connections::world)?;
                Ok(Reply::Applied(crate::connections::by_connection(
                    &saved, applied,
                )))
            }
            _ => self.run_migration(command),
        }
    }

    pub fn work(&self) -> Result<&Work, Failure> {
        self.work.as_ref().ok_or_else(no_project)
    }

    pub fn work_mut(&mut self) -> Result<&mut Work, Failure> {
        self.work.as_mut().ok_or_else(no_project)
    }

    pub fn changed(&mut self, events: &mut Vec<Event>) {
        self.revision += 1;
        events.push(Event::ProjectChanged {
            revision: self.revision,
        });
    }

    /// The image of a version, from one place for every command.
    pub fn resolve(&mut self, version: &VersionRef) -> Result<Image, Miss> {
        match version {
            VersionRef::Empty => Ok(Image::default()),
            VersionRef::Draft => Ok(self.work()?.draft.clone()),
            VersionRef::Head => {
                let work = self.work()?;
                if work.head.is_none() {
                    return Err(
                        Failure::new(FailureKind::NotFound, "There is no version yet.").into(),
                    );
                }
                Ok(work.head_image.clone())
            }
            VersionRef::Version(id) => Ok(self.version_image(*id)?),
            VersionRef::Tag(tag) => {
                let id = self.tagged(tag)?;
                Ok(self.version_image(id)?)
            }
            VersionRef::Database => self.database.clone().ok_or(Miss::Database),
            VersionRef::File(path) => {
                let (image, note) = self.read_df(path)?;
                self.notes.add_file(note);
                Ok(image)
            }
        }
    }

    pub fn tagged(&self, tag: &str) -> Result<VersionId, Failure> {
        self.work()?
            .store()
            .versions()
            .into_iter()
            .find(|info| info.tags.iter().any(|t| t == tag))
            .map(|info| info.id)
            .ok_or_else(|| Failure::new(FailureKind::NotFound, format!("There is no tag {tag}.")))
    }

    pub fn version_image(&mut self, id: VersionId) -> Result<Image, Failure> {
        let work = self.work_mut()?;
        if work.head == Some(id) {
            return Ok(work.head_image.clone());
        }
        if let Some(image) = work.versions.get(&id) {
            return Ok(image.clone());
        }
        let image = work.store().image(id).map_err(storage)?;
        if work.versions.len() >= VERSIONS_CACHED_MAX {
            work.versions.clear();
        }
        work.versions.insert(id, image.clone());
        Ok(image)
    }

    /// Reads a whole `.df` file, and says what the image does not keep of it. A
    /// file that the app cannot read whole is refused, so that no object is left
    /// out without a word.
    pub fn read_df(&self, path: &str) -> Result<(Image, Option<String>), Failure> {
        let (image, read) = self.load_df(path)?;
        let note = not_kept_sentence(&image.not_kept(&read.text));
        Ok((image, joined([read.guessed, note])))
    }

    /// Reads a whole `.df` file, with its text. A file that the app cannot read whole is refused.
    pub fn load_df(&self, path: &str) -> Result<(Image, Decoded), Failure> {
        let read = self.read_file(path)?;
        let loaded = Image::from_df(&read.text)
            .map_err(|error| Failure::new(FailureKind::Invalid, error.to_string()))?;
        if loaded.problems.is_empty() {
            return Ok((read_as(loaded.image, &read), read));
        }
        let shown: Vec<&str> = loaded
            .problems
            .iter()
            .take(PROBLEMS_SHOWN_MAX)
            .map(String::as_str)
            .collect();
        let more = loaded.problems.len() - shown.len();
        let mut message = format!("The file has an error: {}", shown.join(" "));
        if more > 0 {
            message.push_str(&format!(" And {more} more."));
        }
        Err(Failure::new(FailureKind::Invalid, message))
    }

    pub fn read_file(&self, path: &str) -> Result<Decoded, Failure> {
        let bytes = self
            .shared
            .world()
            .read(std::path::Path::new(path))
            .map_err(|message| Failure::new(FailureKind::NotFound, message))?;
        crate::codepage::decode(&bytes)
    }

    /// The reading of an image, kept by its digest.
    pub fn reading(&mut self, image: &Image) -> Arc<Reading> {
        let digest = image.digest();
        let readings = &mut self.caches.readings;
        if let Some((_, reading)) = readings.iter().find(|(d, _)| *d == digest) {
            return Arc::clone(reading);
        }
        self.caches
            .readings_made
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reading = Arc::new(match readings.back() {
            Some((_, base)) => base.updated(image),
            None => Reading::new(image),
        });
        if readings.len() >= READINGS_MAX {
            readings.pop_front();
        }
        readings.push_back((digest, Arc::clone(&reading)));
        reading
    }

    pub fn draft_unsaved(&self) -> bool {
        self.work.as_ref().is_some_and(|work| work.unsaved)
    }

    pub fn save_draft(&mut self) -> Result<(), Failure> {
        let Some(work) = self.work.as_mut() else {
            return Ok(());
        };
        if !work.unsaved {
            return Ok(());
        }
        let draft = (work.draft != work.head_image).then_some(&work.draft);
        work.store().save_draft(draft).map_err(storage)?;
        work.unsaved = false;
        Ok(())
    }

    fn measured(
        &mut self,
        telemetry: Telemetry,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        if let Some(work) = self.work.as_mut() {
            work.store().record(&telemetry).map_err(storage)?;
            self.measures += 1;
        }
        events.push(Event::Measured);
        Ok(Reply::Telemetry(Box::new(telemetry)))
    }
}
