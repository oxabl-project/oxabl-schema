//! An export never takes the place of a project, and a read never waits on a pipe.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{Command, Reply, VersionRef};
use oxabl_schema_engine::synthetic::NoDatabase;
use oxabl_schema_engine::{Client, Parts, RealWorld};
use oxabl_schema_store::FileShelf;

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

fn folder(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("files")
        .join(format!("{name}-{}", std::process::id()));
    if directory.exists() {
        std::fs::remove_dir_all(&directory).must();
    }
    std::fs::create_dir_all(&directory).must();
    directory
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn real_client() -> Client {
    Client::start(Parts {
        world: Box::new(RealWorld::new()),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    })
}

fn export(path: &Path) -> Command {
    Command::ExportDf {
        version: VersionRef::Head,
        path: text(path),
    }
}

#[test]
fn an_export_never_takes_the_place_of_a_project() {
    let directory = folder("export");
    let df = directory.join("sports.df");
    std::fs::write(&df, SPORTS).must();
    let project = directory.join("shop.oxs");
    let app = real_client();
    app.call(Command::CreateProject {
        path: text(&project),
        df: Some(text(&df)),
    })
    .must();
    let linked = directory.join("linked.df");
    std::fs::hard_link(&project, &linked).must();
    let other = directory.join("other.oxs");
    std::fs::write(&other, b"not yet a project").must();
    let targets = [
        project.clone(),
        directory.join("SHOP.OXS"),
        linked,
        other,
        directory.join("new.Oxs"),
    ];
    for target in &targets {
        let refused = app.call(export(target));
        assert!(refused.is_err(), "{} was written", target.display());
    }
    app.call(export(&directory.join("copy.df"))).must();
    app.call(Command::CloseProject).must();
    app.call(Command::OpenProject {
        path: text(&project),
    })
    .must();
    let Reply::Versions(versions) = app.call(Command::Versions).must() else {
        panic!("versions")
    };
    assert_eq!(versions.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_read_never_waits_on_a_pipe() {
    let directory = folder("pipe");
    let pipe = directory.join("schema.df");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .must();
    assert!(made.success());
    let df = directory.join("sports.df");
    std::fs::write(&df, SPORTS).must();
    let app = real_client();
    app.call(Command::CreateProject {
        path: text(&directory.join("shop.oxs")),
        df: Some(text(&df)),
    })
    .must();
    let compare = Command::Compare {
        from: VersionRef::File(text(&pipe)),
        to: VersionRef::Head,
        renames: Vec::new(),
    };
    let mut pending = app.send(compare);
    let started = Instant::now();
    let answer = loop {
        if let Some(answer) = pending.try_take() {
            break answer;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the read waits on the pipe"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let failure = answer.err().must();
    assert!(failure.message.contains("is not a file"), "{failure}");
}
