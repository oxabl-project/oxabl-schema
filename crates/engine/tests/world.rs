//! The real world reads and writes files, tells the time and keeps the saved connections.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command as Process;

use common::Must;
use oxabl_schema_api::{Access, Connection};
use oxabl_schema_engine::{RealWorld, Saved, World};

const FILE_BYTES_MAX: u64 = 256 * 1024 * 1024;

fn folder(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("world")
        .join(name);
    if path.exists() {
        std::fs::remove_dir_all(&path).must();
    }
    std::fs::create_dir_all(&path).must();
    path
}

fn connection(name: &str) -> Connection {
    Connection {
        name: name.into(),
        command: vec!["run".into(), "{program}".into()],
        directory: Some("data".into()),
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: Vec::new(),
    }
}

fn names(world: &RealWorld) -> Vec<String> {
    world
        .connections()
        .must()
        .into_iter()
        .map(|c| c.name)
        .collect()
}

#[test]
fn files_are_written_whole_and_read_back() {
    let root = folder("files");
    let world = RealWorld::new();
    let path = root.join("deep/er/a.df");
    world.write(&path, b"a long first text").must();
    assert_eq!(world.read(&path).must(), b"a long first text");
    world.write(&path, b"short").must();
    assert_eq!(world.read(&path).must(), b"short");
    world.write(&path, b"").must();
    assert_eq!(world.read(&path).must(), b"");
    let beside: Vec<_> = std::fs::read_dir(path.parent().must()).must().collect();
    assert_eq!(beside.len(), 1, "no temporary file stays");

    let missing = root.join("missing.df");
    let error = world.read(&missing).err().must();
    assert!(error.contains("missing.df"), "{error}");
    let under_file = path.join("child");
    assert!(world.write(&under_file, b"x").is_err());
    assert!(world.write(&root, b"x").is_err());
}

#[test]
fn a_file_is_read_up_to_the_limit() {
    let root = folder("large");
    let world = RealWorld::new();
    let path = root.join("limit.df");
    std::fs::File::create(&path)
        .must()
        .set_len(FILE_BYTES_MAX)
        .must();
    assert_eq!(world.read(&path).must().len() as u64, FILE_BYTES_MAX);
    std::fs::File::create(&path)
        .must()
        .set_len(FILE_BYTES_MAX + 1)
        .must();
    let error = world.read(&path).err().must();
    assert!(error.contains("too large"), "{error}");
    std::fs::remove_file(&path).must();
}

#[test]
fn the_clock_runs() {
    let world = RealWorld::new();
    let first = world.now_ms();
    let expected = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .must()
        .as_millis();
    let first = i128::from(first);
    assert!((i128::try_from(expected).must() - first).abs() < 60_000);
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert!(i128::from(world.now_ms()) > first);
}

#[test]
fn saved_connections_come_back_and_stay_private() {
    let root = folder("saved");
    let file = root.join("settings/connections.json");
    let world = RealWorld {
        connections_file: Some(file.clone()),
    };
    assert!(world.connections().must().is_empty());
    world
        .save_connections(&[connection("dev"), connection("test")])
        .must();
    assert_eq!(names(&world), vec!["dev", "test"]);
    assert_eq!(world.connections().must()[0], connection("dev"));
    world.save_connections(&[connection("only")]).must();
    assert_eq!(names(&world), vec!["only"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).must().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::write(&file, "{ not json").must();
    let error = world.connections().err().must();
    assert!(
        error.contains("connections.json") && error.contains("error"),
        "{error}"
    );
    std::fs::remove_file(&file).must();
    std::fs::create_dir(&file).must();
    assert!(world.connections().is_err());
    std::fs::remove_dir(&file).must();
    let beside = file.parent().must();
    assert_eq!(std::fs::read_dir(beside).must().count(), 0);
}

#[test]
fn earlier_names_are_kept_in_the_list_and_an_older_list_has_none() {
    let root = folder("earlier");
    let file = root.join("connections.json");
    let world = RealWorld {
        connections_file: Some(file.clone()),
    };
    world.save_connections(&[connection("dev")]).must();
    let older = std::fs::read_to_string(&file).must();
    assert!(!older.contains("earlier_names"), "{older}");
    assert_eq!(world.saved().must()[0].earlier_names, Vec::<String>::new());

    let renamed = Saved {
        connection: connection("qa"),
        earlier_names: vec!["dev".into()],
    };
    world.keep_saved(std::slice::from_ref(&renamed)).must();
    assert_eq!(world.saved().must(), [renamed]);
    world.save_connections(&[connection("qa")]).must();
    assert_eq!(world.saved().must()[0].earlier_names, ["dev"]);
    assert_eq!(world.connections().must(), [connection("qa")]);
}

#[cfg(unix)]
#[test]
fn a_file_that_is_replaced_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = folder("modes");
    let world = RealWorld::new();
    for mode in [0o600, 0o640, 0o755] {
        let path = root.join(format!("a{mode:o}.df"));
        std::fs::write(&path, "old").must();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).must();
        world.write(&path, b"new").must();
        assert_eq!(world.read(&path).must(), b"new");
        let kept = std::fs::metadata(&path).must().permissions().mode();
        assert_eq!(kept & 0o777, mode, "{mode:o}");
    }
}

#[test]
fn a_child_of_the_environment_tests() {
    let Ok(what) = std::env::var("OXS_CHILD") else {
        return;
    };
    let world = RealWorld::new();
    match what.as_str() {
        "author" => assert_eq!(world.author(), std::env::var("OXS_EXPECT").must()),
        "save" => world.save_connections(&[connection("dev")]).must(),
        "refuse" => assert!(world.save_connections(&[connection("dev")]).is_err()),
        other => panic!("unknown child {other}"),
    }
}

fn child(what: &str, variables: &[(&str, &Path)]) -> bool {
    let mut process = Process::new(std::env::current_exe().must());
    process
        .args(["a_child_of_the_environment_tests", "--exact", "--nocapture"])
        .env_clear()
        .env("OXS_CHILD", what);
    for (name, value) in variables {
        process.env(name, value);
    }
    process.output().must().status.success()
}

#[cfg(unix)]
#[test]
fn the_configuration_directory_follows_the_environment() {
    let root = folder("environment");
    let xdg = root.join("xdg");
    let home = root.join("home");
    assert!(child("save", &[("XDG_CONFIG_HOME", &xdg)]));
    assert!(xdg.join("oxabl-schema/connections.json").exists());
    assert!(child("save", &[("HOME", &home)]));
    assert!(home.join(".config/oxabl-schema/connections.json").exists());
    assert!(child(
        "save",
        &[("XDG_CONFIG_HOME", Path::new("")), ("HOME", &root)]
    ));
    assert!(root.join(".config/oxabl-schema/connections.json").exists());
    assert!(child("refuse", &[]));
}

#[cfg(unix)]
#[test]
fn the_author_is_the_user() {
    assert!(child(
        "author",
        &[
            ("USER", Path::new("alice")),
            ("OXS_EXPECT", Path::new("alice"))
        ]
    ));
    assert!(child(
        "author",
        &[
            ("USERNAME", Path::new("bob")),
            ("OXS_EXPECT", Path::new("bob"))
        ]
    ));
    assert!(child("author", &[("OXS_EXPECT", Path::new(""))]));
}
