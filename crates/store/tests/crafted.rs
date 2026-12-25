//! Project files that no app wrote: a file from someone else costs little, and never stops the app.

mod common;

use common::Must;
use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::{Image, NAME_BYTES_MAX, Object, ObjectKey};
use oxabl_schema_store::{FileShelf, NewVersion, Shelf, Store, StoreError, read_bytes};

const OBJECTS: u8 = 1;
const LAYER: u8 = 2;
const UNKNOWN: u8 = 99;

/// An object of a layer: its key, the digest of its text, and the blob and place of the text.
type Entry = (String, [u8; 32], u32, u32);

fn number(bytes: &mut Vec<u8>, value: usize) {
    let value = u32::try_from(value).must("a small number");
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn text(bytes: &mut Vec<u8>, text: &[u8]) {
    number(bytes, text.len());
    bytes.extend_from_slice(text);
}

fn header() -> Vec<u8> {
    let mut bytes = b"OXSCHEMA".to_vec();
    number(&mut bytes, 1);
    number(&mut bytes, 0);
    bytes
}

/// A whole record with right checks.
fn record(kind: u8, subject: usize, body: &[u8]) -> Vec<u8> {
    let compressed = zstd::bulk::compress(body, 3).must("a compressed body");
    let mut payload = Vec::new();
    number(&mut payload, subject);
    payload.extend_from_slice(&compressed);
    let mut head = Vec::new();
    number(&mut head, payload.len());
    head.push(kind);
    let mut whole = blake3::Hasher::new();
    whole.update(&head).update(&payload);
    let head_check = blake3::hash(&head);
    head.extend_from_slice(&head_check.as_bytes()[..4]);
    head.extend_from_slice(&whole.finalize().as_bytes()[..16]);
    head.extend_from_slice(&payload);
    head
}

fn blob(id: usize, object: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    number(&mut body, 1);
    text(&mut body, object);
    record(OBJECTS, id, &body)
}

/// The first version, of these objects in the order of their keys.
fn layer(entries: &[Entry]) -> Vec<u8> {
    let mut body = Vec::new();
    number(&mut body, 1);
    number(&mut body, 0);
    body.extend_from_slice(&0i64.to_le_bytes());
    text(&mut body, b"someone");
    text(&mut body, b"message");
    body.push(2);
    for _ in 0..3 {
        number(&mut body, 0);
    }
    body.push(0);
    let mut whole = blake3::Hasher::new();
    for (_, digest, _, _) in entries {
        whole.update(digest);
    }
    body.extend_from_slice(whole.finalize().as_bytes());
    body.extend_from_slice(&0u64.to_le_bytes());
    number(&mut body, entries.len());
    for (key, digest, blob, index) in entries {
        body.push(1);
        text(&mut body, key.as_bytes());
        body.extend_from_slice(digest);
        body.extend_from_slice(&blob.to_le_bytes());
        body.extend_from_slice(&index.to_le_bytes());
    }
    number(&mut body, 0);
    record(LAYER, 1, &body)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// A table of `bytes` bytes that compress to little, though not to nothing.
fn padded(name: &str, bytes: usize) -> Vec<u8> {
    let mut table = format!("ADD TABLE \"{name}\"\n  DESCRIPTION \"").into_bytes();
    let mut state = 7u64;
    for _ in 0..120_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        table.push(b'a' + u8::try_from((state >> 33) % 26).must("a letter"));
    }
    table.resize(bytes, b'a');
    table.extend_from_slice(b"\"\n\n");
    table
}

fn first_image(bytes: &[u8]) -> Result<Image, StoreError> {
    read_bytes(bytes).must("the file opens").image(VersionId(1))
}

#[test]
fn a_crafted_version_reads_like_a_real_one() {
    let table = b"ADD TABLE \"T1\"\n  AREA \"Data\"\n\n";
    let mut file = header();
    file.extend(blob(0, table));
    file.extend(layer(&[("t1".into(), digest(table), 0, 0)]));
    let image = first_image(&file).must("the version");
    assert!(image.table("t1").is_some());
}

#[test]
fn a_small_file_does_not_grow_past_the_limit_of_a_schema() {
    let mut file = header();
    let mut entries = Vec::new();
    for at in 0..5 {
        let name = format!("t{at}");
        let table = padded(&name, 60 * 1024 * 1024);
        entries.push((name, digest(&table), at, 0));
        file.extend(blob(at as usize, &table));
    }
    file.extend(layer(&entries));
    assert!(file.len() < 1024 * 1024, "{} bytes", file.len());
    assert_eq!(
        first_image(&file).err(),
        Some(StoreError::Limit("schema size"))
    );
}

#[test]
fn two_objects_of_one_text_are_damage() {
    let table = b"ADD TABLE \"t1\"\n\n";
    let mut file = header();
    file.extend(blob(0, table));
    let entry = |name: &str| (name.to_owned(), digest(table), 0, 0);
    file.extend(layer(&[entry("t1"), entry("t2")]));
    assert!(matches!(first_image(&file), Err(StoreError::Damaged(_))));
}

#[test]
fn a_text_of_another_object_is_damage() {
    for (key, table) in [
        ("foo", "ADD TABLE \"bar\"\n\n"),
        ("foo", "ADD TABLE \"foobar\"\n\n"),
        ("foo", "ADD SEQUENCE \"foo\"\n\n"),
    ] {
        let mut file = header();
        file.extend(blob(0, table.as_bytes()));
        file.extend(layer(&[(key.into(), digest(table.as_bytes()), 0, 0)]));
        let read = first_image(&file);
        assert!(matches!(read, Err(StoreError::Damaged(_))), "{table}");
    }
}

#[test]
fn a_kind_of_record_that_the_app_does_not_know_is_of_a_newer_app() {
    let mut file = header();
    file.extend(record(UNKNOWN, 0, b"something new"));
    assert_eq!(read_bytes(&file).err(), Some(StoreError::TooNew));
}

fn named(name: &str) -> Image {
    let object = Object::new(
        ObjectKey::table(name),
        format!("ADD TABLE \"{name}\"\n  AREA \"Data\"\n\n"),
    );
    Image::from_objects([std::sync::Arc::new(object)], None).must("an image")
}

#[test]
fn a_project_reads_every_name_that_it_writes() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("names.oxs");
    let new = NewVersion {
        created_ms: 1,
        author: "someone".into(),
        message: "a name".into(),
        origin: Origin::Edit,
        tag: None,
    };
    let mut store = FileShelf::default().create(&path).must("a new project");
    let names = [
        "n".repeat(NAME_BYTES_MAX),
        "it\"\"s".into(),
        "caf\u{e9} ~\"x~\"".into(),
    ];
    let long = named(&"n".repeat(NAME_BYTES_MAX + 1));
    for name in &names {
        store.commit(&named(name), &new).must("a commit");
        assert_eq!(store.commit(&long, &new), Err(StoreError::Limit("name")));
        let draft = store.save_draft(Some(&long));
        assert_eq!(draft, Err(StoreError::Limit("name")));
    }
    drop(store);
    let mut store = FileShelf::default().open(&path).must("the project opens");
    assert_eq!(store.repaired(), None);
    assert_eq!(store.versions().len(), names.len());
    for (at, name) in names.iter().enumerate() {
        let version = VersionId(u32::try_from(at + 1).must("a small number"));
        assert_eq!(store.image(version).must("the version"), named(name));
    }
}
