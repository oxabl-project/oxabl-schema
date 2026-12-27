//! A seeded run of random commands over a world, a shelf and a database that
//! fail at random, checked against a simple model. The project files lie on a
//! simulated disk that fills up and fails to sync.
//!
//! `OXS_SEED` runs one seed, `OXS_SEEDS` runs that many, `OXS_STEPS` sets the
//! commands of each run.

mod common;
mod simulation_disk;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use common::Must;
use oxabl_schema_api::{
    Access, AppliedMigration, AttributeEdit, Command, Connection, ConnectionState, DatabaseFacts,
    Edit, Failure, FailureKind, ObjectKind, ObjectName, Reply, RowPage, RowQuery, ScriptRun,
    SearchQuery, SearchResult, Telemetry, VersionId, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, Rng};
use oxabl_schema_engine::{Engine, MemoryShelf, Parts, codepage};
use oxabl_schema_image::Image;
use oxabl_schema_link::{Cancel, Dialer, Link, LinkError, Storage};
use oxabl_schema_store::{NewVersion, Shelf, Store, StoreError, StoredMigration};
use simulation_disk::DiskShelf;

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");
const PROJECT: &str = "sim.oxs";
const DRAFT: &str = "draft.df";
const DEFAULT_SEEDS: u64 = 8;
const DEFAULT_STEPS: u64 = 200;

/// Chance of a fault in a thousand.
const FAULT_PER_MILLE: u64 = 60;

/// The random source of faults. No fault comes before it is armed.
struct Faults {
    rng: Rng,
    armed: bool,
}

type Dice = Arc<Mutex<Faults>>;

fn roll(dice: &Dice, per_mille: u64) -> bool {
    let mut faults = dice.lock().unwrap_or_else(PoisonError::into_inner);
    faults.armed && faults.rng.below(1_000) < per_mille
}

struct FaultyShelf {
    inner: DiskShelf,
    dice: Dice,
}

struct FaultyStore {
    inner: Box<dyn Store>,
    dice: Dice,
}

fn io_fault(dice: &Dice) -> Result<(), StoreError> {
    if roll(dice, FAULT_PER_MILLE) {
        return Err(StoreError::Io("The disk said no.".into()));
    }
    Ok(())
}

impl Shelf for FaultyShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let inner = self.inner.create(path)?;
        Ok(Box::new(FaultyStore {
            inner,
            dice: Arc::clone(&self.dice),
        }))
    }

    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError> {
        self.inner.discard(path, store)
    }

    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        io_fault(&self.dice)?;
        let inner = self.inner.open(path)?;
        Ok(Box::new(FaultyStore {
            inner,
            dice: Arc::clone(&self.dice),
        }))
    }
}

impl Store for FaultyStore {
    fn versions(&self) -> Vec<oxabl_schema_api::VersionInfo> {
        self.inner.versions()
    }
    fn head(&self) -> Option<VersionId> {
        self.inner.head()
    }
    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        io_fault(&self.dice)?;
        self.inner.image(version)
    }
    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        io_fault(&self.dice)?;
        self.inner.commit(image, version)
    }
    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        io_fault(&self.dice)?;
        self.inner.tag(version, tag)
    }
    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        io_fault(&self.dice)?;
        self.inner.draft()
    }
    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        io_fault(&self.dice)?;
        self.inner.save_draft(draft)
    }
    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError> {
        self.inner.migration(version)
    }
    fn save_migration(
        &mut self,
        version: VersionId,
        m: &StoredMigration,
    ) -> Result<(), StoreError> {
        io_fault(&self.dice)?;
        self.inner.save_migration(version, m)
    }
    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError> {
        io_fault(&self.dice)?;
        self.inner.record(telemetry)
    }
    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError> {
        self.inner.history(limit)
    }
    fn stats(&self) -> oxabl_schema_api::StoreStats {
        self.inner.stats()
    }
    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError> {
        io_fault(&self.dice)?;
        self.inner.record_applied(applied)
    }
    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError> {
        self.inner.applied()
    }
}

/// A database whose schema is an image.
struct SimDialer {
    schema: Arc<Mutex<Image>>,
    dice: Dice,
}

struct SimLink {
    schema: Arc<Mutex<Image>>,
    dice: Dice,
    facts: DatabaseFacts,
    lost: bool,
}

impl Dialer for SimDialer {
    fn dial(&self, _: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        if cancel.is_cancelled() {
            return Err(LinkError::Cancelled);
        }
        if roll(&self.dice, FAULT_PER_MILLE) {
            return Err(LinkError::Start("The runtime did not start.".into()));
        }
        Ok(Box::new(SimLink {
            schema: Arc::clone(&self.schema),
            dice: Arc::clone(&self.dice),
            facts: DatabaseFacts {
                logical_name: "sim".into(),
                ..DatabaseFacts::default()
            },
            lost: false,
        }))
    }

    fn dial_scratch(&self, c: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        let link = SimLink {
            schema: Arc::new(Mutex::new(Image::default())),
            dice: Arc::clone(&self.dice),
            facts: DatabaseFacts::default(),
            lost: false,
        };
        self.dial(c, cancel)
            .map(|_| Box::new(link) as Box<dyn Link>)
    }
}

impl SimLink {
    /// Fails now and then: a lost link, a refusal or a cancel.
    fn fault(&mut self) -> Result<(), LinkError> {
        if self.lost {
            return Err(LinkError::Lost("The runtime ended.".into()));
        }
        let pick = {
            let mut faults = self.dice.lock().unwrap_or_else(PoisonError::into_inner);
            if faults.armed {
                faults.rng.below(1_000)
            } else {
                1_000
            }
        };
        match pick {
            0..20 => {
                self.lost = true;
                Err(LinkError::Lost("The runtime ended.".into()))
            }
            20..40 => Err(LinkError::Refused("The database refused.".into())),
            40..50 => Err(LinkError::Cancelled),
            _ => Ok(()),
        }
    }
}

/// The areas of the tables and indexes that were there before a load, which
/// OpenEdge keeps when a `.df` names others.
fn kept_areas(before: &Image, after: Image) -> Image {
    let mut edits = Vec::new();
    let area = |changes: &[oxabl_schema_api::AttributeChange]| {
        changes
            .iter()
            .find(|c| c.keyword == "AREA" && c.old.is_some() && c.new.is_some())
            .and_then(|c| c.old.clone())
    };
    for change in oxabl_schema_migrate::changes(before, &after, &[]).objects {
        if change.kind.is_some() || change.object.kind != ObjectKind::Table {
            continue;
        }
        let table = change.object.name.clone();
        if let Some(old) = area(&change.attributes) {
            edits.push(area_edit(oxabl_schema::ObjectRef::table(&table), &old));
        }
        for member in change
            .members
            .iter()
            .filter(|m| m.object.kind == ObjectKind::Index)
        {
            if member.kind.is_none() || member.kind == Some(oxabl_schema_api::ChangeKind::Changed) {
                if let Some(old) = area(&member.attributes) {
                    let index = oxabl_schema::ObjectRef::index(&table, &member.object.name);
                    edits.push(area_edit(index, &old));
                }
            }
        }
    }
    if edits.is_empty() {
        return after;
    }
    after.edit(&edits).unwrap_or(after)
}

fn area_edit(object: oxabl_schema::ObjectRef, area: &str) -> oxabl_schema::DfEdit {
    oxabl_schema::DfEdit::SetAttribute {
        object,
        attribute: oxabl_schema::AttrText {
            keyword: "AREA".into(),
            value: Some(format!("\"{}\"", area.trim_matches('"'))),
        },
    }
}

/// Makes the type changes of `UPDATE FIELD … AS`, which the loader of the
/// simulated database leaves out and OpenEdge makes.
fn retyped(mut image: Image, df: &str) -> Result<Image, LinkError> {
    for line in df.lines().filter(|line| line.starts_with("UPDATE FIELD ")) {
        let parts: Vec<&str> = line.split('"').collect();
        let Some(data_type) = parts
            .get(4)
            .and_then(|rest| rest.trim().strip_prefix("AS "))
        else {
            continue;
        };
        let field = oxabl_schema::ObjectRef::field(parts[3], parts[1]);
        image = image
            .set_type(&field, data_type.trim())
            .map_err(|problem| LinkError::Refused(problem.to_string()))?;
    }
    Ok(image)
}

impl Link for SimLink {
    fn facts(&self) -> &DatabaseFacts {
        &self.facts
    }
    fn dump(&mut self, _: &Cancel) -> Result<String, LinkError> {
        self.fault()?;
        Ok(self
            .schema
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_df())
    }
    fn rows(&mut self, query: &RowQuery, _: &Cancel) -> Result<RowPage, LinkError> {
        self.fault()?;
        Ok(RowPage {
            fields: query.fields.clone(),
            ..RowPage::default()
        })
    }
    fn search(&mut self, _: &SearchQuery, _: &Cancel) -> Result<SearchResult, LinkError> {
        self.fault()?;
        Ok(SearchResult::default())
    }
    fn measure(&mut self, _: &Cancel) -> Result<Telemetry, LinkError> {
        self.fault()?;
        Ok(Telemetry {
            uptime_s: 1,
            ..Telemetry::default()
        })
    }
    fn load(&mut self, df: &str, _: &Cancel) -> Result<(), LinkError> {
        self.fault()?;
        let mut schema = self.schema.lock().unwrap_or_else(PoisonError::into_inner);
        let loaded = schema
            .apply_df(df)
            .map_err(|e| LinkError::Refused(e.to_string()))?;
        let kept = kept_areas(&schema, retyped(loaded.image, df)?);
        *schema = kept;
        drop(schema);
        if roll(&self.dice, FAULT_PER_MILLE / 2) {
            self.lost = true;
            return Err(LinkError::Lost("The runtime ended after the load.".into()));
        }
        Ok(())
    }
    fn activate_index(
        &mut self,
        table: &str,
        index: &str,
        _: &Cancel,
    ) -> Result<Storage, LinkError> {
        self.fault()?;
        let mut schema = self.schema.lock().unwrap_or_else(PoisonError::into_inner);
        let edit = oxabl_schema::DfEdit::RemoveAttribute {
            object: oxabl_schema::ObjectRef::index(table, index),
            keyword: "INACTIVE".into(),
        };
        if let Ok(edited) = schema.edit(&[edit]) {
            *schema = edited;
        }
        Ok(Storage::Done)
    }
    fn move_to_area(
        &mut self,
        table: &str,
        index: Option<&str>,
        area: &str,
        _: &Cancel,
    ) -> Result<Storage, LinkError> {
        self.fault()?;
        let object = index.map_or_else(
            || oxabl_schema::ObjectRef::table(table),
            |index| oxabl_schema::ObjectRef::index(table, index),
        );
        let mut schema = self.schema.lock().unwrap_or_else(PoisonError::into_inner);
        let moved = schema
            .edit(&[area_edit(object, area)])
            .map_err(|problem| LinkError::Refused(problem.to_string()))?;
        *schema = moved;
        Ok(Storage::Done)
    }
    fn run(&mut self, _: &str, _: &Cancel) -> Result<ScriptRun, LinkError> {
        self.fault()?;
        Ok(ScriptRun {
            passed: true,
            output: String::new(),
            elapsed_ms: 0,
        })
    }
}

/// How a project that cannot be saved refuses to close.
const NOT_SAVED: &str = "Your changes could not be saved.";

/// What the engine should hold, as the bytes of exported drafts.
#[derive(Default)]
struct Model {
    open: bool,
    draft: Vec<u8>,
    undo: Vec<Vec<u8>>,
    redo: Vec<Vec<u8>>,
    versions: Vec<Vec<u8>>,
    revision: u64,
    /// The version whose apply stopped in the middle.
    stopped: Option<VersionId>,
    /// The working copy as the project file has it.
    saved: Vec<u8>,
    /// The working copy that the person gave up: a close of it goes on even
    /// when it cannot be saved.
    agreed: Option<Vec<u8>>,
    /// Whether the working copy of the closed project may be lost.
    lost: bool,
}

struct Sim {
    engine: Engine,
    world: MemoryWorld,
    rng: Rng,
    model: Model,
    database: Arc<Mutex<Image>>,
    names: Vec<(String, Vec<String>)>,
    dice: Dice,
    shelf: DiskShelf,
}

fn sports() -> Image {
    Image::from_df(SPORTS).must().image
}

impl Sim {
    fn new(seed: u64) -> Sim {
        let world = MemoryWorld::new();
        world.put("sports.df", SPORTS.as_bytes());
        let dice = Arc::new(Mutex::new(Faults {
            rng: Rng::new(seed.wrapping_mul(31)),
            armed: false,
        }));
        let database = Arc::new(Mutex::new(sports()));
        let shelf = DiskShelf::new(&dice);
        let parts = Parts {
            world: Box::new(world.clone()),
            shelf: Box::new(FaultyShelf {
                inner: shelf.clone(),
                dice: Arc::clone(&dice),
            }),
            dialer: Box::new(SimDialer {
                schema: Arc::clone(&database),
                dice: Arc::clone(&dice),
            }),
        };
        let connection = Connection {
            name: "dev".into(),
            command: vec!["run".into()],
            access: Access::Develop,
            ..Connection::default()
        };
        oxabl_schema_engine::World::save_connections(&world, &[connection]).must();
        let mut sim = Sim {
            engine: Engine::new(parts),
            world,
            rng: Rng::new(seed),
            model: Model::default(),
            database,
            names: Vec::new(),
            dice: Arc::clone(&dice),
            shelf,
        };
        sim.start();
        dice.lock().unwrap_or_else(PoisonError::into_inner).armed = true;
        sim
    }

    fn run(&mut self, command: Command) -> Result<Reply, Failure> {
        let mut events = Vec::new();
        let result = self
            .engine
            .run(command.clone(), &Cancel::default(), &mut events);
        if let Err(failure) = &result {
            assert!(
                !failure.message.contains("went wrong"),
                "{command:?} panicked"
            );
        }
        result
    }

    fn start(&mut self) {
        let create = Command::CreateProject {
            path: PROJECT.into(),
            df: Some("sports.df".into()),
        };
        self.run(create).must();
        self.model.open = true;
        self.model.draft = self.draft();
        self.model.saved = self.model.draft.clone();
        self.model.versions.push(self.model.draft.clone());
        self.refresh_names();
    }

    /// The bytes of the working copy.
    fn draft(&mut self) -> Vec<u8> {
        let export = Command::ExportDf {
            version: VersionRef::Draft,
            path: DRAFT.into(),
        };
        self.run(export).must();
        self.world.get(DRAFT).must()
    }

    fn refresh_names(&mut self) {
        let Ok(Reply::Summary(summary)) = self.run(Command::Summary {
            version: VersionRef::Draft,
        }) else {
            panic!("a summary")
        };
        self.names.clear();
        for table in summary.tables.iter().take(8) {
            let view = self.run(Command::Table {
                version: VersionRef::Draft,
                name: table.name.clone(),
            });
            if let Ok(Reply::Table(view)) = view {
                self.names.push((
                    view.name.clone(),
                    view.fields.iter().map(|f| f.name.clone()).collect(),
                ));
            }
        }
    }

    fn pick(&mut self, n: usize) -> usize {
        usize::try_from(self.rng.below(n.max(1) as u64)).must()
    }

    fn field(&mut self) -> ObjectName {
        let at = self.pick(self.names.len());
        let Some((table, fields)) = self.names.get(at).cloned() else {
            return ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: "none".into(),
            };
        };
        let name = fields
            .get(self.pick(fields.len()))
            .cloned()
            .unwrap_or_default();
        ObjectName {
            kind: ObjectKind::Field,
            table: Some(table),
            name,
        }
    }

    fn edit(&mut self) -> Command {
        let object = self.field();
        let n = self.rng.below(100);
        let table = object.table.clone().unwrap_or_default();
        let edit = match self.rng.below(8) {
            6 => Edit::Add {
                df: format!(
                    "ADD INDEX \"ix{n}\" ON \"{table}\"\n  AREA \"Data\"\n  INDEX-FIELD \"{}\" ASCENDING\n\n",
                    object.name
                ),
            },
            7 => Edit::Set {
                object: ObjectName {
                    kind: ObjectKind::Table,
                    table: None,
                    name: table,
                },
                attribute: AttributeEdit {
                    keyword: "AREA".into(),
                    value: Some(format!("Alt {}", n % 2)),
                },
            },
            0 => Edit::Rename {
                object,
                new_name: format!("f{n}"),
            },
            1 => Edit::Remove { object },
            2 => Edit::Add {
                df: format!("ADD TABLE \"t{n}\"\n  AREA \"Data\"\n\n"),
            },
            3 => Edit::Unset {
                object,
                keyword: "LABEL".into(),
            },
            4 => Edit::SetType {
                object,
                data_type: ["int64", "integer", "decimal", "character", "logical"]
                    [usize::try_from(n % 5).must()]
                .into(),
            },
            _ => Edit::Set {
                object,
                attribute: AttributeEdit {
                    keyword: "LABEL".into(),
                    value: Some(format!("L {n}")),
                },
            },
        };
        Command::Edit { edits: vec![edit] }
    }

    fn version(&mut self) -> VersionId {
        let count = self.model.versions.len().max(1);
        VersionId(u32::try_from(self.pick(count + 1) + 1).must())
    }

    fn step(&mut self) {
        let choice = self.rng.below(24);
        if !self.model.open {
            self.reopen();
            return;
        }
        match choice {
            0..=5 => self.change(),
            6 => self.undo_redo(Command::Undo),
            7 => self.undo_redo(Command::Redo),
            8 => self.commit(),
            9 => self.restore(),
            10 => self.compare(),
            11 => self.round_trip(),
            12 => self.close(),
            13 => self.database(),
            14 => self.import_database(),
            15 => self.discard(),
            16..=18 => self.apply(),
            19 => self.create(),
            20 => self.simulate_or_drift(),
            21 => self.save_migration(),
            _ => self.read(),
        }
        self.check_project();
    }

    /// An edit: on success the draft is new and the old one is one undo away.
    fn change(&mut self) {
        let command = self.edit();
        let before = self.model.draft.clone();
        match self.run(command) {
            Ok(_) => {
                let after = self.draft();
                if after != before {
                    self.model.undo.push(before);
                    self.model.redo.clear();
                }
                self.model.draft = after;
                self.refresh_names();
            }
            Err(_) => assert_eq!(self.draft(), before, "a failed edit changed the draft"),
        }
    }

    fn undo_redo(&mut self, command: Command) {
        let undo = command == Command::Undo;
        let result = self.run(command);
        let (from, to) = if undo {
            (&mut self.model.undo, &mut self.model.redo)
        } else {
            (&mut self.model.redo, &mut self.model.undo)
        };
        match (result, from.pop()) {
            (Ok(_), Some(wanted)) => {
                to.push(std::mem::replace(&mut self.model.draft, wanted));
            }
            (Err(_), None) => {}
            (result, wanted) => panic!(
                "undo or redo: {result:?} with a model step {}",
                wanted.is_some()
            ),
        }
        assert_eq!(self.draft(), self.model.draft, "undo or redo is not exact");
        self.refresh_names();
    }

    fn commit(&mut self) {
        let tag = match self.rng.below(6) {
            0..=2 => None,
            3 => Some("x".repeat(300)),
            n => Some(format!("t{n}")),
        };
        let unchanged = self.model.versions.last() == Some(&self.model.draft);
        let bad_tag = tag.as_ref().is_some_and(|tag| tag.len() > 256);
        match self.run(Command::Commit {
            message: "step".into(),
            tag,
        }) {
            Ok(Reply::Committed(id)) => {
                assert!(
                    !unchanged && !bad_tag,
                    "a commit of nothing or with a bad tag"
                );
                self.model.versions.push(self.model.draft.clone());
                self.model.saved = self.model.draft.clone();
                self.model.agreed = None;
                assert_eq!(id.0 as usize, self.model.versions.len());
            }
            Ok(other) => panic!("commit answered {other:?}"),
            Err(failure) => assert!(
                unchanged || bad_tag || failure.kind == FailureKind::Storage,
                "a commit failed: {failure}"
            ),
        }
        let Ok(Reply::Versions(list)) = self.run(Command::Versions) else {
            panic!("versions")
        };
        assert_eq!(
            list.len(),
            self.model.versions.len(),
            "a failed commit made a version"
        );
    }

    fn restore(&mut self) {
        let version = self.version();
        let before = self.model.draft.clone();
        match self.run(Command::Restore { version }) {
            Ok(_) => {
                let wanted = self.model.versions[version.0 as usize - 1].clone();
                if wanted != before {
                    self.model.undo.push(before);
                    self.model.redo.clear();
                }
                self.model.draft = wanted;
                assert_eq!(
                    self.draft(),
                    self.model.draft,
                    "restore is not the committed draft"
                );
                self.refresh_names();
            }
            Err(_) => assert_eq!(self.draft(), before),
        }
    }

    fn compare(&mut self) {
        let (a, b) = (self.version(), self.version());
        let compare = Command::Compare {
            from: VersionRef::Version(a),
            to: VersionRef::Version(b),
            renames: Vec::new(),
        };
        if let Ok(Reply::Changes(changes)) = self.run(compare) {
            let texts = &self.model.versions;
            let same = texts[a.0 as usize - 1] == texts[b.0 as usize - 1];
            assert_eq!(changes.objects.is_empty(), same, "compare {a:?} {b:?}");
        }
    }

    /// Imports the exported draft: nothing changes.
    fn round_trip(&mut self) {
        let before = self.draft();
        self.world.put("again.df", &before);
        let result = self.run(Command::ImportDf {
            path: "again.df".into(),
            mode: oxabl_schema_api::ImportMode::Ask,
        });
        assert!(result.is_ok(), "import of an export failed: {result:?}");
        assert_eq!(self.draft(), before, "import(export(x)) is not x");
    }

    /// A close that could not save is refused every time, until the person
    /// gives the working copy up.
    fn close(&mut self) {
        match self.run(Command::CloseProject) {
            Ok(_) => self.left(),
            Err(failure) => {
                assert_eq!(failure.kind, FailureKind::Storage, "{failure}");
                if self.rng.below(2) == 0 {
                    self.run(Command::GiveUpChanges).must();
                    self.model.agreed = Some(self.model.draft.clone());
                    self.run(Command::CloseProject).must();
                    self.left();
                }
            }
        }
    }
    /// The project closed: its working copy was saved, or it may be lost when
    /// the person gave it up.
    fn left(&mut self) {
        self.model.open = false;
        self.model.undo.clear();
        self.model.redo.clear();
        if self.model.agreed.take().as_ref() == Some(&self.model.draft) {
            self.model.lost = true;
        } else {
            self.model.saved = self.model.draft.clone();
        }
    }
    fn reopen(&mut self) {
        if self
            .run(Command::OpenProject {
                path: PROJECT.into(),
            })
            .is_ok()
        {
            self.model.open = true;
            let draft = self.draft();
            let kept = draft == self.model.draft || (self.model.lost && draft == self.model.saved);
            assert!(kept, "the draft was not kept");
            self.model.draft = draft;
            self.model.saved = self.model.draft.clone();
            self.model.lost = false;
            self.check_project();
        }
    }

    fn database(&mut self) {
        let command = match self.rng.below(6) {
            0 => Command::Connect { name: "dev".into() },
            1 => Command::Disconnect,
            2 => Command::Measure,
            3 => Command::Rows {
                query: RowQuery {
                    table: "Customer".into(),
                    limit: 10,
                    ..RowQuery::default()
                },
            },
            4 => Command::History { limit: 5 },
            _ => Command::ConnectionState,
        };
        let before = self.model.draft.clone();
        let answer = self.run(command);
        if let Err(failure) = &answer {
            assert_ne!(failure.kind, FailureKind::Invalid, "{failure}");
        }
        assert_eq!(self.draft(), before, "a database command changed the draft");
    }

    fn import_database(&mut self) {
        let before = self.model.draft.clone();
        match self.run(Command::ImportDatabase) {
            Ok(_) => {
                let image = self
                    .database
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                let wanted = codepage::encode(&image.to_df(), image.codepage()).must();
                assert_eq!(self.draft(), wanted, "the draft is not the database");
                if wanted != before {
                    self.model.undo.push(before);
                    self.model.redo.clear();
                }
                self.model.draft = wanted;
                self.refresh_names();
            }
            Err(_) => assert_eq!(self.draft(), before),
        }
    }

    fn discard(&mut self) {
        let before = self.model.draft.clone();
        let head = self.model.versions.last().cloned().must();
        self.run(Command::Discard).must();
        if head != before {
            self.model.undo.push(before);
            self.model.redo.clear();
        }
        self.model.draft = head;
        assert_eq!(self.draft(), self.model.draft);
        self.refresh_names();
    }

    fn read(&mut self) {
        let find = Command::Find {
            text: "cu".into(),
            limit: 5,
        };
        assert!(matches!(self.run(find), Ok(Reply::Matches(_))));
        let summary = self.run(Command::Summary {
            version: VersionRef::Head,
        });
        assert!(matches!(summary, Ok(Reply::Summary(_)) | Err(_)));
    }

    fn database_image(&self) -> Image {
        self.database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn version_image(&mut self, version: VersionId) -> Image {
        let export = Command::ExportDf {
            version: VersionRef::Version(version),
            path: "version.df".into(),
        };
        self.run(export).must();
        let file = codepage::decode(&self.world.get("version.df").must()).must();
        Image::from_df(&file.text).must().image
    }

    fn record(&mut self) -> Option<AppliedMigration> {
        let Ok(Reply::Applied(records)) = self.run(Command::Applied) else {
            panic!("the records")
        };
        assert!(records.len() <= 1, "one connection, one record");
        records
            .into_iter()
            .find(|record| record.connection == "dev")
    }

    /// A migration into the database: a passed one leaves it at the version,
    /// a stopped one is recorded, and nothing touches the draft.
    fn apply(&mut self) {
        let count = self.model.versions.len();
        if count < 2 {
            return;
        }
        let next = match self.record() {
            Some(record) if record.done => record.to.0 + 1,
            Some(record) => record.to.0,
            None => 2,
        };
        let version = match self.rng.below(3) {
            0 => VersionId(u32::try_from(self.pick(count - 1) + 2).must()),
            _ => VersionId(next.min(u32::try_from(count).must())),
        };
        self.connected();
        let draft = self.model.draft.clone();
        let answer = self.run(Command::ApplyMigration {
            version,
            confirm: "dev".into(),
            script_ran: None,
            plan: None,
        });
        let record = self.record();
        match answer {
            Ok(Reply::Simulation(simulation)) => {
                let record = record.clone().must();
                assert_eq!(record.done, simulation.passed);
                let stopped_at = simulation.steps.last().and_then(|step| step.version);
                let wanted = if simulation.passed {
                    Some(version)
                } else {
                    stopped_at
                };
                assert_eq!(
                    Some(record.to),
                    wanted,
                    "the record is not of the last version that ran"
                );
                let last: Vec<_> = simulation
                    .steps
                    .iter()
                    .filter(|step| step.version == Some(record.to))
                    .cloned()
                    .collect();
                assert_eq!(record.steps, last);
                assert!(simulation.steps.iter().all(|step| step.version.is_some()));
                if simulation.passed {
                    self.check_database(version);
                }
            }
            Ok(other) => panic!("apply answered {other:?}"),
            Err(failure) => assert!(
                !matches!(failure.kind, FailureKind::Invalid),
                "apply failed: {failure}"
            ),
        }
        self.model.stopped = record.filter(|r| !r.done).map(|r| r.to);
        assert_eq!(self.draft(), draft, "an apply changed the draft");
    }

    /// Keeps the generated migration of a version, as a person who read it.
    fn save_migration(&mut self) {
        let version = self.version();
        let save = Command::SaveMigration {
            version,
            scripts: Some(Vec::new()),
            renames: Some(Vec::new()),
        };
        if let Err(failure) = self.run(save) {
            assert_ne!(failure.kind, FailureKind::Invalid, "{failure}");
        }
    }

    /// Connects when the database is not connected, which may fail.
    fn connected(&mut self) {
        let state = self.run(Command::ConnectionState);
        if !matches!(
            state,
            Ok(Reply::ConnectionState(ConnectionState::Connected { .. }))
        ) {
            let answer = self.run(Command::Connect { name: "dev".into() });
            if let Err(failure) = answer {
                assert_ne!(failure.kind, FailureKind::Invalid, "{failure}");
            }
        }
    }

    fn check_database(&mut self, version: VersionId) {
        let wanted = self.version_image(version);
        let matched = oxabl_schema_engine::database_matches(&self.database_image(), &wanted);
        assert!(
            matched.is_ok(),
            "the database is not at version {}: {matched:?}",
            version.0
        );
    }

    /// A schema that changes outside the app stops the next apply.
    fn simulate_or_drift(&mut self) {
        let count = self.model.versions.len();
        if self.rng.below(2) == 0 || count < 2 {
            let version = VersionId(u32::try_from(self.pick(count) + 1).must());
            let draft = self.model.draft.clone();
            let answer = self.run(Command::SimulateMigration {
                version,
                run_scripts: false,
                scripts: None,
                plan: None,
            });
            if let Err(failure) = answer {
                assert_ne!(failure.kind, FailureKind::Invalid, "{failure}");
            }
            assert_eq!(self.draft(), draft);
            return;
        }
        if self.model.stopped.is_some() {
            return;
        }
        let before = self.database_image();
        let drifted = before
            .apply_df("ADD TABLE \"Drift\"\n  AREA \"Data\"\n\n")
            .must()
            .image;
        *self.database.lock().unwrap_or_else(PoisonError::into_inner) = drifted.clone();
        let version = VersionId(u32::try_from(self.pick(count - 1) + 2).must());
        let answer = self.run(Command::ApplyMigration {
            version,
            confirm: "dev".into(),
            script_ran: None,
            plan: None,
        });
        assert!(
            answer.is_err(),
            "an apply ran over a changed database: {answer:?}"
        );
        assert!(
            self.database_image() == drifted,
            "a refused apply changed the database"
        );
        *self.database.lock().unwrap_or_else(PoisonError::into_inner) = before;
    }

    /// A new project: a failed one leaves no file, and a file that was there stays.
    fn create(&mut self) {
        let path = format!("other{}.oxs", self.rng.below(3));
        let existed = self.shelf.open(Path::new(&path)).is_ok();
        let answer = self.run(Command::CreateProject {
            path: path.clone(),
            df: Some("sports.df".into()),
        });
        let there = self.shelf.open(Path::new(&path)).is_ok() || answer.is_ok();
        assert!(
            !(existed && answer.is_ok()),
            "a project was made over a file"
        );
        assert_eq!(
            there,
            existed || answer.is_ok(),
            "a failed create left a file, or removed one"
        );
        let Ok(Reply::Project(project)) = self.run(Command::Project) else {
            panic!("project")
        };
        if project.is_some_and(|project| project.path == PROJECT) {
            // The project was saved to make way for the new one, which did not come.
            if !answer.is_err_and(|failure| failure.message.starts_with(NOT_SAVED)) {
                self.model.saved = self.model.draft.clone();
            }
            return;
        }
        if answer.is_ok() {
            self.run(Command::CloseProject).must();
        }
        self.left();
    }

    /// With no more faults, a change is saved, and a migration that stopped finishes.
    fn finish(&mut self) {
        self.dice
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .armed = false;
        if !self.model.open {
            self.reopen();
        }
        assert!(self.model.open, "the project does not open again");
        self.save_after_faults();
        self.run(Command::Connect { name: "dev".into() }).must();
        let Some(version) = self.model.stopped else {
            return;
        };
        let answer = self.run(Command::ApplyMigration {
            version,
            confirm: "dev".into(),
            script_ran: Some(false),
            plan: None,
        });
        let Ok(Reply::Simulation(simulation)) = answer else {
            panic!(
                "the apply of version {} did not go on: {answer:?}",
                version.0
            )
        };
        assert!(simulation.passed, "{simulation:?}");
        self.check_database(version);
        assert!(self.record().must().done);
    }

    /// A new change closes and opens again: the store is not left broken.
    fn save_after_faults(&mut self) {
        let table = "ADD TABLE \"AfterFaults\"\n  AREA \"Data\"\n\n".to_string();
        self.run(Command::Edit {
            edits: vec![Edit::Add { df: table }],
        })
        .must();
        self.model.draft = self.draft();
        self.run(Command::CloseProject).must();
        self.left();
        self.reopen();
        assert!(self.model.open, "the project does not open again");
    }
    fn check_project(&mut self) {
        let Ok(Reply::Project(project)) = self.run(Command::Project) else {
            panic!("project")
        };
        let Some(project) = project else {
            assert!(!self.model.open);
            return;
        };
        assert!(
            project.revision >= self.model.revision,
            "the revision went back"
        );
        self.model.revision = project.revision;
        assert_eq!(project.can_undo, !self.model.undo.is_empty());
        assert_eq!(project.can_redo, !self.model.redo.is_empty());
        let clean = self.model.versions.last() == Some(&self.model.draft);
        assert_eq!(
            project.changed_objects == 0,
            clean,
            "the change count is wrong"
        );
    }
}

fn env(name: &str) -> Option<u64> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}

#[test]
fn random_commands_keep_the_invariants() {
    let steps = env("OXS_STEPS").unwrap_or(DEFAULT_STEPS);
    let seeds: Vec<u64> = match env("OXS_SEED") {
        Some(seed) => vec![seed],
        None => (1..=env("OXS_SEEDS").unwrap_or(DEFAULT_SEEDS)).collect(),
    };
    for seed in seeds {
        eprintln!("seed {seed}");
        let mut sim = Sim::new(seed);
        for _ in 0..steps {
            sim.step();
        }
        sim.finish();
    }
}

#[test]
fn a_migration_runs_in_a_test_database_then_in_the_database() {
    let mut sim = Sim::new(0);
    sim.engine = Engine::new(Parts {
        world: Box::new(sim.world.clone()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(SimDialer {
            schema: Arc::clone(&sim.database),
            dice: Arc::new(Mutex::new(Faults {
                rng: Rng::new(0),
                armed: false,
            })),
        }),
    });
    sim.start();
    let label = AttributeEdit {
        keyword: "LABEL".into(),
        value: Some("Buyer".into()),
    };
    let object = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: "Name".into(),
    };
    let edit = Edit::Set {
        object,
        attribute: label,
    };
    commit(&mut sim, edit, "Label");
    let version = VersionId(2);
    let simulate = Command::SimulateMigration {
        version,
        run_scripts: false,
        scripts: None,
        plan: None,
    };
    let not_connected = sim.run(simulate.clone()).unwrap_err();
    assert_eq!(not_connected.kind, FailureKind::NotConnected);
    sim.run(Command::Connect { name: "dev".into() }).unwrap();
    let Ok(Reply::Simulation(simulation)) = sim.run(simulate) else {
        panic!("a simulation")
    };
    assert!(simulation.passed, "{simulation:?}");
    let apply = |confirm: &str| Command::ApplyMigration {
        version,
        confirm: confirm.into(),
        script_ran: None,
        plan: None,
    };
    assert_eq!(
        sim.run(apply("prod")).unwrap_err().kind,
        FailureKind::Refused
    );
    let Ok(Reply::Simulation(applied)) = sim.run(apply("dev")) else {
        panic!("applied")
    };
    assert!(applied.passed, "{applied:?}");
    let database = sim.database_image();
    let committed = sim.draft();
    let wanted = codepage::encode(&database.to_df(), database.codepage()).unwrap();
    assert!(
        wanted == committed,
        "the database is not at the new version"
    );
    let drift = sim.run(apply("dev")).unwrap_err();
    assert_eq!(drift.kind, FailureKind::Refused);
}

fn commit(sim: &mut Sim, edit: Edit, message: &str) {
    sim.run(Command::Edit { edits: vec![edit] }).must();
    let commit = Command::Commit {
        message: message.into(),
        tag: None,
    };
    sim.run(commit).must();
}

#[test]
fn the_versions_in_between_run_one_after_the_other() {
    let mut sim = Sim::new(0);
    sim.dice
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .armed = false;
    sim.run(Command::Connect { name: "dev".into() }).must();
    let first = "ADD TABLE \"Note\"\n  AREA \"Data\"\n\n".to_string();
    commit(&mut sim, Edit::Add { df: first }, "Add Note");
    let to_two = Command::ApplyMigration {
        version: VersionId(2),
        confirm: "dev".into(),
        script_ran: None,
        plan: None,
    };
    sim.run(to_two).must();
    let fax = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: "Fax".into(),
    };
    commit(&mut sim, Edit::Remove { object: fax }, "Drop Fax");
    let table = "ADD TABLE \"Visit\"\n  AREA \"Data\"\n\n".to_string();
    commit(&mut sim, Edit::Add { df: table }, "Add Visit");
    let apply = |confirm: &str| Command::ApplyMigration {
        version: VersionId(4),
        confirm: confirm.into(),
        script_ran: None,
        plan: None,
    };
    let unsaved = sim.run(apply("dev")).unwrap_err();
    assert!(
        unsaved
            .message
            .starts_with("Version 3 has no saved migration"),
        "{unsaved}"
    );
    assert!(
        unsaved.message.contains("apply that version by itself"),
        "{unsaved}"
    );
    let save = Command::SaveMigration {
        version: VersionId(3),
        scripts: Some(Vec::new()),
        renames: Some(Vec::new()),
    };
    sim.run(save).must();
    let wrong = sim.run(apply("prod")).unwrap_err();
    assert_eq!(wrong.message, "Type dev to apply 2 versions, 3 to 4.");
    let Ok(Reply::Simulation(applied)) = sim.run(apply("dev")) else {
        panic!("applied")
    };
    assert!(applied.passed, "{applied:?}");
    let mut versions: Vec<u32> = applied
        .steps
        .iter()
        .filter_map(|s| s.version.map(|v| v.0))
        .collect();
    versions.dedup();
    assert_eq!(versions, [3, 4]);
    let record = sim.record().must();
    assert_eq!(
        (record.from, record.to, record.done),
        (Some(VersionId(3)), VersionId(4), true)
    );
    sim.check_database(VersionId(4));
}
