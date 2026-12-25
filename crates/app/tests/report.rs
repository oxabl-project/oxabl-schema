//! The report of a large schema, through the commands that every client sends.

use std::time::{Duration, Instant};

use oxabl_schema_api::{Command, FailureKind, VersionRef};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf};

const TABLES: usize = 5_000;
const BUDGET: Duration = Duration::from_secs(60);

fn client_with(tables: usize, world: &MemoryWorld) -> Client {
    world.put("big.df", schema_df(tables, 6, 7).as_bytes());
    let client = Client::start(memory_parts(world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "big.oxs".into(),
        df: Some("big.df".into()),
    };
    if let Err(failure) = client.call(create) {
        panic!("the project: {failure}");
    }
    client
}

fn report(findings: bool) -> Command {
    Command::ExportReport {
        version: VersionRef::Draft,
        path: "big.html".into(),
        findings,
    }
}

#[test]
fn a_report_of_5000_tables_links_each_and_a_larger_schema_is_refused() {
    let world = MemoryWorld::new();
    let client = client_with(TABLES, &world);
    let started = Instant::now();
    if let Err(failure) = client.call(report(true)) {
        panic!("the report: {failure}");
    }
    assert!(started.elapsed() < BUDGET, "{:?}", started.elapsed());
    let page = String::from_utf8(world.get("big.html").unwrap_or_default()).unwrap_or_default();
    assert!(page.len() < 128 * 1024 * 1024);
    for at in [0, TABLES / 2, TABLES - 1] {
        assert!(page.contains(&format!("id=\"t{at}\"")), "table {at}");
        assert!(page.contains(&format!("href=\"#t{at}\"")), "link {at}");
    }
    assert!(!page.contains(&format!("id=\"t{TABLES}\"")));

    let world = MemoryWorld::new();
    let client = client_with(TABLES + 1, &world);
    let Err(failure) = client.call(report(false)) else {
        panic!("a report of too many tables is refused");
    };
    assert_eq!(failure.kind, FailureKind::Invalid);
    assert!(failure.message.contains("5000"), "{failure}");
    assert!(world.get("big.html").is_none(), "nothing is written");
}
