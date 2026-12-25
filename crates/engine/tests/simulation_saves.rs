//! A load that leaves an object out is refused, and a save that fails is shown,
//! tried again, and lets the project close only when the person agrees.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{
    AppliedMigration, AttributeEdit, Command, Edit, Failure, FailureKind, ObjectKind, ObjectName,
    Project, Reply, StoreStats, Telemetry, VersionId, VersionInfo, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, NoDatabase};
use oxabl_schema_engine::{Client, MemoryShelf, Parts, SAVE_DELAY};
use oxabl_schema_image::Image;
use oxabl_schema_store::{NewVersion, Shelf, Store, StoreError, StoredMigration};

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

fn label(value: &str) -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Customer".into()),
                name: "Name".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(value.into()),
            },
        }],
    }
}

#[test]
fn a_file_that_leaves_an_object_out_is_refused() {
    let world = MemoryWorld::new();
    let broken = format!("ADD TABLE \"\"\n  AREA \"Data\"\n\n{SPORTS}");
    world.put("broken.df", broken.as_bytes());
    world.put("sports.df", SPORTS.as_bytes());
    let app = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(NoDatabase),
    });
    let refused = app.call(Command::CreateProject {
        path: "broken.oxs".into(),
        df: Some("broken.df".into()),
    });
    let failure = refused.err().must();
    assert!(failure.message.contains("left out"), "{failure}");
    app.call(Command::CreateProject {
        path: "shop.oxs".into(),
        df: Some("sports.df".into()),
    })
    .must();
    let compare = app.call(Command::Compare {
        from: VersionRef::File("broken.df".into()),
        to: VersionRef::Head,
        renames: Vec::new(),
    });
    let failure = compare.err().must();
    assert!(failure.message.contains("left out"), "{failure}");
}

/// A shelf whose drafts fail to save while the disk is full.
struct FullShelf {
    inner: MemoryShelf,
    full: Arc<AtomicBool>,
}

struct FullStore {
    inner: Box<dyn Store>,
    full: Arc<AtomicBool>,
}

impl Shelf for FullShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let inner = self.inner.create(path)?;
        let full = Arc::clone(&self.full);
        Ok(Box::new(FullStore { inner, full }))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let inner = self.inner.open(path)?;
        let full = Arc::clone(&self.full);
        Ok(Box::new(FullStore { inner, full }))
    }

    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError> {
        self.inner.discard(path, store)
    }
}

impl Store for FullStore {
    fn versions(&self) -> Vec<VersionInfo> {
        self.inner.versions()
    }
    fn head(&self) -> Option<VersionId> {
        self.inner.head()
    }
    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        self.inner.image(version)
    }
    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        self.inner.commit(image, version)
    }
    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        self.inner.tag(version, tag)
    }
    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        self.inner.draft()
    }
    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(StoreError::Io("The disk is full.".into()));
        }
        self.inner.save_draft(draft)
    }
    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError> {
        self.inner.migration(version)
    }
    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &StoredMigration,
    ) -> Result<(), StoreError> {
        self.inner.save_migration(version, migration)
    }
    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError> {
        self.inner.record(telemetry)
    }
    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError> {
        self.inner.history(limit)
    }
    fn stats(&self) -> StoreStats {
        self.inner.stats()
    }
    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError> {
        self.inner.record_applied(applied)
    }
    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError> {
        self.inner.applied()
    }
}

fn full_client(full: &Arc<AtomicBool>) -> Client {
    let world = MemoryWorld::new();
    world.put("sports.df", SPORTS.as_bytes());
    let app = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(FullShelf {
            inner: MemoryShelf::new(),
            full: Arc::clone(full),
        }),
        dialer: Box::new(NoDatabase),
    });
    app.call(Command::CreateProject {
        path: "shop.oxs".into(),
        df: Some("sports.df".into()),
    })
    .must();
    app
}

fn project(app: &Client) -> Project {
    let Reply::Project(Some(project)) = app.call(Command::Project).must() else {
        panic!("no project")
    };
    project
}

/// Waits for the save state that `wanted` accepts, at most a little longer than a save takes.
fn wait_for(app: &Client, wanted: impl Fn(&Option<String>) -> bool) -> Project {
    let started = Instant::now();
    loop {
        let project = project(app);
        if wanted(&project.save_failed) {
            return project;
        }
        assert!(
            started.elapsed() < 2 * SAVE_DELAY + Duration::from_secs(1),
            "the save state is {:?}",
            project.save_failed
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_storage(answer: Result<Reply, Failure>) -> Failure {
    let failure = answer.err().must();
    assert_eq!(failure.kind, FailureKind::Storage, "{failure}");
    failure
}

#[test]
fn a_failed_save_is_shown_until_a_save_works() {
    let full = Arc::new(AtomicBool::new(true));
    let app = full_client(&full);
    let events = app.events();
    app.call(label("Buyer")).must();
    let failed = wait_for(&app, Option::is_some);
    assert!(failed.save_failed.must().contains("full"));
    assert!(events.try_iter().count() > 0, "the clients were not told");
    full.store(false, Ordering::SeqCst);
    wait_for(&app, Option::is_none);
    app.call(Command::CloseProject).must();
}

#[test]
fn a_project_whose_save_fails_closes_only_when_the_person_gives_it_up() {
    let full = Arc::new(AtomicBool::new(true));
    let app = full_client(&full);
    app.call(label("Buyer")).must();
    let first = is_storage(app.call(Command::CloseProject));
    assert!(first.message.contains(".df"), "{first}");
    is_storage(app.call(Command::CloseProject));
    let open = Command::OpenProject {
        path: "shop.oxs".into(),
    };
    is_storage(app.call(open.clone()));
    project(&app);

    app.call(Command::GiveUpChanges).must();
    app.call(label("Client")).must();
    is_storage(app.call(Command::CloseProject));
    app.call(Command::GiveUpChanges).must();
    app.call(Command::CloseProject).must();
    full.store(false, Ordering::SeqCst);
    app.call(open).must();
    assert_eq!(
        project(&app).changed_objects,
        0,
        "an unsaved change came back"
    );
}
