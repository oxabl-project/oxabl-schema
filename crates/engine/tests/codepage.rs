//! An ISO8859-1 project reads and writes each byte as the character of the
//! same number, and refuses what the code page cannot hold.

mod common;

use std::path::{Path, PathBuf};

use common::Must;
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, Reply, VersionRef};
use oxabl_schema_engine::synthetic::NoDatabase;
use oxabl_schema_engine::{Client, Parts, RealWorld};
use oxabl_schema_store::FileShelf;

fn folder(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("codepage")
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

/// A `.df` in ISO8859-1 with `label` as the bytes that it names.
fn latin1_df(label: &[u8]) -> Vec<u8> {
    let mut bytes = b"ADD TABLE \"Item\"\n  AREA \"Data\"\n  LABEL \"".to_vec();
    bytes.extend_from_slice(label);
    bytes.extend_from_slice(b"\"\n  DUMP-NAME \"item\"\n\n");
    let count = bytes.len() + 2;
    bytes.extend_from_slice(format!(".\nPSC\ncpstream=ISO8859-1\n.\n{count:010}\n").as_bytes());
    bytes
}

fn project(directory: &Path, label: &[u8]) -> Client {
    let df = directory.join("item.df");
    std::fs::write(&df, latin1_df(label)).must();
    let app = Client::start(Parts {
        world: Box::new(RealWorld::new()),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    });
    app.call(Command::CreateProject {
        path: text(&directory.join("item.oxs")),
        df: Some(text(&df)),
    })
    .must();
    app
}

fn label_of(app: &Client) -> String {
    let Reply::Table(table) = app
        .call(Command::Table {
            version: VersionRef::Draft,
            name: "Item".into(),
        })
        .must()
    else {
        panic!("a table")
    };
    table.label.must()
}

#[test]
fn a_byte_of_iso8859_1_is_the_character_of_its_number() {
    let directory = folder("read");
    let app = project(&directory, &[b'a', 0x80, 0x93, 0xe9]);
    assert_eq!(label_of(&app), "a\u{80}\u{93}\u{e9}");
    let out = directory.join("out.df");
    app.call(Command::ExportDf {
        version: VersionRef::Draft,
        path: text(&out),
    })
    .must();
    let bytes = std::fs::read(&out).must();
    assert!(bytes.windows(4).any(|w| w == [b'a', 0x80, 0x93, 0xe9]));
}

#[test]
fn a_character_above_latin_1_is_refused_with_its_name() {
    let directory = folder("write");
    let app = project(&directory, b"plain");
    app.call(Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: "Item".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Price \u{20ac}".into()),
            },
        }],
    })
    .must();
    let out = directory.join("euro.df");
    let refused = app
        .call(Command::ExportDf {
            version: VersionRef::Draft,
            path: text(&out),
        })
        .err()
        .must();
    assert!(refused.message.contains("U+20AC"), "{refused}");
    assert!(!out.exists(), "a file was written");
}
