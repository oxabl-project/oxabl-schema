//! Times of a large project. Run with `cargo test --release -- --ignored --nocapture`.

mod common;

use std::sync::Arc;
use std::time::Instant;

use common::Must;
use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::{Image, Object, ObjectKey};
use oxabl_schema_store::{FileShelf, NewVersion, Shelf};

const TABLES: usize = 2000;
const VERSIONS: usize = 200;
const CHANGES: usize = 5;

fn table(name: usize, variant: usize) -> Arc<Object> {
    let mut text = format!(
        "ADD TABLE \"table{name}\"\n  AREA \"Data\"\n  DUMP-NAME \"t{name}\"\n  DESCRIPTION \"v{variant}\"\n\n"
    );
    for field in 0..16 {
        text.push_str(&format!(
            "ADD FIELD \"field{field}\" OF \"table{name}\" AS character\n  FORMAT \"x(20)\"\n  LABEL \"Field {field}\"\n  POSITION {}\n  ORDER {}\n\n",
            field + 2,
            field * 10
        ));
    }
    text.push_str(&format!(
        "ADD INDEX \"main\" ON \"table{name}\"\n  AREA \"Index\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"field0\" ASCENDING\n\n"
    ));
    Arc::new(Object::new(ObjectKey::table(&format!("table{name}")), text))
}

fn version(at: usize) -> NewVersion {
    NewVersion {
        created_ms: i64::try_from(at).must("small"),
        author: "someone".to_string(),
        message: format!("version {at}"),
        origin: Origin::Edit,
        tag: None,
    }
}

#[test]
#[ignore = "a measurement"]
fn a_large_project_opens_and_commits_fast() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("large.oxs");
    let mut objects: Vec<Arc<Object>> = (0..TABLES).map(|name| table(name, 0)).collect();
    let mut store = FileShelf::default().create(&path).must("a project");
    let mut commit_ms = Vec::with_capacity(VERSIONS);
    for at in 0..VERSIONS {
        for change in 0..CHANGES {
            let name = (at * 37 + change * 401) % TABLES;
            objects[name] = table(name, at + 1);
        }
        let image = Image::from_objects(objects.clone(), None).must("an image");
        let start = Instant::now();
        store.commit(&image, &version(at)).must("a commit");
        if at > 0 {
            commit_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    commit_ms.sort_by(f64::total_cmp);
    let median_ms = commit_ms[commit_ms.len() / 2];
    let slowest_ms = commit_ms[commit_ms.len() - 1];
    let stats = store.stats();
    drop(store);
    let start = Instant::now();
    let mut store = FileShelf::default().open(&path).must("the project opens");
    let open_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let head = store.image(VersionId(200)).must("the head");
    let head_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    store.image(VersionId(57)).must("an old version");
    let old_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(head.len(), TABLES);
    println!(
        "open {open_ms:.1} ms, head image {head_ms:.1} ms, old image {old_ms:.1} ms, commit {median_ms:.1} ms, slowest {slowest_ms:.1} ms"
    );
    println!(
        "file {} KiB, as .df files {} MiB",
        stats.file_bytes / 1024,
        stats.full_bytes / 1024 / 1024
    );
}
