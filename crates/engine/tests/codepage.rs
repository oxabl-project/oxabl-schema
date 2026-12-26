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

fn client() -> Client {
    Client::start(Parts {
        world: Box::new(RealWorld::new()),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    })
}

/// Makes a project from `df` and gives its note and the bytes of its export.
fn through_a_project(directory: &Path, name: &str, df: &[u8]) -> (Option<String>, Vec<u8>) {
    let file = directory.join(format!("{name}.df"));
    std::fs::write(&file, df).must();
    let app = client();
    let made = app.call(Command::CreateProject {
        path: text(&directory.join(format!("{name}.oxs"))),
        df: Some(text(&file)),
    });
    let Reply::Project(Some(project)) = made.must() else {
        panic!("a project")
    };
    let out = directory.join(format!("{name}-out.df"));
    app.call(Command::ExportDf {
        version: VersionRef::Draft,
        path: text(&out),
    })
    .must();
    (project.not_kept, std::fs::read(&out).must())
}

#[test]
fn accents_come_back_as_the_same_bytes_whatever_the_end_of_the_file_is() {
    let directory = folder("ends");
    let whole = latin1_df(b"caf\xe9");
    let body = &whole[..whole.windows(5).position(|w| w == b".\nPSC").must()];
    let ends: [(&str, &[u8], Option<&str>); 5] = [
        (
            "none",
            b"",
            Some(
                "has no trailer at its end, so a part of it can be missing. Its text was read as 1252.",
            ),
        ),
        (
            "nameless",
            b".\nPSC\n.\n0000000000\n",
            Some("names no code page. Its text was read as 1252."),
        ),
        ("uncounted", b".\nPSC\ncpstream=ISO8859-1\n.\n", None),
        (
            "ctrl-z",
            b".\nPSC\ncpstream=ISO8859-1\n.\n0000000100\n\x1a",
            None,
        ),
        (
            "comment",
            b".\nPSC\ncpstream=ISO8859-1\n.\n0000000100\n# mine\n",
            None,
        ),
    ];
    for (name, end, said) in ends {
        let (note, out) = through_a_project(&directory, name, &[body, end].concat());
        match said {
            Some(said) => assert!(note.must().contains(said), "{name}"),
            None => assert_eq!(note, None, "{name}"),
        }
        assert!(out.windows(4).any(|w| w == b"caf\xe9"), "{name}");
        let page: &[u8] = if said.is_some() {
            b"cpstream=1252\n"
        } else {
            b"cpstream=ISO8859-1\n"
        };
        assert!(out.windows(page.len()).any(|w| w == page), "{name}");
    }
}

#[test]
fn an_empty_file_is_refused_and_changes_nothing() {
    let directory = folder("empty");
    let app = project(&directory, b"plain");
    for bytes in [&b""[..], b" \r\n\n"] {
        let empty = directory.join("empty.df");
        std::fs::write(&empty, bytes).must();
        let refused = app
            .call(Command::ImportDf {
                path: text(&empty),
                mode: oxabl_schema_api::ImportMode::Ask,
            })
            .err()
            .must();
        assert_eq!(refused.message, "The file is empty.");
    }
    assert_eq!(label_of(&app), "plain");
}

#[test]
fn an_import_says_when_it_changes_the_code_page_and_a_delta_never_does() {
    let directory = folder("moved");
    let app = project(&directory, b"plain");
    let import = |name: &str, df: &str| {
        let file = directory.join(name);
        std::fs::write(&file, df).must();
        let Reply::Project(Some(project)) = app
            .call(Command::ImportDf {
                path: text(&file),
                mode: oxabl_schema_api::ImportMode::Ask,
            })
            .must()
        else {
            panic!("a project")
        };
        project.not_kept
    };
    let page = || {
        let out = directory.join("page.df");
        app.call(Command::ExportDf {
            version: VersionRef::Draft,
            path: text(&out),
        })
        .must();
        let bytes = std::fs::read(&out).must();
        let line = bytes
            .split(|byte| *byte == b'\n')
            .find(|line| line.starts_with(b"cpstream="));
        String::from_utf8_lossy(line.must()).into_owned()
    };
    let end = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";
    let delta = format!("UPDATE TABLE \"Item\"\n  LABEL \"new\"\n\n{end}");
    assert_eq!(import("delta.df", &delta), None);
    assert_eq!(page(), "cpstream=ISO8859-1");
    let table = "ADD TABLE \"Item\"\n  AREA \"Data\"\n  DUMP-NAME \"item\"\n\n";
    import("nameless.df", &format!("{table}.\nPSC\n.\n0000000000\n"));
    assert_eq!(page(), "cpstream=ISO8859-1");
    assert_eq!(
        import("whole.df", &format!("{table}{end}")).as_deref(),
        Some("The code page of the project is now UTF-8. It was ISO8859-1.")
    );
    assert_eq!(page(), "cpstream=UTF-8");
}

/// The note of an import of `df` over a new project of ISO8859-1.
fn note_of(name: &str, df: &str, mode: oxabl_schema_api::ImportMode) -> Option<String> {
    let directory = folder(name);
    let app = project(&directory, b"plain");
    let file = directory.join("more.df");
    std::fs::write(&file, df).must();
    let import = Command::ImportDf {
        path: text(&file),
        mode,
    };
    let Reply::Project(Some(project)) = app.call(import).must() else {
        panic!("a project")
    };
    project.not_kept
}

#[test]
fn an_import_names_the_first_character_that_the_code_page_of_the_project_lacks() {
    use oxabl_schema_api::ImportMode;
    let end = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";
    let delta = format!("UPDATE TABLE \"Item\"\n  LABEL \"Price \u{20ac}\"\n\n{end}");
    let note = note_of("lacks-delta", &delta, ImportMode::Ask).must();
    for word in ["\u{20ac} (U+20AC)", "Item", "ISO8859-1"] {
        assert!(note.contains(word), "{note}");
    }
    let field = "ADD TABLE \"Item\"\n  AREA \"Data\"\n  DUMP-NAME \"item\"\n\n\
        ADD FIELD \"Price\" OF \"Item\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  LABEL \"\u{20ac}\"\n\n";
    let note = note_of("lacks-add", &format!("{field}{end}"), ImportMode::Add).must();
    assert!(
        note.contains("Item.Price") && note.contains("ISO8859-1"),
        "{note}"
    );
    let plain = format!("UPDATE TABLE \"Item\"\n  LABEL \"cafe\"\n\n{end}");
    assert_eq!(note_of("lacks-none", &plain, ImportMode::Ask), None);
}
