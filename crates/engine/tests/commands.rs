//! The read commands and the migration files over the sports schema with a few edits, against
//! `tests/golden/commands.txt`, which a person read. `OXS_BLESS=1` writes it again after a change
//! that is meant.

mod common;

use std::fmt::Write as _;
use std::path::PathBuf;

use common::Must;
use oxabl_schema_api::{
    AttributeEdit, Command, Edit, FailureKind, MigrationScript, ObjectChange, ObjectKind,
    ObjectName, RenameHint, Reply, SchemaChanges, SchemaSummary, ScriptPhase, VersionId,
    VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, FIND_TEXT_MAX, MemoryShelf};

macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        assert!(writeln!($out, $($arg)*).is_ok(), "text goes to memory")
    };
}

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

struct Case {
    client: Client,
    world: MemoryWorld,
    out: String,
}

fn name(kind: ObjectKind, table: Option<&str>, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: table.map(str::to_owned),
        name: name.into(),
    }
}

fn set(object: ObjectName, keyword: &str, value: Option<&str>) -> Edit {
    Edit::Set {
        object,
        attribute: AttributeEdit {
            keyword: keyword.into(),
            value: value.map(str::to_owned),
        },
    }
}

impl Case {
    fn new() -> Case {
        let world = MemoryWorld::new();
        world.put("sports.df", SPORTS.as_bytes());
        let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
        let create = Command::CreateProject {
            path: "sports.oxs".into(),
            df: Some("sports.df".into()),
        };
        client.call(create).must();
        Case {
            client,
            world,
            out: String::new(),
        }
    }

    fn call(&self, command: Command) -> Reply {
        self.client.call(command).must()
    }

    fn fail(&self, command: Command) -> (FailureKind, String) {
        let failure = self.client.call(command).err().must();
        (failure.kind, failure.message)
    }

    fn edit(&self, edits: Vec<Edit>) {
        self.call(Command::Edit { edits });
    }

    fn say(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn refuse(&mut self, what: &str, command: Command) {
        let (kind, message) = self.fail(command);
        put!(self.out, "{what}: {kind:?}: {message}");
    }

    fn summary(&mut self, what: &str, version: VersionRef) {
        let Reply::Summary(summary) = self.call(Command::Summary { version }) else {
            panic!("a summary")
        };
        put!(self.out, "--- summary {what} ---");
        self.out.push_str(&summary_text(&summary));
    }

    fn changes(&mut self, what: &str, from: VersionRef, to: VersionRef, renames: Vec<RenameHint>) {
        let Reply::Changes(changes) = self.call(Command::Compare { from, to, renames }) else {
            panic!("changes")
        };
        put!(self.out, "--- changes {what} ---");
        self.out.push_str(&changes_text(&changes));
    }

    fn relations(&mut self, table: Option<&str>) {
        let Reply::Relations(list) = self.call(Command::Relations {
            table: table.map(str::to_owned),
        }) else {
            panic!("relations")
        };
        put!(self.out, "--- relations {table:?}: {} ---", list.len());
        for relation in list {
            put!(
                self.out,
                "{} -> {} {:?} {}",
                relation.parent,
                relation.child,
                relation.fields,
                relation.confidence
            );
        }
    }

    fn files(&mut self, what: &str, command: Command) {
        let Reply::Files(files) = self.call(command) else {
            panic!("files")
        };
        put!(self.out, "--- files of {what} ---");
        for file in files {
            let bytes = self.world.get(&file).must();
            put!(
                self.out,
                "=== {} ===\n{}",
                file.replace('\\', "/"),
                String::from_utf8_lossy(&bytes)
            );
        }
    }
}

fn summary_text(summary: &SchemaSummary) -> String {
    let mut text = format!(
        "tables {} fields {} indexes {} sequences {}\n",
        summary.tables.len(),
        summary.field_count,
        summary.index_count,
        summary.sequences.len()
    );
    for table in &summary.tables {
        put!(
            text,
            "{} f{} i{} {:?} findings {} label {:?} area {:?}",
            table.name,
            table.field_count,
            table.index_count,
            table.changed,
            table.finding_count,
            table.label,
            table.area
        );
    }
    for sequence in &summary.sequences {
        put!(text, "sequence {} {:?}", sequence.name, sequence.changed);
    }
    text
}

fn change_text(text: &mut String, change: &ObjectChange, depth: usize) {
    let pad = "  ".repeat(depth);
    put!(
        text,
        "{pad}{:?} {:?} {} {:?}",
        change.kind,
        change.object.kind,
        change.object.name,
        change.old_name
    );
    for attribute in &change.attributes {
        put!(
            text,
            "{pad}  {} {:?} -> {:?} physical {}",
            attribute.keyword,
            attribute.old,
            attribute.new,
            attribute.physical
        );
    }
    for member in &change.members {
        change_text(text, member, depth + 1);
    }
}

fn changes_text(changes: &SchemaChanges) -> String {
    let mut text = String::new();
    for change in &changes.objects {
        change_text(&mut text, change, 0);
    }
    put!(text, "problems {:?}", changes.problems);
    put!(text, "likely {:?}", changes.likely_renames);
    text
}

const AUDIT: &str = "ADD TABLE \"Audit\"\n  AREA \"Data\"\n  LABEL \"Audit\"\n\nADD FIELD \"AuditId\" OF \"Audit\" AS integer\n  FORMAT \">>>9\"\n  POSITION 2\n  ORDER 10\n  MANDATORY\n\nADD FIELD \"Note\" OF \"Audit\" AS character\n  FORMAT \"x(30)\"\n  POSITION 3\n  ORDER 20\n\nADD INDEX \"AuditId\" ON \"Audit\"\n  AREA \"Data\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"AuditId\" ASCENDING\n\n";

const COUNTER: &str =
    "ADD SEQUENCE \"NextAudit\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\n";

fn scenario(case: &mut Case) {
    case.summary("v1", VersionRef::Head);
    let customer_name = name(ObjectKind::Field, Some("Customer"), "Name");
    let rep_name = name(ObjectKind::Field, Some("Salesrep"), "RepName");
    case.edit(vec![
        set(customer_name.clone(), "LABEL", Some("Full Name")),
        Edit::Rename {
            object: rep_name,
            new_name: "RepTitle".into(),
        },
        Edit::Add { df: AUDIT.into() },
    ]);
    let commit = Command::Commit {
        message: "second".into(),
        tag: Some("second".into()),
    };
    assert_eq!(case.call(commit), Reply::Committed(VersionId(2)));
    case.edit(vec![
        Edit::Remove {
            object: name(ObjectKind::Table, None, "Vacation"),
        },
        Edit::Remove {
            object: name(ObjectKind::Field, Some("Order"), "Terms"),
        },
        set(
            name(ObjectKind::Field, Some("Item"), "ItemName"),
            "MANDATORY",
            None,
        ),
        set(customer_name, "LABEL", Some("Name Again")),
        Edit::Add { df: COUNTER.into() },
    ]);
    case.summary("head", VersionRef::Head);
    case.summary("draft", VersionRef::Draft);
    case.summary("second", VersionRef::Tag("second".into()));
    case.summary("first", VersionRef::Version(VersionId(1)));
    case.summary("empty", VersionRef::Empty);
    case.refuse(
        "summary of a missing tag",
        Command::Summary {
            version: VersionRef::Tag("nope".into()),
        },
    );
    case.refuse(
        "summary of a missing version",
        Command::Summary {
            version: VersionRef::Version(VersionId(7)),
        },
    );
    case.refuse(
        "summary of the database",
        Command::Summary {
            version: VersionRef::Database,
        },
    );
}

fn views(case: &mut Case) {
    let table = Command::Table {
        version: VersionRef::Draft,
        name: "Salesrep".into(),
    };
    let Reply::Table(view) = case.call(table) else {
        panic!("a table")
    };
    case.say(&format!("{view:#?}"));
    case.refuse(
        "a missing table",
        Command::Table {
            version: VersionRef::Draft,
            name: "Nope".into(),
        },
    );
    let sequence = Command::Table {
        version: VersionRef::Draft,
        name: "NextAudit".into(),
    };
    case.refuse("a sequence as a table", sequence);

    for table in [None, Some("customer"), Some("ORDER"), Some("Nothing")] {
        case.relations(table);
    }
    case.changes(
        "first to draft",
        VersionRef::Version(VersionId(1)),
        VersionRef::Draft,
        Vec::new(),
    );
    case.changes(
        "head to draft",
        VersionRef::Head,
        VersionRef::Draft,
        Vec::new(),
    );
    let hints = vec![RenameHint {
        object: name(ObjectKind::Table, None, "Ghost"),
        new_name: "Phantom".into(),
    }];
    case.changes("with hints", VersionRef::Head, VersionRef::Draft, hints);
    case.refuse(
        "changes of a missing tag",
        Command::Compare {
            from: VersionRef::Tag("nope".into()),
            to: VersionRef::Draft,
            renames: Vec::new(),
        },
    );
}

fn reviews(case: &mut Case) {
    let Reply::Findings(findings) = case.call(Command::Findings) else {
        panic!("findings")
    };
    put!(case.out, "--- findings: {} ---", findings.len());
    for finding in findings {
        put!(
            case.out,
            "{} {:?} {:?} {}",
            finding.code,
            finding.level,
            finding.object.map(|o| o.name),
            finding.title
        );
    }
    let forecasts = case.call(Command::Forecasts);
    case.say(&format!("{forecasts:?}"));
    let Reply::Versions(versions) = case.call(Command::Versions) else {
        panic!("versions")
    };
    for version in versions {
        put!(
            case.out,
            "version {} parent {:?} {} +{} ~{} -{} {:?}",
            version.id.0,
            version.parent,
            version.message,
            version.added,
            version.changed,
            version.removed,
            version.tags
        );
    }
    let long = "x".repeat(FIND_TEXT_MAX);
    let find = |text: &str| Command::Find {
        text: text.into(),
        limit: 3,
    };
    assert!(case.client.call(find(&long)).is_ok());
    case.refuse("a search text one byte too long", find(&format!("{long}x")));
    case.relations(None);
}

fn script(name: &str, phase: ScriptPhase) -> MigrationScript {
    MigrationScript {
        name: name.into(),
        phase,
        abl: format!("MESSAGE \"{name}\".\n"),
        generated: false,
    }
}

fn migrations(case: &mut Case) {
    let renames = vec![RenameHint {
        object: name(ObjectKind::Field, Some("Salesrep"), "RepName"),
        new_name: "RepTitle".into(),
    }];
    let scripts = vec![
        script("tidy", ScriptPhase::After),
        script("check", ScriptPhase::Before),
    ];
    let save = Command::SaveMigration {
        version: VersionId(2),
        scripts: Some(scripts),
        renames: Some(renames.clone()),
    };
    assert_eq!(case.call(save), Reply::Done);
    let Reply::Migration(migration) = case.call(Command::Migration {
        version: VersionId(2),
    }) else {
        panic!("a migration")
    };
    case.say(&format!("{migration:#?}"));
    let plan = Command::PlanMigration {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: Vec::new(),
    };
    let Reply::Migration(plan) = case.call(plan) else {
        panic!("a plan")
    };
    case.say(&format!("{plan:#?}"));
    let stored = Command::PlanMigration {
        from: VersionRef::Version(VersionId(1)),
        to: VersionRef::Version(VersionId(2)),
        renames: Vec::new(),
    };
    let Reply::Migration(stored) = case.call(stored) else {
        panic!("a plan")
    };
    assert_eq!(stored.renames, renames);
    assert_eq!(stored.scripts.len(), 2);
}

fn exports(case: &mut Case) {
    case.files(
        "version 2",
        Command::ExportMigration {
            version: VersionId(2),
            directory: "out/two".into(),
        },
    );
    case.files(
        "a plan",
        Command::ExportPlan {
            from: VersionRef::Head,
            to: VersionRef::Draft,
            renames: Vec::new(),
            directory: "out/plan".into(),
        },
    );
    case.refuse(
        "a missing version",
        Command::Migration {
            version: VersionId(9),
        },
    );
    case.refuse(
        "a missing export",
        Command::ExportMigration {
            version: VersionId(9),
            directory: "out".into(),
        },
    );
    case.refuse(
        "an apply without a database",
        Command::ApplyMigration {
            version: VersionId(2),
            confirm: "dev".into(),
            script_ran: None,
            plan: None,
        },
    );
    let many = |count: usize| Command::SaveMigration {
        version: VersionId(2),
        scripts: Some(
            (0..count)
                .map(|at| script(&format!("s{at}"), ScriptPhase::During))
                .collect(),
        ),
        renames: Some(Vec::new()),
    };
    assert_eq!(case.call(many(256)), Reply::Done);
    case.refuse("too many scripts", many(257));
    case.refuse(
        "scripts of a missing version",
        Command::SaveMigration {
            version: VersionId(9),
            scripts: Some(Vec::new()),
            renames: Some(Vec::new()),
        },
    );
}

#[test]
fn the_commands_answer_as_a_person_read() {
    let mut case = Case::new();
    scenario(&mut case);
    views(&mut case);
    reviews(&mut case);
    migrations(&mut case);
    exports(&mut case);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/commands.txt");
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::write(&path, &case.out).must();
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    if case.out != golden {
        let actual = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("commands.actual.txt");
        std::fs::write(&actual, &case.out).must();
        panic!("read {}, then OXS_BLESS=1", actual.display());
    }
}

fn relation_count(case: &Case, table: Option<&str>) -> usize {
    let Reply::Relations(list) = case.call(Command::Relations {
        table: table.map(str::to_owned),
    }) else {
        panic!("relations")
    };
    list.len()
}

#[test]
fn the_relations_follow_the_edits() {
    let case = Case::new();
    let all = relation_count(&case, None);
    assert_eq!(relation_count(&case, None), all);
    let customer = relation_count(&case, Some("Customer"));
    assert!(customer > 0 && customer < all);
    let remove = Edit::Remove {
        object: name(ObjectKind::Table, None, "Customer"),
    };
    case.edit(vec![remove]);
    assert_eq!(relation_count(&case, Some("Customer")), 0);
    assert!(relation_count(&case, None) < all);
    case.call(Command::Undo);
    assert_eq!(relation_count(&case, None), all);
}

fn tags_of(case: &Case) -> Vec<(u32, Vec<String>)> {
    let Reply::Versions(versions) = case.call(Command::Versions) else {
        panic!("versions")
    };
    versions.into_iter().map(|v| (v.id.0, v.tags)).collect()
}

fn project_name(case: &Case) -> String {
    let Reply::Table(view) = case.call(Command::Table {
        version: VersionRef::Draft,
        name: "Customer".into(),
    }) else {
        panic!("a table")
    };
    view.fields
        .iter()
        .map(|f| f.label.clone().unwrap_or_default())
        .collect()
}

#[test]
fn a_version_is_tagged_restored_and_the_draft_discarded() {
    let mut case = Case::new();
    let label = |text: &str| {
        let object = name(ObjectKind::Field, Some("Customer"), "Name");
        vec![set(object, "LABEL", Some(text))]
    };
    case.edit(label("Second"));
    case.call(Command::Commit {
        message: "second".into(),
        tag: None,
    });
    let first = project_name(&case);
    assert!(first.contains("Second"));

    let tag = |version: u32, tag: &str| Command::Tag {
        version: VersionId(version),
        tag: tag.into(),
    };
    assert_eq!(case.call(tag(1, "release")), Reply::Done);
    assert_eq!(
        tags_of(&case),
        vec![(1, vec!["release".to_string()]), (2, Vec::new())]
    );
    assert_eq!(case.call(tag(2, "release")), Reply::Done);
    assert_eq!(
        tags_of(&case),
        vec![(1, Vec::new()), (2, vec!["release".to_string()])]
    );
    case.refuse("a tag of a missing version", tag(9, "x"));
    case.refuse("an empty tag", tag(1, ""));

    case.edit(label("Third"));
    assert!(project_name(&case).contains("Third"));
    assert_eq!(case.call(Command::Discard), Reply::Done);
    assert!(project_name(&case).contains("Second"));
    let Reply::Project(Some(shown)) = case.call(Command::Project) else {
        panic!("a project")
    };
    assert_eq!(shown.changed_objects, 0);

    let restore = Command::Restore {
        version: VersionId(1),
    };
    assert_eq!(case.call(restore), Reply::Done);
    assert!(!project_name(&case).contains("Second"));
    let Reply::Project(Some(shown)) = case.call(Command::Project) else {
        panic!("a project")
    };
    assert_eq!(shown.changed_objects, 1);
    assert!(shown.can_undo);
    case.refuse(
        "a restore of a missing version",
        Command::Restore {
            version: VersionId(9),
        },
    );
}

#[test]
fn a_finding_is_fixed_and_the_file_is_counted() {
    let mut case = Case::new();
    let Reply::Findings(before) = case.call(Command::Findings) else {
        panic!("findings")
    };
    let repeated = before.iter().find(|f| f.code == "IX001").must();
    let object = repeated.object.clone().must();
    let fix = Command::Fix {
        code: "IX001".into(),
        object: object.clone(),
    };
    assert_eq!(case.call(fix.clone()), Reply::Done);
    let Reply::Findings(after) = case.call(Command::Findings) else {
        panic!("findings")
    };
    assert_eq!(after.len() + 1, before.len());
    assert!(
        after
            .iter()
            .all(|f| f.object.as_ref() != Some(&object) || f.code != "IX001")
    );
    case.refuse("a fix that is gone", fix);
    let no_fix = before
        .iter()
        .find(|f| f.fix.is_empty() && f.object.is_some())
        .must();
    let command = Command::Fix {
        code: no_fix.code.clone(),
        object: no_fix.object.clone().must(),
    };
    case.refuse("a finding with no fix", command);

    let Reply::StoreStats(stats) = case.call(Command::StoreStats) else {
        panic!("stats")
    };
    assert_eq!(stats.versions, 1);
    assert!(stats.objects > 30 && stats.file_bytes > 0 && stats.full_bytes > 0);
}
