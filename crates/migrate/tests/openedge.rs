//! Every case of `tests/cases` against a real OpenEdge runtime, with rows.
//! It runs only when asked, with
//! `cargo test -p oxabl_schema_migrate --test openedge -- --ignored`, and needs:
//!
//! - `OXS_OPENEDGE_EXEC`: a JSON array of words that run a command where
//!   OpenEdge is, with `DLC` set, such as a `docker exec -i` of a container;
//! - `OXS_OPENEDGE_SCRATCH`: a folder there that the test may fill and empty;
//! - `OXS_OPENEDGE_DLC`: the OpenEdge install there.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use oxabl_schema::{SchemaType, Table};
use oxabl_schema_api::{
    Access, ChangeKind, Connection, Migration, ObjectChange, ObjectKind, ObjectName, RenameHint,
    RowQuery, SectionKind, StepAction, VersionRef,
};
use oxabl_schema_image::Image;
use oxabl_schema_link::{AblDialer, Cancel, Dialer, Link, Storage};
use oxabl_schema_migrate::{Side, changes, default_max_width, plan};

fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits");
    };
    assert_eq!(loaded.problems, Vec::<String>::new(), "{text}");
    loaded.image
}

fn plan_of(from: &Image, to: &Image, renames: &[RenameHint]) -> Migration {
    let (a, b) = (VersionRef::Head, VersionRef::Draft);
    plan(
        Side {
            name: &a,
            image: from,
        },
        Side {
            name: &b,
            image: to,
        },
        renames,
        &[],
    )
}

fn rename(kind: ObjectKind, table: Option<&str>, old: &str, new: &str) -> RenameHint {
    RenameHint {
        object: ObjectName {
            kind,
            table: table.map(str::to_string),
            name: old.to_string(),
        },
        new_name: new.to_string(),
    }
}

struct Place {
    exec: Vec<String>,
    scratch: String,
    dlc: String,
    /// Startup options of every session, such as `-E -d dmy`.
    options: &'static str,
}

fn place() -> Place {
    let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC"))
        .unwrap_or_else(|e| panic!("OXS_OPENEDGE_EXEC is not a JSON array of words: {e}"));
    assert!(!exec.is_empty());
    Place {
        exec,
        scratch: read("OXS_OPENEDGE_SCRATCH"),
        dlc: read("OXS_OPENEDGE_DLC"),
        options: "",
    }
}

/// The storage areas of the cases, as a structure file.
const STRUCTURE: &str = "b .\nd \"Schema Area\":6,32;1 .\nd \"Data\":7,32;8 .\nd \"Index\":8,32;8 .\nd \"Notes\":9,32;8 .\n";

impl Place {
    fn shell(&self, script: &str) -> Result<String, String> {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Command::new(&words[0])
            .args(&words[1..])
            .output()
            .map_err(|e| format!("{script}: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.success() {
            Ok(text)
        } else {
            Err(format!(
                "{script}:\n{text}{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn folder(&self, name: &str) -> String {
        let tag: String = (self.options.chars())
            .filter(char::is_ascii_alphanumeric)
            .collect();
        format!("{}/{tag}{name}", self.scratch)
    }

    /// Makes an empty database with the areas of the cases, and gives its path.
    fn create(&self, name: &str) -> Result<String, String> {
        let folder = self.folder(name);
        self.shell(&format!(
            "rm -rf {folder} && mkdir -p {folder} && cd {folder} && printf '{}' > db.st && {d}/bin/prostrct create db db.st -blocksize 8192 >/dev/null && {d}/bin/procopy {d}/empty8 db >/dev/null",
            STRUCTURE.replace('\n', "\\n"),
            d = self.dlc
        ))?;
        Ok(format!("{folder}/db"))
    }

    fn remove(&self, name: &str) {
        let folder = self.folder(name);
        self.shell(&format!("rm -rf {folder}")).ok();
    }

    fn runtime(&self, options: &str, folder: &str) -> Vec<String> {
        let mut words = self.exec.clone();
        let script = format!(
            "cd {folder} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {dlc}/bin/_progres -b {options} {more} -p \"$F\"; rm -f \"$F\"",
            dlc = self.dlc,
            more = self.options,
        );
        words.extend(["sh".into(), "-c".into(), script]);
        words
    }

    fn open(&self, database: &str, access: Access) -> Result<Box<dyn Link>, String> {
        self.open_with(database, "-1", access)
    }

    /// Starts a server for the database.
    fn serve(&self, database: &str) -> Result<String, String> {
        let (folder, name) = database.rsplit_once('/').unwrap_or((".", database));
        self.shell(&format!(
            "cd {folder} && {}/bin/proserve {name} 2>&1",
            self.dlc
        ))
    }

    /// Stops the server. The broker of a container with no init process
    /// stays a zombie, so the stop has a time limit.
    fn stop(&self, database: &str) {
        let (folder, name) = database.rsplit_once('/').unwrap_or((".", database));
        let stop = format!(
            "cd {folder} && timeout 20 {}/bin/proshut {name} -by >/dev/null 2>&1; true",
            self.dlc
        );
        self.shell(&stop).ok();
    }

    fn open_with(
        &self,
        database: &str,
        mode: &str,
        access: Access,
    ) -> Result<Box<dyn Link>, String> {
        let folder = database.rsplit_once('/').map_or(".", |(folder, _)| folder);
        let connection = Connection {
            name: "proof".into(),
            command: self.runtime(&format!("-db {database} {mode}"), folder),
            directory: None,
            runtime_directory: Some(folder.to_string()),
            access,
            scratch_command: Vec::new(),
        };
        AblDialer::new()
            .dial(&connection, &Cancel::default())
            .map_err(|e| format!("connect: {e}"))
    }
}

/// Fills each table with four rows by type. The fourth row leaves every
/// field that is outside the primary index and not mandatory unknown.
const DATA: &str = r#"
DEFINE VARIABLE hBuf AS HANDLE NO-UNDO.
DEFINE VARIABLE hFld AS HANDLE NO-UNDO.
DEFINE VARIABLE cKeys AS CHARACTER NO-UNDO.
DEFINE VARIABLE cInfo AS CHARACTER NO-UNDO.
DEFINE VARIABLE i AS INTEGER NO-UNDO.
DEFINE VARIABLE j AS INTEGER NO-UNDO.
DEFINE VARIABLE k AS INTEGER NO-UNDO.
DEFINE VARIABLE e AS INTEGER NO-UNDO.
FOR EACH _File NO-LOCK WHERE _File._File-Number > 0 AND _File._File-Number < 32768:
    CREATE BUFFER hBuf FOR TABLE _File._File-Name.
    cKeys = "".
    DO k = 1 TO 100:
        cInfo = hBuf:INDEX-INFORMATION(k).
        IF cInfo = ? THEN LEAVE.
        IF ENTRY(3, cInfo) = "1" THEN
            DO j = 5 TO NUM-ENTRIES(cInfo) BY 2:
                cKeys = cKeys + "," + ENTRY(j, cInfo).
            END.
    END.
    DO i = 1 TO 4 TRANSACTION:
        hBuf:BUFFER-CREATE().
        DO j = 1 TO hBuf:NUM-FIELDS:
            hFld = hBuf:BUFFER-FIELD(j).
            DO e = (IF hFld:EXTENT = 0 THEN 0 ELSE 1) TO hFld:EXTENT:
                IF i = 4 AND NOT hFld:MANDATORY AND LOOKUP(hFld:NAME, cKeys) = 0 THEN
                    hFld:BUFFER-VALUE(e) = ?.
                ELSE CASE hFld:DATA-TYPE:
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

/// Rows by table, then by row id, then by column.
type Rows = BTreeMap<String, BTreeMap<String, BTreeMap<String, Option<String>>>>;

fn rows(link: &mut dyn Link, image: &Image) -> Result<Rows, String> {
    let mut all = Rows::new();
    for (_, table) in image.schema().tables() {
        let query = RowQuery {
            table: table.display_name.clone(),
            limit: 500,
            ..RowQuery::default()
        };
        let page = link
            .rows(&query, &Cancel::default())
            .map_err(|e| format!("rows of {}: {e}", table.display_name))?;
        let table_rows = all.entry(table.display_name.to_lowercase()).or_default();
        for row in page.rows {
            let values = (page.fields.iter())
                .map(|f| f.to_lowercase())
                .zip(row.values)
                .collect();
            table_rows.insert(row.rowid, values);
        }
    }
    Ok(all)
}

fn renamed<'n>(
    renames: &'n [RenameHint],
    kind: ObjectKind,
    table: Option<&str>,
    new: &str,
) -> Option<&'n str> {
    (renames.iter())
        .find(|r| {
            r.object.kind == kind
                && r.new_name.eq_ignore_ascii_case(new)
                && r.object.table.as_deref().map(str::to_lowercase) == table.map(str::to_lowercase)
        })
        .map(|r| r.object.name.as_str())
}

fn numeric(text: &str) -> Option<f64> {
    text.parse().ok()
}

fn same_value(before: Option<&String>, after: Option<&String>) -> bool {
    match (before, after) {
        (Some(a), Some(b)) => a == b || numeric(a).zip(numeric(b)).is_some_and(|(x, y)| x == y),
        (None, None) => true,
        _ => false,
    }
}

/// What a row of a column must hold after the migration.
fn initial_of(table: &Table, column: &str) -> Option<Option<String>> {
    let name = column.split('[').next().unwrap_or(column);
    let field = table.field(name)?;
    if field.initial_is_unknown() {
        return Some(None);
    }
    let text = field
        .initial
        .as_deref()
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    Some(Some(match field.data_type {
        SchemaType::Logical => text.to_lowercase(),
        _ => text,
    }))
}

/// The fields of the primary index, in lower case.
fn primary_key(table: Option<&Table>) -> Vec<String> {
    let index = table.and_then(|t| t.indexes.iter().find(|i| i.primary));
    index.map_or_else(Vec::new, |i| {
        i.fields
            .iter()
            .map(|f| f.display_name.to_lowercase())
            .collect()
    })
}

/// The rows by the values of `keys`, because a `tablemove` gives the rows
/// new row ids.
fn by_key(
    rows: &BTreeMap<String, BTreeMap<String, Option<String>>>,
    keys: &[String],
) -> BTreeMap<String, BTreeMap<String, Option<String>>> {
    (rows.iter())
        .map(|(rowid, values)| {
            let key: Vec<String> = (keys.iter())
                .map(|k| format!("{:?}", values.get(k).cloned().flatten()))
                .collect();
            let key = if keys.is_empty() {
                rowid.clone()
            } else {
                key.join("|")
            };
            (key, values.clone())
        })
        .collect()
}

/// One row of a table that is in both schemas.
struct Row<'r> {
    table: &'r Table,
    from_table: Option<&'r Table>,
    old_table: &'r str,
    renames: &'r [RenameHint],
    old: &'r BTreeMap<String, Option<String>>,
}

impl Row<'_> {
    /// What is wrong with the value of `column` after the migration.
    fn check(&self, column: &str, value: Option<&String>) -> Option<String> {
        let (name, element) = column.split_once('[').map_or((column, ""), |(n, e)| (n, e));
        let old_name =
            renamed(self.renames, ObjectKind::Field, Some(self.old_table), name).unwrap_or(name);
        let old_column = if element.is_empty() {
            old_name.to_lowercase()
        } else {
            format!("{}[{element}", old_name.to_lowercase())
        };
        let mandatory = self.table.field(name).is_some_and(|f| f.mandatory);
        let kept = self.from_table.is_some_and(|t| t.field(old_name).is_some());
        let before = self.old.get(&old_column).filter(|_| kept);
        if mandatory && before.is_none_or(Option::is_none) {
            return value.is_none().then(|| "is unknown".to_string());
        }
        let expected = match before {
            Some(old_value) => old_value.clone(),
            None => initial_of(self.table, column).flatten(),
        };
        (!same_value(expected.as_ref(), value)).then(|| format!("{expected:?} became {value:?}"))
    }
}

/// Checks that each row survived with its values: a kept field keeps its
/// value, a new one holds its initial value, a mandatory one is known.
fn check_rows(
    before: &Rows,
    after: &Rows,
    from: &Image,
    to: &Image,
    renames: &[RenameHint],
) -> Vec<String> {
    let mut problems = Vec::new();
    for (_, table) in to.schema().tables() {
        let old_table = renamed(renames, ObjectKind::Table, None, &table.display_name)
            .unwrap_or(&table.display_name);
        let Some(old_rows) = before.get(&old_table.to_lowercase()) else {
            continue;
        };
        let from_schema = from.schema();
        let from_table = from_schema.table(old_table);
        let keys = primary_key(from_table);
        let new_keys: Vec<String> = (keys.iter())
            .map(|key| {
                (renames.iter())
                    .find(|r| {
                        r.object.kind == ObjectKind::Field
                            && r.object.name.eq_ignore_ascii_case(key)
                    })
                    .map_or(key.clone(), |r| r.new_name.to_lowercase())
            })
            .collect();
        let old_rows = by_key(old_rows, &keys);
        let new_rows = by_key(
            &after
                .get(&table.display_name.to_lowercase())
                .cloned()
                .unwrap_or_default(),
            &new_keys,
        );
        for (rowid, old) in &old_rows {
            let Some(new) = new_rows.get(rowid) else {
                problems.push(format!("{} {rowid} is gone", table.display_name));
                continue;
            };
            for (column, value) in new {
                let row = Row {
                    table,
                    from_table,
                    old_table,
                    renames,
                    old,
                };
                if let Some(problem) = row.check(column, value.as_ref()) {
                    problems.push(format!(
                        "{}.{column} {rowid}: {problem}",
                        table.display_name
                    ));
                }
            }
        }
    }
    problems
}

/// Whether `keyword` of a field is one that the `.df` text of `raw` leaves
/// to OpenEdge.
fn unset(raw: &Image, table: &str, field: &str, keyword: &str) -> bool {
    let schema = raw.schema();
    let Some(field) = schema.table(table).and_then(|t| t.field(field)) else {
        return false;
    };
    keyword == "MAX-WIDTH" && field.max_width.is_none()
}

fn moved(migration: &Migration, table: Option<&str>, name: &str) -> bool {
    (migration.risks.iter()).any(|r| {
        r.code == "MG025"
            && r.title.contains("proutil")
            && r.object.name.eq_ignore_ascii_case(name)
            && r.object.table.as_deref().map(str::to_lowercase) == table.map(str::to_lowercase)
    })
}

/// The differences that a risk of the plan does not name. `raw` is the
/// text of the wanted side before OpenEdge kept it.
fn unnamed(wanted: &Image, got: &Image, raw: &Image, migration: &Migration) -> Vec<String> {
    let found = changes(wanted, got, &[]);
    let mut left = Vec::new();
    for object in &found.objects {
        let table = object.object.name.as_str();
        let own = (object.attributes.iter())
            .all(|a| a.keyword == "AREA" && moved(migration, None, table));
        if !own || matches!(object.kind, Some(k) if k != ChangeKind::Changed) {
            left.push(describe(object, None));
        }
        for member in &object.members {
            let name = member.object.name.as_str();
            let allowed = member.kind == Some(ChangeKind::Changed)
                && member.attributes.iter().all(|a| match a.keyword.as_str() {
                    "POSITION" => (migration.risks.iter()).any(|r| {
                        ["MG015", "MG018"].contains(&r.code.as_str())
                            && r.object.name.eq_ignore_ascii_case(name)
                    }),
                    "AREA" => moved(migration, Some(table), name),
                    "LOB-AREA" => (migration.risks.iter())
                        .any(|r| r.code == "MG025" && r.object.name.eq_ignore_ascii_case(name)),
                    keyword => unset(raw, table, name, keyword),
                });
            if !allowed {
                left.push(describe(member, Some(table)));
            }
        }
    }
    left
}

fn describe(change: &ObjectChange, table: Option<&str>) -> String {
    let name = table.map_or(change.object.name.clone(), |t| {
        format!("{t}.{}", change.object.name)
    });
    let attributes: Vec<String> = (change.attributes.iter())
        .map(|a| format!("{} {:?} -> {:?}", a.keyword, a.old, a.new))
        .collect();
    format!("{name} {:?} {attributes:?}", change.kind)
}

fn dumped(link: &mut dyn Link) -> Result<Image, String> {
    let text = link
        .dump(&Cancel::default())
        .map_err(|e| format!("dump: {e}"))?;
    Image::from_df(&text)
        .map(|l| l.image)
        .map_err(|e| e.to_string())
}

fn read(name: &str) -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/cases")
        .join(name);
    std::fs::read_to_string(path).ok()
}

fn renames_of(name: &str) -> Vec<RenameHint> {
    match name {
        "rename-field" => vec![rename(ObjectKind::Field, Some("Item"), "Code", "Sku")],
        "rename-table" => vec![rename(ObjectKind::Table, None, "Note", "Memo")],
        _ => Vec::new(),
    }
}

fn section(migration: &Migration, kind: SectionKind) -> Option<&str> {
    (migration.sections.iter())
        .find(|s| s.kind == kind)
        .map(|s| s.df.as_str())
}

fn load_section(
    link: &mut dyn Link,
    migration: &Migration,
    kind: SectionKind,
) -> Result<(), String> {
    match section(migration, kind) {
        Some(df) => link
            .load(df, &Cancel::default())
            .map_err(|e| format!("{kind:?}: {e}\n{df}")),
        None => Ok(()),
    }
}

fn run_script(link: &mut dyn Link, migration: &Migration, name: &str) -> Result<(), String> {
    let script = (migration.scripts.iter())
        .find(|s| s.name == name)
        .ok_or_else(|| format!("{name}: no such script"))?;
    let run = link
        .run(&script.abl, &Cancel::default())
        .map_err(|e| format!("{}: {e}", script.name))?;
    if !run.passed {
        return Err(format!(
            "{} failed:\n{}\n{}",
            script.name, run.output, script.abl
        ));
    }
    Ok(())
}

/// Runs the steps of the plan in their order, the index builds and area
/// moves by the link, and gives the link back.
fn migrate(link: Box<dyn Link>, migration: &Migration) -> Result<Box<dyn Link>, String> {
    let mut link = link;
    for step in &migration.steps {
        let cancel = Cancel::default();
        let storage = match &step.action {
            StepAction::Load { section } => {
                load_section(link.as_mut(), migration, *section)?;
                continue;
            }
            StepAction::Script { name } => {
                run_script(link.as_mut(), migration, name)?;
                continue;
            }
            StepAction::ActivateIndex { table, index } => {
                link.activate_index(table, index, &cancel)
            }
            StepAction::Move { table, index, area } => {
                link.move_to_area(table, index.as_deref(), area, &cancel)
            }
            StepAction::ForPerson { text } => {
                println!("  {}: for a person: {text}", step.name);
                continue;
            }
        };
        match storage {
            Ok(Storage::Done) => println!("  {}: done", step.name),
            Ok(Storage::ForPerson(line)) => {
                return Err(format!("{}: for a person: {line}", step.name));
            }
            Err(error) => return Err(format!("{}: {error}", step.name)),
        }
    }
    Ok(link)
}

/// An `int64` field takes a value that an `integer` cannot hold.
fn check_int64(link: &mut dyn Link, migration: &Migration, to: &Image) -> Result<(), String> {
    let schema = to.schema();
    for risk in migration.risks.iter().filter(|r| r.code == "MG017") {
        let table = risk.object.table.as_deref().unwrap_or_default();
        let extent = (schema.table(table).and_then(|t| t.field(&risk.object.name)))
            .is_some_and(|f| f.extent.is_some_and(|e| e > 0));
        let field = format!("{}{}", risk.object.name, if extent { "[1]" } else { "" });
        let abl = format!(
            "FIND FIRST {table} EXCLUSIVE-LOCK.\n{table}.{field} = 3000000000.\nIF {table}.{field} <> 3000000000 THEN RETURN ERROR.\n"
        );
        let run = link
            .run(&abl, &Cancel::default())
            .map_err(|e| e.to_string())?;
        if !run.passed {
            return Err(format!(
                "{table}.{field} does not hold an int64: {}",
                run.output
            ));
        }
    }
    Ok(())
}

/// Gives the schema before and after, as OpenEdge dumps them.
fn prove_up(
    place: &Place,
    name: &str,
    from_text: &str,
    migration: &Migration,
    to: &Image,
) -> Result<(Image, Image), String> {
    let database = place.create(&format!("{name}-up"))?;
    let mut link = place.open(&database, Access::Develop)?;
    link.load(from_text, &Cancel::default())
        .map_err(|e| format!("from: {e}"))?;
    let run = link
        .run(DATA, &Cancel::default())
        .map_err(|e| e.to_string())?;
    if !run.passed {
        return Err(format!("the rows: {}", run.output));
    }
    let start = dumped(link.as_mut())?;
    let before = rows(link.as_mut(), &start)?;
    let mut link = migrate(link, migration)?;
    let end = dumped(link.as_mut())?;
    let after = rows(link.as_mut(), &end)?;
    let problems = check_rows(&before, &after, &start, to, &migration.renames);
    if !problems.is_empty() {
        return Err(format!("rows: {problems:#?}"));
    }
    check_int64(link.as_mut(), migration, to)?;
    Ok((start, end))
}

/// Loads the target and `down` into a second database: the target as
/// OpenEdge keeps it, and what `down` leaves.
fn prove_down(
    place: &Place,
    name: &str,
    to_text: &str,
    migration: &Migration,
) -> Result<(Image, Image), String> {
    let database = place.create(&format!("{name}-down"))?;
    let mut link = place.open(&database, Access::Develop)?;
    link.load(to_text, &Cancel::default())
        .map_err(|e| format!("to: {e}"))?;
    let target = dumped(link.as_mut())?;
    let down = migration.down.as_deref().ok_or("no down")?;
    link.load(down, &Cancel::default())
        .map_err(|e| format!("down: {e}\n{down}"))?;
    let back = dumped(link.as_mut())?;
    Ok((target, back))
}

fn prove(place: &Place, name: &str) -> Result<(), String> {
    let base = read("base.df").ok_or("no base")?;
    let from_text = read(&format!("{name}.from.df")).unwrap_or(base);
    let to_text = read(&format!("{name}.df")).ok_or("no case")?;
    let (from, to) = (load(&from_text), load(&to_text));
    let migration = plan_of(&from, &to, &renames_of(name));
    let (start, got) = prove_up(place, name, &from_text, &migration, &to)?;
    let (target, back) = prove_down(place, name, &to_text, &migration)?;
    let left = unnamed(&target, &got, &to, &migration);
    if !left.is_empty() {
        return Err(format!("up leaves {left:#?}\nup:\n{}", migration.up));
    }
    let left = unnamed(&start, &back, &from, &migration);
    if !left.is_empty() {
        return Err(format!("down leaves {left:#?}"));
    }
    Ok(())
}

fn prove_all(names: &[&str]) {
    prove_with(&place(), names);
}

fn prove_with(place: &Place, names: &[&str]) {
    let mut failed = Vec::new();
    for name in names {
        let result = prove(place, name);
        for side in ["up", "down"] {
            place.remove(&format!("{name}-{side}"));
        }
        match result {
            Ok(()) => println!("{name}{}: ok", place.options),
            Err(why) => {
                println!("{name}{}: FAILED\n{why}\n", place.options);
                failed.push(*name);
            }
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn new_objects_and_attributes() {
    prove_all(&[
        "add-table",
        "add-field",
        "add-mandatory-field",
        "add-unique-index",
        "add-inactive-index",
        "sequences",
        "label",
        "trigger",
        "validation",
        "activate",
    ]);
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn changes_of_data() {
    prove_all(&[
        "type-change",
        "type-change-primary",
        "int64",
        "int64-extent",
        "int64-drop-index",
        "date-text",
        "extent",
        "extent-mandatory",
        "becomes-mandatory",
        "narrower",
        "narrower-number",
    ]);
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn drops_renames_and_offline_changes() {
    prove_all(&[
        "drop-field",
        "drop-table",
        "drop-index",
        "case-insensitive",
        "new-primary",
        "reshape-index",
        "rename-field",
        "rename-table",
        "move-area",
        "lob-area",
    ]);
}

/// Loads the post-deploy rename of a field while another session reads
/// the table, then reads it again under the new name in both sessions.
fn rename_while_connected(place: &Place, database: &str) -> Result<(), String> {
    let from_text = read("base.df").ok_or("no base")?;
    let to_text = read("rename-field.df").ok_or("no case")?;
    let migration = plan_of(
        &load(&from_text),
        &load(&to_text),
        &renames_of("rename-field"),
    );
    let mut setup = place.open(database, Access::Develop)?;
    setup
        .load(&from_text, &Cancel::default())
        .map_err(|e| e.to_string())?;
    setup
        .run(DATA, &Cancel::default())
        .map_err(|e| e.to_string())?;
    drop(setup);
    println!(
        "  proserve: {}",
        place.serve(database)?.lines().last().unwrap_or_default()
    );
    let mut reader = place.open_with(database, "", Access::ReadOnly)?;
    let codes = |link: &mut dyn Link, field: &str| {
        let query = RowQuery {
            table: "Item".into(),
            fields: vec![field.into()],
            limit: 2,
            ..RowQuery::default()
        };
        link.rows(&query, &Cancel::default())
            .map(|page| page.rows.len())
            .map_err(|e| e.to_string())
    };
    println!(
        "  the reader reads Code: {:?}",
        codes(reader.as_mut(), "Code")
    );
    let mut writer = place.open_with(database, "", Access::Develop)?;
    let post = section(&migration, SectionKind::PostDeploy).ok_or("no post-deploy section")?;
    writer
        .load(post, &Cancel::default())
        .map_err(|e| format!("the rename with a reader connected: {e}"))?;
    println!("  the rename loaded while the reader was connected");
    let after = codes(reader.as_mut(), "Sku");
    println!("  the reader reads Sku: {after:?}");
    println!(
        "  a new session reads Sku: {:?}",
        codes(writer.as_mut(), "Sku")
    );
    after.map(|_| ())
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_field_rename_loads_while_another_session_reads() {
    let place = place();
    let result = place.create("rename-online").and_then(|database| {
        let result = rename_while_connected(&place, &database);
        place.stop(&database);
        result
    });
    place.remove("rename-online");
    if let Err(why) = result {
        panic!("{why}");
    }
}

/// Fields of each type that set no `MAX-WIDTH`: the type, the format, the
/// extent and the decimals.
const WIDTH_CASES: &[(&str, Option<&str>, u32, Option<u32>)] = &[
    ("character", Some("x(8)"), 0, None),
    ("character", Some("x(30)"), 0, None),
    ("character", Some("!(5)"), 0, None),
    ("character", Some("XXXXX"), 0, None),
    ("character", Some("999-99"), 0, None),
    ("character", None, 0, None),
    ("character", Some("x(8)"), 1, None),
    ("character", Some("x(10)"), 3, None),
    ("character", Some("x(30)"), 5, None),
    ("raw", Some("x(20)"), 0, None),
    ("raw", Some("x(20)"), 3, None),
    ("integer", Some(">>9"), 0, None),
    ("integer", None, 0, None),
    ("integer", Some(">>9"), 3, None),
    ("integer", None, 3, None),
    ("integer", Some("->,>>>,>>9"), 4, None),
    ("int64", Some(">>9"), 0, None),
    ("int64", None, 2, None),
    ("int64", Some(">>9"), 2, None),
    ("decimal", Some(">>9.99"), 0, Some(0)),
    ("decimal", Some(">>9.99"), 0, Some(2)),
    ("decimal", Some(">>9.99"), 0, Some(10)),
    ("decimal", None, 0, None),
    ("decimal", Some(">>9.99"), 3, Some(5)),
    ("decimal", None, 3, None),
    ("decimal", Some("->>,>>9.99"), 2, Some(2)),
    ("logical", None, 2, None),
    ("logical", Some("active/inactive"), 2, None),
    ("logical", Some("yes/no"), 0, None),
    ("logical", Some("yes/no"), 3, None),
    ("date", Some("99/99/9999"), 0, None),
    ("date", Some("99/99/9999"), 3, None),
    ("date", Some("99/99/99"), 2, None),
    ("date", None, 2, None),
    ("datetime", Some("99/99/9999 HH:MM:SS.SSS"), 0, None),
    ("datetime", Some("99/99/9999 HH:MM:SS.SSS"), 3, None),
    (
        "datetime-tz",
        Some("99/99/9999 HH:MM:SS.SSS+HH:MM"),
        0,
        None,
    ),
    (
        "datetime-tz",
        Some("99/99/9999 HH:MM:SS.SSS+HH:MM"),
        3,
        None,
    ),
    ("recid", Some(">>>>>>9"), 0, None),
    ("recid", Some(">>>>>>9"), 2, None),
];

fn width_cases() -> String {
    let mut text = String::from("ADD TABLE \"Widths\"\n  AREA \"Schema Area\"\n\n");
    for (at, (data_type, format, extent, decimals)) in WIDTH_CASES.iter().enumerate() {
        text.push_str(&format!(
            "ADD FIELD \"f{at}\" OF \"Widths\" AS {data_type}\n"
        ));
        if let Some(format) = format {
            text.push_str(&format!("  FORMAT \"{format}\"\n"));
        }
        if *extent > 0 {
            text.push_str(&format!("  EXTENT {extent}\n"));
        }
        if let Some(decimals) = decimals {
            text.push_str(&format!("  DECIMALS {decimals}\n"));
        }
        text.push_str(&format!("  ORDER {}\n\n", 10 * (at + 1)));
    }
    text
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn default_widths_match_openedge() {
    let place = place();
    let text = width_cases();
    let wanted = load(&text);
    let result = place.create("widths").and_then(|database| {
        let mut link = place.open(&database, Access::Develop)?;
        link.load(&text, &Cancel::default())
            .map_err(|e| e.to_string())?;
        dumped(link.as_mut())
    });
    place.remove("widths");
    let got = result.unwrap_or_else(|why| panic!("{why}"));
    let (schema, dump) = (wanted.schema(), got.schema());
    let (Some(ours), Some(theirs)) = (schema.table("Widths"), dump.table("Widths")) else {
        panic!("the table is there");
    };
    let mut wrong = Vec::new();
    for (field, case) in ours.fields.iter().zip(WIDTH_CASES) {
        let given = theirs.field(&field.display_name).and_then(|f| f.max_width);
        println!("  {case:?}: {given:?}");
        if given != default_max_width(field) {
            wrong.push(format!(
                "{case:?}: OpenEdge {given:?}, the rule {:?}",
                default_max_width(field)
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The text of the schema that a new database dumps after it loads `text`.
fn dump_after(place: &Place, name: &str, text: &str) -> String {
    let result = place.create(name).and_then(|database| {
        let mut link = place.open(&database, Access::Develop)?;
        let cancel = Cancel::default();
        link.load(text, &cancel).map_err(|e| e.to_string())?;
        link.dump(&cancel).map_err(|e| e.to_string())
    });
    place.remove(name);
    result.unwrap_or_else(|why| panic!("{why}"))
}

/// The attributes that differ, other than an order that is not set.
fn stored_apart(written: &str, dump: &str) -> Vec<String> {
    let changes = changes(&load(written), &load(dump), &[]);
    let mut found = Vec::new();
    for object in &changes.objects {
        for change in std::iter::once(object).chain(&object.members) {
            let own =
                |a: &&oxabl_schema_api::AttributeChange| !(a.keyword == "ORDER" && a.old.is_none());
            let attributes: Vec<_> = change.attributes.iter().filter(own).collect();
            let whole = !matches!(change.kind, None | Some(ChangeKind::Changed));
            if whole || !attributes.is_empty() {
                found.push(format!(
                    "{:?} {:?} {attributes:?}",
                    change.object, change.kind
                ));
            }
        }
    }
    found
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_schema_is_what_openedge_gives_back_after_a_load() {
    let place = place();
    let written = include_str!("../../image/tests/fixtures/stored.df");
    let dump = dump_after(&place, "stored", written);
    assert_eq!(stored_apart(written, &dump), Vec::<String>::new());
    let kept = include_str!("../../image/tests/fixtures/stored.dump.df");
    assert_eq!(stored_apart(kept, &dump), Vec::<String>::new());

    // The end of the file needs a database with encryption, and one format has a space too many.
    let sports =
        include_str!("../../image/tests/fixtures/sp2k.df").replace("+HH:MM \"", "+HH:MM\"");
    let end = sports.find("UPDATE INDEX ").unwrap_or(sports.len());
    let in_areas: Vec<&str> = (sports[..end].lines())
        .map(|line| match line.starts_with("  AREA ") {
            true => "  AREA \"Data\"",
            false => line,
        })
        .collect();
    let sports = in_areas.join("\n") + "\n";
    let dump = dump_after(&place, "sports", &sports);
    assert_eq!(stored_apart(&sports, &dump), Vec::<String>::new());
}

/// The cases whose scripts read or write numbers and dates, in a session
/// with European numbers and dates in day, month, year order.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn scripts_ignore_the_formats_of_the_session() {
    let place = Place {
        options: " -E -d dmy",
        ..place()
    };
    prove_with(
        &place,
        &[
            "type-change",
            "type-change-primary",
            "date-text",
            "extent",
            "extent-mandatory",
            "becomes-mandatory",
            "add-mandatory-field",
            "narrower",
            "narrower-number",
            "drop-field",
            "drop-table",
        ],
    );
}

/// Triggers on `Item` whose procedures are not there.
const MISSING_TRIGGERS: &str = "UPDATE TABLE \"Item\"\n  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"missing/crItem.p\" CRC \"?\"\n  TABLE-TRIGGER \"WRITE\" NO-OVERRIDE PROCEDURE \"missing/wrItem.p\" CRC \"?\"\n  TABLE-TRIGGER \"FIND\" NO-OVERRIDE PROCEDURE \"missing/fnItem.p\" CRC \"?\"\n\nUPDATE FIELD \"Name\" OF \"Item\"\n  FIELD-TRIGGER \"ASSIGN\" NO-OVERRIDE PROCEDURE \"missing/asName.p\" CRC \"?\"\n\n";

/// Runs the plan of a case on a database whose triggers are not there, the
/// trigger that fires on a read among them. With `triggers_on`, the scripts
/// lose the statements that turn them off.
fn run_with_missing_triggers(place: &Place, name: &str, triggers_on: bool) -> Result<(), String> {
    let base = read("base.df").ok_or("no base")?;
    let to_text = read(&format!("{name}.df")).ok_or("no case")?;
    let mut migration = plan_of(&load(&base), &load(&to_text), &[]);
    let off = [
        "DISABLE TRIGGERS FOR LOAD OF Item.\n",
        "DISABLE TRIGGERS FOR DUMP OF Item.\n",
    ];
    for script in &mut migration.scripts {
        assert!(
            off.iter().all(|line| script.abl.contains(line)),
            "{}",
            script.name
        );
        if triggers_on {
            script.abl = off
                .iter()
                .fold(script.abl.clone(), |abl, line| abl.replace(line, ""));
        }
    }
    let database = place.create(&format!("{name}-triggers"))?;
    let mut link = place.open(&database, Access::Develop)?;
    link.load(&base, &Cancel::default())
        .map_err(|e| format!("from: {e}"))?;
    let run = (link.run(DATA, &Cancel::default())).map_err(|e| e.to_string())?;
    if !run.passed {
        return Err(format!("the rows: {}", run.output));
    }
    link.load(MISSING_TRIGGERS, &Cancel::default())
        .map_err(|e| format!("triggers: {e}"))?;
    migrate(link, &migration).map(|_| ())
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn scripts_do_not_run_the_schema_triggers_of_the_table() {
    let place = place();
    let mut failed = Vec::new();
    for name in ["type-change", "becomes-mandatory"] {
        let with = run_with_missing_triggers(&place, name, false);
        let without = run_with_missing_triggers(&place, name, true);
        place.remove(&format!("{name}-triggers"));
        println!("{name}: with the statement {with:?}, without it {without:?}");
        if let Err(why) = with {
            failed.push(format!("{name} fails with the statement: {why}"));
        }
        match without {
            Ok(()) => failed.push(format!("{name} passes without the statement")),
            Err(why) if why.contains(" failed:\n") => {}
            Err(why) => failed.push(format!("{name} fails before its script: {why}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A table `Item` with a key and the field `Amt` of the type `kind`, and one
/// index on `Amt` whose attributes `index` gives.
fn typed(kind: &str, extent: &str, index: &str) -> String {
    let format = match kind {
        "integer" | "int64" => "->,>>>,>>>,>>9",
        "decimal" => "->>,>>9.99",
        "date" => "99/99/99",
        "datetime" => "99/99/9999 HH:MM:SS.SSS",
        "datetime-tz" => "99/99/9999 HH:MM:SS.SSS+HH:MM",
        _ => "x(12)",
    };
    let initial = match kind {
        "character" => "\"\"",
        "date" | "datetime" | "datetime-tz" => "?",
        _ => "\"0\"",
    };
    let extent = if kind == "decimal" {
        format!("DECIMALS 2\n  {extent}")
    } else {
        extent.to_string()
    };
    format!(
        "ADD TABLE \"Item\"\n  AREA \"Data\"\n  DUMP-NAME \"item\"\n\nADD FIELD \"Num\" OF \"Item\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD FIELD \"Amt\" OF \"Item\" AS {kind}\n  FORMAT \"{format}\"\n  INITIAL {initial}\n  {extent}\n  ORDER 20\n\nADD INDEX \"Num\" ON \"Item\"\n  AREA \"Index\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"Num\" ASCENDING\n\nADD INDEX \"Amt\" ON \"Item\"\n  AREA \"Index\"\n  {index}\n  INDEX-FIELD \"Amt\" ASCENDING\n\n"
    )
}

/// A database of `from` with the rows that `rows` makes, and the plan to `to`.
fn with_rows(
    place: &Place,
    name: &str,
    (from, to): (&str, &str),
    rows: &str,
) -> Result<(Box<dyn Link>, Migration), String> {
    let migration = plan_of(&load(from), &load(to), &[]);
    let database = place.create(name)?;
    let mut link = place.open(&database, Access::Develop)?;
    link.load(from, &Cancel::default())
        .map_err(|e| format!("from: {e}"))?;
    ran(link.as_mut(), rows)?;
    Ok((link, migration))
}

/// Runs a program that must pass, and gives what it printed.
fn ran(link: &mut dyn Link, abl: &str) -> Result<String, String> {
    let run = (link.run(abl, &Cancel::default())).map_err(|e| e.to_string())?;
    if run.passed {
        Ok(run.output)
    } else {
        Err(format!("{abl}\n{}", run.output))
    }
}

/// What a script printed, and whether it passed.
fn tried(link: &mut dyn Link, migration: &Migration, name: &str) -> Result<(bool, String), String> {
    let script = (migration.scripts.iter())
        .find(|s| s.name == name)
        .ok_or_else(|| format!("{name}: no such script"))?;
    let run = (link.run(&script.abl, &Cancel::default())).map_err(|e| e.to_string())?;
    Ok((run.passed, run.output))
}

/// Fails the test with the reason of an error.
fn settled(result: Result<(), String>) {
    if let Err(why) = result {
        panic!("{why}");
    }
}

/// A database of `from`, its rows, and the plan to `to`, with the pre-deploy section loaded.
fn started(
    place: &Place,
    name: &str,
    kinds: (&str, &str),
    rows: &str,
) -> Result<(Box<dyn Link>, Migration), String> {
    let (from, to) = (typed(kinds.0, "", ""), typed(kinds.1, "", ""));
    let (mut link, migration) = with_rows(place, name, (&from, &to), rows)?;
    load_section(link.as_mut(), &migration, SectionKind::PreDeploy)?;
    Ok((link, migration))
}

fn copy_of(link: &mut dyn Link, migration: &Migration) -> Result<(bool, String), String> {
    tried(link, migration, "copy-item-amt")
}

fn set_amt(link: &mut dyn Link, num: u32, value: &str) -> Result<(), String> {
    let abl = format!(
        "FIND Item WHERE Item.Num = {num} EXCLUSIVE-LOCK. Item.Amt = {}.",
        abl_text(value)
    );
    ran(link, &abl).map(|_| ())
}

/// Fails unless `check` passes as a program.
fn holds(link: &mut dyn Link, check: &str) -> Result<(), String> {
    ran(link, check).map(|_| ())
}

fn needs(passed: bool, wanted: bool, what: &str, output: &str) -> Result<(), String> {
    if passed == wanted {
        Ok(())
    } else {
        Err(format!("{what}: passed is {passed}: {output}"))
    }
}

fn stop_and_run_again(place: &Place) -> Result<(), String> {
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = \"12\".\nCREATE Item. ASSIGN Item.Num = 2 Item.Amt = \"N/A\".\n";
    let (mut link, migration) = started(place, "stop", ("character", "integer"), rows)?;
    let (passed, output) = copy_of(link.as_mut(), &migration)?;
    needs(passed, false, "a value that does not convert", &output)?;
    if !(output.contains("N/A") && output.contains("Item.Amt")) {
        return Err(format!("the value and the field are not named: {output}"));
    }
    let image = dumped(link.as_mut())?;
    let kept = (image.schema().table("Item")).and_then(|table| table.field("Amt").cloned());
    if kept.map(|field| field.data_type) != Some(SchemaType::Character) {
        return Err("the old field is not there".into());
    }
    set_amt(link.as_mut(), 2, "7")?;
    for (written, again) in [("2 rows written.", false), ("0 rows written.", true)] {
        let (passed, output) = copy_of(link.as_mut(), &migration)?;
        needs(passed, true, "a copy of values that convert", &output)?;
        if !output.contains(written) {
            return Err(format!("copy again {again}: {output}"));
        }
    }
    set_amt(link.as_mut(), 1, "13")?;
    let (passed, output) = copy_of(link.as_mut(), &migration)?;
    needs(passed, true, "the copy after a late write", &output)?;
    if !output.contains("1 rows written.") {
        return Err(format!(
            "the copy writes more than the changed row: {output}"
        ));
    }
    load_section(link.as_mut(), &migration, SectionKind::Offline)?;
    let check = "FIND Item WHERE Item.Num = 1. IF Item.Amt <> 13 THEN RETURN ERROR.\nFIND Item WHERE Item.Num = 2. IF Item.Amt <> 7 THEN RETURN ERROR.\n";
    holds(link.as_mut(), check)
}

fn names_passed_on(place: &Place) -> Result<(), String> {
    let table = |name: &str| {
        typed("integer", "", "")
            .replace("  DUMP-NAME \"item\"\n", "")
            .replace("Item", name)
    };
    let from = [table("Active"), table("Archive")].concat();
    let to = [table("Archive"), table("Attic")].concat();
    let rows = "CREATE Active. ASSIGN Active.Num = 1 Active.Amt = 11.\nCREATE Archive. ASSIGN Archive.Num = 1 Archive.Amt = 22.\n";
    let (link, _) = with_rows(place, "passed-on", (&from, &to), rows)?;
    let renames = [
        rename(ObjectKind::Table, None, "Active", "Archive"),
        rename(ObjectKind::Table, None, "Archive", "Attic"),
    ];
    let migration = plan_of(&load(&from), &load(&to), &renames);
    let mut link = migrate(link, &migration)?;
    let check = "FIND Archive. IF Archive.Amt <> 11 THEN RETURN ERROR.\nFIND Attic. IF Attic.Amt <> 22 THEN RETURN ERROR.\n";
    holds(link.as_mut(), check)
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn equal_tables_that_pass_their_names_on_keep_their_rows() {
    let place = place();
    let result = names_passed_on(&place);
    place.remove("passed-on");
    settled(result);
}

/// The dump names of the tables after a migration from `before` to `after`.
fn dump_names_of(
    place: &Place,
    before: &str,
    after: &str,
    renames: &[RenameHint],
) -> Result<Vec<String>, String> {
    let (mut link, _) = with_rows(place, "dump-names", (before, after), "")?;
    let migration = plan_of(&load(before), &load(after), renames);
    if !migration.blockers.is_empty() {
        return Err(format!("{:?}", migration.blockers));
    }
    link = migrate(link, &migration)?;
    let image = dumped(link.as_mut())?;
    Ok((image.schema().tables())
        .map(|(_, table)| format!("{} {:?}", table.display_name, table.dump_name))
        .collect())
}

/// OpenEdge refuses a dump name that another table has, or gives a new table another one.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn dump_names_pass_from_one_table_to_another() {
    let place = place();
    let table = |name: &str, dump: &str| {
        (typed("integer", "", "").replace("\"item\"", &format!("\"{dump}\""))).replace("Item", name)
    };
    let both = |one: &str, two: &str| [table("Aone", one), table("Btwo", two)].concat();
    let mut wrong = Vec::new();
    let renamed = |old: &str, new: &str| vec![rename(ObjectKind::Table, None, old, new)];
    for (before, after, renames) in [
        (table("Item", "item"), table("Product", "item"), vec![]),
        (both("x", "y"), both("y", "x"), vec![]),
        (both("x", "y"), both("y", "z"), vec![]),
        (both("x", "y"), table("Btwo", "x"), vec![]),
        // A table that takes the name of a dropped one, and a new table under an old name.
        (both("x", "y"), table("Btwo", "y"), renamed("Aone", "Btwo")),
        (
            table("Aone", "x"),
            [table("Aone", "x"), table("Cthree", "c")].concat(),
            renamed("Aone", "Cthree"),
        ),
    ] {
        let wanted: Vec<String> = (load(&after).schema().tables())
            .map(|(_, table)| format!("{} {:?}", table.display_name, table.dump_name))
            .collect();
        let found = dump_names_of(&place, &before, &after, &renames);
        place.remove("dump-names");
        if found.as_ref() != Ok(&wanted) {
            wrong.push(format!("{wanted:?}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A copy that cannot convert a value fails and says which, the old field stays,
/// and a copy that runs again writes only the rows that changed since.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_copy_stops_at_a_value_that_does_not_convert_and_runs_again_for_the_changed_rows() {
    let place = place();
    let result = stop_and_run_again(&place);
    place.remove("stop");
    settled(result);
}

fn too_big_for_an_integer(place: &Place) -> Result<(), String> {
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = 3000000000.\n";
    let (mut link, migration) = started(place, "big", ("int64", "integer"), rows)?;
    let (passed, output) = copy_of(link.as_mut(), &migration)?;
    needs(
        passed,
        false,
        "a number that an integer cannot hold",
        &output,
    )?;
    if output.contains("3000000000") {
        Ok(())
    } else {
        Err(format!("the number is not named: {output}"))
    }
}

/// A number that the new type cannot hold makes the copy fail: OpenEdge gives
/// the unknown value and no error.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_number_that_the_new_type_cannot_hold_stops_the_copy() {
    let place = place();
    let result = too_big_for_an_integer(&place);
    place.remove("big");
    settled(result);
}

fn text_to_a_date(place: &Place) -> Result<(), String> {
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = \"25/12/2024\".\nCREATE Item. ASSIGN Item.Num = 2 Item.Amt = \"\".\n";
    let (mut link, mut migration) = started(place, "dates", ("character", "date"), rows)?;
    let (passed, output) = copy_of(link.as_mut(), &migration)?;
    needs(
        passed,
        false,
        "a day-first date in the month-first format",
        &output,
    )?;
    for script in &mut migration.scripts {
        script.abl = script.abl.replace("INITIAL \"mdy\"", "INITIAL \"dmy\"");
    }
    let (passed, output) = copy_of(link.as_mut(), &migration)?;
    needs(
        passed,
        true,
        "the same date in the day-first format",
        &output,
    )?;
    let check = "FIND Item WHERE Item.Num = 1. IF Item.Amt-mig <> DATE(12, 25, 2024) THEN RETURN ERROR.\nFIND Item WHERE Item.Num = 2. IF Item.Amt-mig <> ? THEN RETURN ERROR.\n";
    holds(link.as_mut(), check)
}

/// A copy of text reads the format at the top of its script.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_copy_of_text_to_a_date_reads_the_format_at_its_top() {
    let place = place();
    let result = text_to_a_date(&place);
    place.remove("dates");
    settled(result);
}

fn year_by_order(place: &Place) -> Result<(), String> {
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = \"0\".\n";
    let (mut link, mut migration) = started(place, "years", ("character", "date"), rows)?;
    for script in &mut migration.scripts {
        script.abl = script.abl.replace("INITIAL \"mdy\"", "INITIAL \"ymd\"");
    }
    for (value, copies) in [
        ("30/01/02", false),
        ("2030/01/02", true),
        ("01/02/2030", false),
    ] {
        set_amt(link.as_mut(), 1, value)?;
        let (passed, output) = copy_of(link.as_mut(), &migration)?;
        needs(
            passed,
            copies,
            &format!("{value} in the year-first format"),
            &output,
        )?;
    }
    Ok(())
}

/// The year of a text date has four digits where the date order of the script puts it.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_copy_of_text_to_a_date_looks_for_the_year_where_the_order_puts_it() {
    let place = place();
    let result = year_by_order(&place);
    place.remove("years");
    settled(result);
}

fn duplicates(place: &Place) -> Result<(), String> {
    let (from, to) = (typed("character", "", ""), typed("character", "", "UNIQUE"));
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = \"a\".\nCREATE Item. ASSIGN Item.Num = 2 Item.Amt = \"a\".\n";
    let (mut link, migration) = with_rows(place, "dup", (&from, &to), rows)?;
    let check = (migration.scripts.iter())
        .map(|s| s.name.as_str())
        .find(|name| name.starts_with("check-"))
        .ok_or("no check")?;
    let (passed, output) = tried(link.as_mut(), &migration, check)?;
    needs(passed, false, "a unique check over duplicates", &output)?;
    if output.contains("Duplicate:") {
        Ok(())
    } else {
        Err(format!("the duplicate is not listed: {output}"))
    }
}

/// A check that finds a row fails, and lists it.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_check_that_finds_a_duplicate_fails_its_step() {
    let place = place();
    let result = duplicates(&place);
    place.remove("dup");
    settled(result);
}

fn lossy_copy(place: &Place) -> Result<(), String> {
    let (from, to) = (typed("decimal", "", ""), typed("integer", "", ""));
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = 2.5.\n";
    let (mut link, migration) = with_rows(place, "lossy", (&from, &to), rows)?;
    if !migration.risks.iter().any(|r| r.code == "MG032") {
        return Err(format!("no data loss risk: {:?}", migration.risks));
    }
    let (passed, output) = tried(link.as_mut(), &migration, "export-item-amt")?;
    needs(passed, true, "the export", &output)?;
    let written = place.shell(&format!("cat {}/Item-Amt.d", place.folder("lossy")))?;
    if written.contains("2.5") {
        Ok(())
    } else {
        Err(format!("the export holds {written:?}"))
    }
}

fn export_again(place: &Place) -> Result<(), String> {
    let (from, to) = (typed("decimal", "", ""), typed("integer", "", ""));
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = 2.5.\n";
    let (mut link, migration) = with_rows(place, "again", (&from, &to), rows)?;
    let steps: Vec<&str> = migration.steps.iter().map(|s| s.name.as_str()).collect();
    let (first, again) = ("Run export-item-amt", "Run export-item-amt again");
    let offline = "Load the offline section";
    let at = |name: &str| steps.iter().position(|step| *step == name);
    if !(at(first) < at(again) && at(again) < at(offline) && at(again).is_some()) {
        return Err(format!("the export does not run again: {steps:?}"));
    }
    let file = format!("{}/Item-Amt.d", place.folder("again"));
    let (passed, output) = tried(link.as_mut(), &migration, "export-item-amt")?;
    needs(passed, true, "the first export", &output)?;
    ran(
        link.as_mut(),
        "FIND Item WHERE Item.Num = 1 EXCLUSIVE-LOCK. Item.Amt = 3.5.\nCREATE Item. ASSIGN Item.Num = 2 Item.Amt = 4.5.\n",
    )?;
    place.shell(&format!("mkdir {file}.new"))?;
    let (passed, output) = tried(link.as_mut(), &migration, "export-item-amt")?;
    needs(
        passed,
        false,
        "an export that cannot open its new file",
        &output,
    )?;
    let kept = place.shell(&format!("cat {file}"))?;
    if !kept.contains("2.5") || kept.contains("3.5") {
        return Err(format!("the file of the first run is not kept: {kept:?}"));
    }
    place.shell(&format!("rmdir {file}.new"))?;
    let (passed, output) = tried(link.as_mut(), &migration, "export-item-amt")?;
    needs(passed, true, "the export again", &output)?;
    let written = place.shell(&format!("cat {file}"))?;
    if !(written.contains("3.5") && written.contains("4.5")) || written.contains("2.5") {
        return Err(format!(
            "the values written in between are not there: {written:?}"
        ));
    }
    place.shell(&format!("test ! -e {file}.new"))?;
    Ok(())
}

/// The export of data that the offline section drops runs again after the clients stop. A value
/// written between the two runs is in the file, and a run that stops leaves the first file.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn an_export_runs_again_and_keeps_the_first_file_when_it_stops() {
    let place = place();
    let result = export_again(&place);
    place.remove("again");
    settled(result);
}

/// A copy that keeps less than the old field holds is data loss, and the
/// export of the old values runs.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_copy_that_keeps_less_exports_the_old_values_first() {
    let place = place();
    let result = lossy_copy(&place);
    place.remove("lossy");
    settled(result);
}

/// The new type of a field of text, the values that stop the copy, and the
/// values that copy with what they become.
struct Fit {
    to: &'static str,
    stops: &'static [&'static str],
    copies: &'static [(&'static str, &'static str)],
}

const FITS: [Fit; 6] = [
    Fit {
        to: "integer",
        stops: &[
            "1.5",
            "2.4999",
            "1,5",
            "1e3",
            "0x1F",
            "$5",
            "99999999999",
            "1.234,5",
        ],
        copies: &[
            ("12-", "-12"),
            ("1,234", "1234"),
            ("1.0", "1"),
            (" 7 ", "7"),
            ("1,234,567", "1234567"),
        ],
    },
    Fit {
        to: "int64",
        stops: &["1.5", "1,5"],
        copies: &[("1,234", "1234")],
    },
    Fit {
        to: "decimal",
        stops: &["1.234", "1.123456789012345", "1,5"],
        copies: &[("1,234.5", "1234.5"), ("1.50", "1.5"), ("-0.25", "-0.25")],
    },
    Fit {
        to: "date",
        stops: &[
            "12/31/2026 10:00",
            "13/31/2026",
            "01/01/30",
            "1/2/3",
            "12/31/076",
            "010230",
            "13322030",
            "01022030T10:00",
            "01022030Z",
            "01/02/2030T10:00",
            "01/02/30+01",
            "01/02/2030\t10",
        ],
        copies: &[
            ("12/31/2026", "DATE(12, 31, 2026)"),
            ("01022030", "DATE(1, 2, 2030)"),
            ("01022030 ", "DATE(1, 2, 2030)"),
            ("12312030\t", "DATE(12, 31, 2030)"),
        ],
    },
    Fit {
        to: "datetime",
        stops: &[
            "01/01/30 10:00:00.000",
            "1/2/3 10:00:00.000",
            "01/01/30+01",
            "12/31/2026 10:00-05:00",
            "12/31/2026 10:00Z",
        ],
        copies: &[
            (
                "12/31/2026 10:00:00.000",
                "DATETIME(12, 31, 2026, 10, 0, 0, 0)",
            ),
            ("01022030T10:00", "DATETIME(1, 2, 2030, 10, 0, 0, 0)"),
            (" 12-31-2026 10:00", "DATETIME(12, 31, 2026, 10, 0, 0, 0)"),
        ],
    },
    Fit {
        to: "datetime-tz",
        stops: &["01/01/30 10:00:00.000+01:00", "1/2/3 10:00:00.000+01:00"],
        copies: &[(
            "12/31/2026 10:00:00.000+00:00",
            "DATETIME-TZ(12, 31, 2026, 10, 0, 0, 0, 0)",
        )],
    },
];

/// What goes wrong when the copy of text to `fit.to` treats its values.
fn fit_problems(place: &Place, fit: &Fit) -> Result<Vec<String>, String> {
    let rows = "CREATE Item. ASSIGN Item.Num = 1 Item.Amt = \"0\".\n";
    let name = format!("fit-{}", fit.to);
    let (mut link, migration) = started(place, &name, ("character", fit.to), rows)?;
    let mut wrong = Vec::new();
    for value in fit.stops {
        set_amt(link.as_mut(), 1, value)?;
        let (passed, output) = copy_of(link.as_mut(), &migration)?;
        // A message shows a tab as blanks.
        let named = value.split('\t').all(|part| output.contains(part));
        if passed || !named {
            wrong.push(format!("{}: {value:?} copies ({passed}): {output}", fit.to));
        }
    }
    for (value, becomes) in fit.copies {
        set_amt(link.as_mut(), 1, value)?;
        let (passed, output) = copy_of(link.as_mut(), &migration)?;
        let check = format!(
            "FIND Item WHERE Item.Num = 1. IF Item.Amt-mig <> {becomes} THEN RETURN ERROR."
        );
        let held = holds(link.as_mut(), &check);
        if !passed || held.is_err() {
            wrong.push(format!(
                "{}: {value:?} does not become {becomes}: {output} {held:?}",
                fit.to
            ));
        }
    }
    Ok(wrong)
}

/// Text that ABL converts with no error and no unknown value, though it keeps
/// less than the text says: the copy stops at it.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_copy_of_text_stops_at_a_value_that_it_would_change() {
    let place = place();
    let mut wrong = Vec::new();
    for fit in &FITS {
        let found = fit_problems(&place, fit);
        place.remove(&format!("fit-{}", fit.to));
        match found {
            Ok(more) => wrong.extend(more),
            Err(why) => wrong.push(format!("{}: {why}", fit.to)),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An ABL string literal.
fn abl_text(text: &str) -> String {
    format!("\"{}\"", text.replace('~', "~~").replace('"', "~\""))
}
