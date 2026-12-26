//! The engine applies the migration of every pair of schemas of
//! `crates/migrate/tests/cases` against a real OpenEdge runtime: in a test
//! database (a simulation) and in a served database. The result is the
//! version, active indexes and areas included, and the rows stay. It runs
//! only when asked, with
//! `cargo test -p oxabl_schema_engine --test cases -- --ignored --nocapture`,
//! and the variables of `tests/openedge.rs`. `OXS_CASES=a,b` runs those
//! cases only.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command as Process;

use common::Must;
use oxabl_schema_api::{
    Access, AttributeChange, Command, Connection, ObjectChange, ObjectKind, ObjectName, RenameHint,
    Reply, RowQuery, Simulation, VersionId, VersionRef,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

/// The storage areas of the cases, as a structure file.
const STRUCTURE: &str = "b .\\nd \"Schema Area\":6,32;1 .\\nd \"Data\":7,32;8 .\\nd \"Index\":8,32;8 .\\nd \"Notes\":9,32;8 .\\n";

/// Four rows in each table, with values by type.
const DATA: &str = r#"
DEFINE VARIABLE hBuf AS HANDLE NO-UNDO.
DEFINE VARIABLE hFld AS HANDLE NO-UNDO.
DEFINE VARIABLE i AS INTEGER NO-UNDO.
DEFINE VARIABLE j AS INTEGER NO-UNDO.
DEFINE VARIABLE e AS INTEGER NO-UNDO.
FOR EACH _File NO-LOCK WHERE _File._File-Number > 0 AND _File._File-Number < 32768:
    CREATE BUFFER hBuf FOR TABLE _File._File-Name.
    DO i = 1 TO 4 TRANSACTION:
        hBuf:BUFFER-CREATE().
        DO j = 1 TO hBuf:NUM-FIELDS:
            hFld = hBuf:BUFFER-FIELD(j).
            DO e = (IF hFld:EXTENT = 0 THEN 0 ELSE 1) TO hFld:EXTENT:
                CASE hFld:DATA-TYPE:
                    WHEN "CHARACTER" THEN hFld:BUFFER-VALUE(e) = "v" + STRING(i * 10 + e).
                    WHEN "INTEGER" OR WHEN "INT64" THEN hFld:BUFFER-VALUE(e) = i * 10 + e.
                    WHEN "DECIMAL" THEN hFld:BUFFER-VALUE(e) = i + 0.25.
                    WHEN "LOGICAL" THEN hFld:BUFFER-VALUE(e) = (i MODULO 2 = 0).
                    WHEN "DATE" THEN hFld:BUFFER-VALUE(e) = DATE(1, 1, 2024) + i.
                END CASE.
            END.
        END.
        hBuf:BUFFER-RELEASE().
    END.
    DELETE OBJECT hBuf.
END.
"#;

/// Cases that no `.df` can make, which the plan refuses.
const REFUSED: [&str; 1] = ["clear-area"];

struct Place {
    exec: Vec<String>,
    folder: String,
    dlc: String,
}

fn place() -> Place {
    let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC")).must();
    Place {
        exec,
        folder: format!("{}/engine-cases", read("OXS_OPENEDGE_SCRATCH")),
        dlc: read("OXS_OPENEDGE_DLC"),
    }
}

impl Place {
    fn shell(&self, script: &str) -> String {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Process::new(&words[0]).args(&words[1..]).output().must();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{script}: {text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    }

    fn runtime(&self, folder: &str, database: &str) -> Vec<String> {
        let mut words = self.exec.clone();
        let script = format!(
            "cd {folder} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {dlc}/bin/_progres -b {database} -p \"$F\"; rm -f \"$F\"",
            dlc = self.dlc,
        );
        words.extend(["sh".into(), "-c".into(), script]);
        words
    }

    /// A served database with the areas of the cases.
    fn start(&self, name: &str) -> (String, Connection) {
        let folder = format!("{}/{name}", self.folder);
        self.shell(&format!(
            "rm -rf {folder} && mkdir -p {folder} && cd {folder} && printf '{STRUCTURE}' > db.st && {d}/bin/prostrct create db db.st -blocksize 8192 >/dev/null && {d}/bin/procopy {d}/empty8 db >/dev/null && {d}/bin/proserve db >/dev/null",
            d = self.dlc
        ));
        let connection = Connection {
            name: "served".into(),
            command: self.runtime(&folder, &format!("-db {folder}/db")),
            directory: None,
            runtime_directory: Some(folder.clone()),
            access: Access::Develop,
            scratch_command: self.runtime(&folder, ""),
        };
        (folder, connection)
    }

    /// Stops the server. A container with no init process keeps the broker
    /// as a zombie, so the stop has a time limit.
    fn stop(&self, folder: &str) {
        self.shell(&format!(
            "cd {folder} && (timeout 20 {d}/bin/proshut db -by >/dev/null 2>&1; true) && cd / && rm -rf {folder}",
            d = self.dlc
        ));
    }
}

fn read(name: &str) -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../migrate/tests/cases")
        .join(name);
    std::fs::read(path).ok()
}

fn renames_of(name: &str) -> Vec<RenameHint> {
    let rename = |kind, table: Option<&str>, old: &str, new: &str| RenameHint {
        object: ObjectName {
            kind,
            table: table.map(str::to_string),
            name: old.to_string(),
        },
        new_name: new.to_string(),
    };
    match name {
        "rename-field" => vec![rename(ObjectKind::Field, Some("Item"), "Code", "Sku")],
        "rename-table" => vec![rename(ObjectKind::Table, None, "Note", "Memo")],
        _ => Vec::new(),
    }
}

fn names() -> Vec<String> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../migrate/tests/cases");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .must()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|file| file.strip_suffix(".df").map(str::to_string))
        .filter(|name| {
            name != "base" && !name.ends_with(".from") && !REFUSED.contains(&name.as_str())
        })
        .collect();
    names.sort();
    names
}

fn call(client: &Client, command: Command) -> Result<Reply, String> {
    client
        .call(command.clone())
        .map_err(|failure| format!("{command:?}: {failure}"))
}

fn simulation(reply: Reply) -> Result<Simulation, String> {
    match reply {
        Reply::Simulation(simulation) => Ok(simulation),
        other => Err(format!("not a simulation: {other:?}")),
    }
}

/// The rows of each table of the connected database, by table in lower case.
fn counts(client: &Client, tables: &[String]) -> Result<BTreeMap<String, usize>, String> {
    let mut out = BTreeMap::new();
    for table in tables {
        let query = RowQuery {
            table: table.clone(),
            limit: 500,
            ..RowQuery::default()
        };
        if let Reply::Rows(page) = call(client, Command::Rows { query })? {
            out.insert(table.to_lowercase(), page.rows.len());
        }
    }
    Ok(out)
}

fn tables(client: &Client, version: u32) -> Result<Vec<String>, String> {
    let summary = Command::Summary {
        version: VersionRef::Version(VersionId(version)),
    };
    match call(client, summary)? {
        Reply::Summary(summary) => Ok(summary.tables.into_iter().map(|t| t.name).collect()),
        other => Err(format!("not a summary: {other:?}")),
    }
}

/// What still differs between the database and version 2, less what a
/// database sets itself.
fn left_over(client: &Client) -> Result<Vec<String>, String> {
    let compare = Command::Compare {
        from: VersionRef::Database,
        to: VersionRef::Version(VersionId(2)),
        renames: Vec::new(),
    };
    let Reply::Changes(changes) = call(client, compare)? else {
        return Err("no changes".into());
    };
    let mut out = Vec::new();
    for object in &changes.objects {
        if object.kind.is_some() {
            out.push(format!("{} {:?}", object.object.name, object.kind));
        }
        attributes(&mut out, &object.object.name, &object.attributes);
        for member in &object.members {
            member_left(&mut out, &object.object.name, member);
        }
    }
    Ok(out)
}

fn member_left(out: &mut Vec<String>, table: &str, member: &ObjectChange) {
    let name = format!("{table}.{}", member.object.name);
    if member
        .kind
        .is_some_and(|kind| kind != oxabl_schema_api::ChangeKind::Changed)
    {
        out.push(format!("{name} {:?}", member.kind));
    }
    attributes(out, &name, &member.attributes);
}

fn attributes(out: &mut Vec<String>, name: &str, changes: &[AttributeChange]) {
    for change in changes {
        let assigned =
            change.keyword == "POSITION" || (change.keyword == "MAX-WIDTH" && change.new.is_none());
        if !assigned {
            out.push(format!(
                "{name} {} {:?} -> {:?}",
                change.keyword, change.old, change.new
            ));
        }
    }
}

/// Applies one case through the engine and says what went wrong.
fn one_case(place: &Place, name: &str) -> Result<(), String> {
    let from = read(&format!("{name}.from.df"))
        .or_else(|| read("base.df"))
        .ok_or("no base")?;
    let to = read(&format!("{name}.df")).ok_or("no case")?;
    let world = MemoryWorld::new();
    world.put("from.df", &from);
    world.put("to.df", &to);
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    call(
        &client,
        Command::CreateProject {
            path: "case.oxs".into(),
            df: None,
        },
    )?;
    for file in ["from.df", "to.df"] {
        call(
            &client,
            Command::ImportDf {
                path: file.into(),
                mode: oxabl_schema_api::ImportMode::Ask,
            },
        )?;
        call(
            &client,
            Command::Commit {
                message: file.into(),
                tag: None,
            },
        )?;
    }
    let save = Command::SaveMigration {
        version: VersionId(2),
        scripts: Some(Vec::new()),
        renames: Some(renames_of(name)),
    };
    call(&client, save)?;
    let (folder, connection) = place.start(name);
    let result = served(&client, connection);
    drop(client);
    place.stop(&folder);
    result
}

fn for_person(simulation: &Simulation) -> bool {
    simulation.steps.iter().any(|step| {
        step.message
            .as_deref()
            .is_some_and(|m| m.starts_with("For you to do"))
    })
}

/// A step for a person that nobody did stops the next apply again.
fn stops_again(again: &Simulation) -> Result<(), String> {
    if again.passed || !for_person(again) {
        return Err(format!("a step for a person counted as done: {again:?}"));
    }
    Ok(())
}

fn served(client: &Client, connection: Connection) -> Result<(), String> {
    call(client, Command::SaveConnection { connection })?;
    call(
        client,
        Command::Connect {
            name: "served".into(),
        },
    )?;
    let apply = |version: u32| {
        let version = VersionId(version);
        let Reply::Migration(plan) = call(client, Command::Migration { version })? else {
            return Err("no plan".to_string());
        };
        Ok(Command::ApplyMigration {
            version,
            confirm: "served".into(),
            script_ran: None,
            plan: Some(plan.digest),
        })
    };
    let first = simulation(call(client, apply(1)?)?)?;
    if !first.passed {
        return Err(format!("version 1: {first:?}"));
    }
    let run = Command::RunScript {
        abl: DATA.into(),
        confirm: "served".into(),
    };
    match call(client, run)? {
        Reply::ScriptRun(run) if run.passed => {}
        other => return Err(format!("the rows: {other:?}")),
    }
    let before = counts(client, &tables(client, 1)?)?;
    let simulated = simulation(call(
        client,
        Command::SimulateMigration {
            version: VersionId(2),
            run_scripts: false,
            scripts: None,
            plan: None,
        },
    )?)?;
    if !simulated.passed && !for_person(&simulated) {
        return Err(format!("the simulation: {simulated:?}"));
    }
    let applied = simulation(call(client, apply(2)?)?)?;
    if for_person(&applied) {
        println!(
            "  stops for a person: {:?}",
            applied.steps.last().and_then(|s| s.message.clone())
        );
        let again = simulation(call(client, apply(2)?)?)?;
        return stops_again(&again);
    }
    if !applied.passed {
        return Err(format!("version 2: {applied:?}"));
    }
    let left = left_over(client)?;
    if !left.is_empty() {
        return Err(format!("the database is not version 2: {left:?}"));
    }
    let after = counts(client, &tables(client, 2)?)?;
    for (table, rows) in &after {
        let old = renames_of_table(table);
        if let Some(was) = before.get(&old) {
            if was != rows {
                return Err(format!("{table}: {was} rows before, {rows} after"));
            }
        }
    }
    Ok(())
}

fn renames_of_table(table: &str) -> String {
    if table == "memo" {
        "note".to_string()
    } else {
        table.to_string()
    }
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn the_engine_applies_every_case() {
    let place = place();
    place.shell(&format!("mkdir -p {}", place.folder));
    let mut failed = Vec::new();
    let only = std::env::var("OXS_CASES").unwrap_or_default();
    let wanted = |name: &String| only.is_empty() || only.split(',').any(|one| one == name);
    for name in names().into_iter().filter(wanted) {
        match one_case(&place, &name) {
            Ok(()) => println!("{name}: ok"),
            Err(problem) => {
                println!("{name}: FAILED\n{problem}");
                failed.push(name);
            }
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}
