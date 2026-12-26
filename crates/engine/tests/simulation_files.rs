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

/// The bytes of a `.df` text in ISO8859-1, with the count of its trailer.
fn latin1(body: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = body
        .chars()
        .map(|c| u8::try_from(u32::from(c)).must())
        .collect();
    let count = bytes.len() + 2;
    bytes.extend_from_slice(format!(".\nPSC\ncpstream=ISO8859-1\n.\n{count:010}\n").as_bytes());
    bytes
}

#[test]
fn an_export_in_another_code_page_counts_its_own_bytes() {
    let directory = folder("codepage");
    let df = directory.join("cafe.df");
    let body =
        "ADD TABLE \"Item\"\n  AREA \"Data\"\n  LABEL \"Café crème\"\n  DUMP-NAME \"item\"\n\n";
    std::fs::write(&df, latin1(body)).must();
    let app = real_client();
    app.call(Command::CreateProject {
        path: text(&directory.join("cafe.oxs")),
        df: Some(text(&df)),
    })
    .must();
    let out = directory.join("out.df");
    app.call(export(&out)).must();
    let bytes = std::fs::read(&out).must();
    assert!(bytes.contains(&0xe9), "the export is not in ISO8859-1");
    let at = bytes
        .windows(7)
        .rposition(|window| window == b"\n.\nPSC\n")
        .must()
        + 1;
    let tail = String::from_utf8(bytes[at..].to_vec()).must();
    let count: usize = tail.lines().last().must().trim().parse().must();
    assert_eq!(count, at + 2, "the count is not that of the bytes");
    app.call(Command::ImportDf {
        path: text(&out),
        mode: oxabl_schema_api::ImportMode::Ask,
    })
    .must();
    let Reply::Project(Some(project)) = app.call(Command::Project).must() else {
        panic!("no project")
    };
    assert_eq!(project.changed_objects, 0, "the export does not load back");
}

#[test]
fn a_project_whose_last_change_was_cut_says_so() {
    let directory = folder("cut");
    let df = directory.join("sports.df");
    std::fs::write(&df, SPORTS).must();
    let project = directory.join("shop.oxs");
    let app = real_client();
    app.call(Command::CreateProject {
        path: text(&project),
        df: Some(text(&df)),
    })
    .must();
    app.call(Command::CloseProject).must();
    let mut bytes = std::fs::read(&project).must();
    let len = bytes.len();
    bytes[len - 40..].fill(0);
    std::fs::write(&project, &bytes).must();
    let Reply::Project(Some(opened)) = app
        .call(Command::OpenProject {
            path: text(&project),
        })
        .must()
    else {
        panic!("no project")
    };
    let said = opened.repaired.must();
    assert!(said.contains("cut-at-"), "{said}");
}

#[test]
fn an_export_leaves_every_other_file_alone() {
    let directory = folder("beside");
    let df = directory.join("sports.df");
    std::fs::write(&df, SPORTS).must();
    let app = real_client();
    app.call(Command::CreateProject {
        path: text(&directory.join("shop.oxs")),
        df: Some(text(&df)),
    })
    .must();
    let notes = directory.join("notes");
    let theirs = [
        directory.join("notes.new"),
        directory.join(".notes.new"),
        directory.join("notes.tmp"),
    ];
    for path in &theirs {
        std::fs::write(path, b"mine").must();
    }
    for count in 0..8 {
        let left = format!(".notes.{}-{count}.oxs-tmp", std::process::id());
        std::fs::write(directory.join(left), b"left by a crash").must();
    }
    let before = |directory: &Path| {
        let mut names: Vec<_> = std::fs::read_dir(directory)
            .must()
            .map(|entry| entry.must().file_name())
            .collect();
        names.sort();
        names
    };
    let listed = before(&directory);
    app.call(export(&notes)).must();
    app.call(export(&notes)).must();
    for path in &theirs {
        assert_eq!(std::fs::read(path).must(), b"mine", "{}", path.display());
    }
    let mut after = before(&directory);
    after.retain(|name| name != "notes");
    assert_eq!(after, listed);
    assert!(std::fs::read(&notes).must().starts_with(b"ADD"));
}
