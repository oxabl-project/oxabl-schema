//! An edit reaches the project file within two seconds, and at once when the
//! project or the window closes.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName};
use oxabl_schema_engine::synthetic::{MemoryWorld, NoDatabase};
use oxabl_schema_engine::{Client, Parts, SAVE_DELAY};
use oxabl_schema_image::Image;
use oxabl_schema_store::{FileShelf, Store};

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

fn client(world: &MemoryWorld) -> Client {
    Client::start(Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    })
}

fn label(text: &str) -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Customer".into()),
                name: "Name".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(text.into()),
            },
        }],
    }
}

/// The draft in the file as it is now, read from a copy of its bytes.
fn saved_draft(path: &Path) -> Option<Image> {
    let bytes = std::fs::read(path).must();
    oxabl_schema_store::read_bytes(&bytes).must().draft().must()
}

fn has_label(path: &Path, text: &str) -> bool {
    saved_draft(path).is_some_and(|draft| draft.to_df().contains(&format!("LABEL \"{text}\"")))
}

fn project() -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("durable");
    std::fs::create_dir_all(&directory).must();
    let path = directory.join(format!("{}.oxs", std::process::id()));
    if path.exists() {
        std::fs::remove_file(&path).must();
    }
    path
}

#[test]
fn edits_reach_the_file_in_time_and_at_every_close() {
    let path = project();
    let name = path.to_string_lossy().into_owned();
    let world = MemoryWorld::new();
    world.put("sports.df", SPORTS.as_bytes());
    let app = client(&world);
    let create = Command::CreateProject {
        path: name.clone(),
        df: Some("sports.df".into()),
    };
    app.call(create).must();
    app.call(label("First")).must();
    let edited = Instant::now();
    while !has_label(&path, "First") {
        assert!(
            edited.elapsed() < SAVE_DELAY + Duration::from_millis(500),
            "the edit is not on disk in time"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    app.call(label("Second")).must();
    app.call(Command::CloseProject).must();
    assert!(
        has_label(&path, "Second"),
        "closing the project saved the draft"
    );
    app.call(Command::OpenProject { path: name }).must();
    app.call(label("Third")).must();
    drop(app);
    assert!(
        has_label(&path, "Third"),
        "closing the window saved the draft"
    );
    std::fs::remove_file(&path).must();
}
