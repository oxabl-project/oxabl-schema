//! Plans between pairs of schemas, from end to end: the sections load in
//! order and give the target, `down` goes back, and every script parses.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::{check_down, check_scripts, check_sections, load, plan_of, rename};
use oxabl_schema::{AttrText, DfEdit, Field, ObjectRef, SchemaType, Table};
use oxabl_schema_api::{
    Migration, MigrationScript, MigrationStep, ObjectKind, RenameHint, ScriptPhase, SectionKind,
    StepAction,
};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{bundle, changes, likely_renames};

use SectionKind::{Offline, PostDeploy, PreDeploy, Trigger};

/// A case: the name of its files, the sections, risks that it must have, and
/// the scripts.
type Case = (
    &'static str,
    &'static [SectionKind],
    &'static [&'static str],
    &'static [&'static str],
);

const CASES: &[Case] = &[
    ("add-table", &[PreDeploy], &["MG001"], &[]),
    ("add-field", &[PreDeploy], &["MG003"], &[]),
    (
        "add-mandatory-field",
        &[PreDeploy, PostDeploy],
        &["MG003", "MG019"],
        &["fill-item-weight"],
    ),
    (
        "add-unique-index",
        &[PreDeploy],
        &["MG005", "MG029"],
        &["check-item-code"],
    ),
    ("add-inactive-index", &[PreDeploy], &["MG004"], &[]),
    (
        "type-change",
        &[PreDeploy, Offline],
        &["MG015"],
        &["copy-item-price"],
    ),
    (
        "type-change-primary",
        &[PreDeploy, Offline],
        &["MG015"],
        &["copy-item-itemnum", "check-item-itemnum"],
    ),
    ("int64", &[PreDeploy], &["MG017"], &[]),
    ("int64-extent", &[PreDeploy], &["MG017"], &[]),
    (
        "int64-drop-index",
        &[PreDeploy, PostDeploy],
        &["MG017", "MG013"],
        &[],
    ),
    (
        "date-text",
        &[PreDeploy, Offline],
        &["MG015"],
        &["copy-item-since"],
    ),
    ("drop-field", &[Offline], &["MG011"], &["export-item-code"]),
    ("drop-table", &[PostDeploy], &["MG012"], &["export-note"]),
    (
        "becomes-mandatory",
        &[PostDeploy],
        &["MG019"],
        &["fill-item-name"],
    ),
    ("narrower", &[PreDeploy], &["MG026"], &["width-item-name"]),
    (
        "case-insensitive",
        &[Offline],
        &["MG020"],
        &["check-item-name"],
    ),
    (
        "extent",
        &[PreDeploy, Offline],
        &["MG018"],
        &["copy-item-tags"],
    ),
    ("trigger", &[Trigger], &["MG008"], &[]),
    ("sequences", &[PreDeploy], &["MG002", "MG028"], &[]),
    ("label", &[PreDeploy], &["MG006"], &[]),
    ("fewer-decimals", &[PreDeploy], &["MG030"], &[]),
    ("narrower-sequence", &[PreDeploy], &["MG031"], &[]),
    (
        "new-primary",
        &[Offline],
        &["MG023", "MG029"],
        &["check-item-code"],
    ),
    ("activate", &[], &["MG005"], &[]),
    ("validation", &[PostDeploy], &["MG007"], &[]),
    ("drop-index", &[PostDeploy], &["MG013"], &[]),
    ("reshape-index", &[Offline], &["MG021"], &[]),
    ("rename-field", &[PostDeploy], &["MG009"], &[]),
    ("rename-table", &[Offline], &["MG010"], &[]),
    ("move-area", &[], &["MG025"], &[]),
    ("lob-area", &[], &["MG025"], &[]),
    (
        "narrower-number",
        &[PreDeploy],
        &["MG026"],
        &["width-item-price"],
    ),
    (
        "extent-mandatory",
        &[PostDeploy],
        &["MG019"],
        &["fill-item-tags"],
    ),
];

fn renames_of(name: &str) -> Vec<RenameHint> {
    match name {
        "rename-field" => vec![rename(ObjectKind::Field, Some("Item"), "Code", "Sku")],
        "rename-table" => vec![rename(ObjectKind::Table, None, "Note", "Memo")],
        _ => Vec::new(),
    }
}

fn read(name: &str) -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/cases")
        .join(name);
    std::fs::read_to_string(path).ok()
}

#[test]
fn every_case_plans_and_proves() {
    let base = read("base.df").expect("the base is there");
    for &(name, sections, risks, scripts) in CASES {
        let from_text = read(&format!("{name}.from.df")).unwrap_or_else(|| base.clone());
        let to_text = read(&format!("{name}.df")).expect("the case is there");
        let (from, to) = (load(&from_text), load(&to_text));
        let migration = plan_of(&from, &to, &renames_of(name));
        let kinds: Vec<SectionKind> = migration.sections.iter().map(|s| s.kind).collect();
        let codes: Vec<&str> = migration.risks.iter().map(|r| r.code.as_str()).collect();
        let names: Vec<&str> = migration.scripts.iter().map(|s| s.name.as_str()).collect();
        let shown = format!("{name}: {kinds:?} {codes:?} {names:?}\n{}", migration.up);
        assert_eq!(kinds, sections, "{shown}");
        assert!(risks.iter().all(|c| codes.contains(c)), "{shown}");
        assert!(!codes.contains(&"MG000"), "{shown}");
        assert_eq!(names, scripts, "{shown}");
        assert!(migration.blockers.is_empty(), "{shown}");
        check_sections(&from, &to, &migration).unwrap_or_else(|e| panic!("{name}: {e}"));
        check_down(&from, &to, &migration).unwrap_or_else(|e| panic!("{name}: {e}"));
        check_scripts(&migration).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// `base.dump` is the dump of `base.df` from OpenEdge 12.8.9, which spells
/// out the width of each field.
#[test]
fn a_width_that_openedge_gives_is_no_change() {
    let base = load(&read("base.df").expect("the base is there"));
    let dump = load(&read("base.dump").expect("the dump is there"));
    let found = changes(&dump, &base, &[]);
    assert!(found.objects.is_empty(), "{:#?}", found.objects);
    let migration = plan_of(&dump, &base, &[]);
    assert!(migration.sections.is_empty(), "{}", migration.up);
    let narrower = load(&read("narrower.df").expect("the case is there"));
    let migration = plan_of(&dump, &narrower, &[]);
    assert!(migration.blockers.is_empty(), "{:?}", migration.blockers);
    assert!(
        migration.up.contains("FORMAT \"x(20)\"") && !migration.up.contains("MAX-WIDTH"),
        "{}",
        migration.up
    );
}

#[test]
fn what_a_delta_cannot_do_is_a_blocker() {
    let base = load(&read("base.df").expect("the base is there"));
    let to = load(&read("clear-area.df").expect("the case is there"));
    let migration = plan_of(&base, &to, &[]);
    assert_eq!(migration.blockers.len(), 1, "{:?}", migration.blockers);
    assert!(migration.blockers[0].contains("AREA"));
    assert!(migration.sections.is_empty());
}

#[test]
fn a_bundle_holds_the_steps_and_the_files() {
    let base = load(&read("base.df").expect("the base is there"));
    let to = load(&read("type-change.df").expect("the case is there"));
    let migration = plan_of(&base, &to, &[]);
    let files = bundle(&migration);
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "README.md",
            "migration.json",
            "up.df",
            "down.df",
            "1-pre-deploy.df",
            "4-offline.df",
            "during/01-copy-item-price.p"
        ]
    );
    let readme = &files[0].text;
    let at = |text: &str| {
        readme
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {readme}"))
    };
    assert!(at("`1-pre-deploy.df`") < at("Run `during/01-copy-item-price.p`."));
    assert!(at("Run `during/01-copy-item-price.p`.") < at("`4-offline.df`"));
    let json: serde_json::Value = serde_json::from_str(&files[1].text).expect("the JSON parses");
    assert_eq!(json["sections"].as_array().map(Vec::len), Some(2));
    let names: Vec<&str> = json["steps"]
        .as_array()
        .expect("the steps are there")
        .iter()
        .filter_map(|step| step["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Load the pre-deploy section",
            "Run copy-item-price",
            "Run copy-item-price again",
            "Load the offline section"
        ]
    );
}

/// The steps of every case: scripts on the old schema come first, copies and
/// fills come after the pre-deploy section and ahead of the post-deploy one,
/// index builds come before the offline section, area moves after it.
#[test]
fn every_case_runs_its_steps_in_one_order() {
    let base = read("base.df").expect("the base is there");
    let mut seen = std::collections::BTreeSet::new();
    for &(name, _, _, _) in CASES {
        let from_text = read(&format!("{name}.from.df")).unwrap_or_else(|| base.clone());
        let to_text = read(&format!("{name}.df")).expect("the case is there");
        let (from, to) = (load(&from_text), load(&to_text));
        let migration = plan_of(&from, &to, &renames_of(name));
        let rank: Vec<u8> = migration
            .steps
            .iter()
            .map(|step| rank_of(&migration, step))
            .collect();
        assert!(
            rank.windows(2).all(|pair| pair[0] <= pair[1]),
            "{name}: {:?}",
            migration.steps
        );
        let run: std::collections::BTreeSet<&str> = migration
            .steps
            .iter()
            .filter_map(|step| match &step.action {
                StepAction::Script { name } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let written: std::collections::BTreeSet<&str> =
            migration.scripts.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(run, written, "{name}: every script is a step");
        seen.extend(rank);
    }
    for rank in 0..=8 {
        assert!(
            seen.contains(&rank),
            "no case has a step of rank {rank}: {seen:?}"
        );
    }
}

fn rank_of(migration: &Migration, step: &MigrationStep) -> u8 {
    let phase = |name: &str| {
        migration
            .scripts
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.phase)
    };
    match &step.action {
        StepAction::Script { .. } if step.name.ends_with(" again") => {
            let at = migration.steps.iter().position(|s| std::ptr::eq(s, step));
            let post = |s: &MigrationStep| {
                matches!(
                    &s.action,
                    StepAction::Load {
                        section: PostDeploy
                    }
                )
            };
            let before_post = at.is_some_and(|at| migration.steps[at..].iter().any(post));
            if before_post { 3 } else { 6 }
        }
        StepAction::Script { name } => match phase(name) {
            Some(ScriptPhase::Before) => 0,
            Some(ScriptPhase::During) => 2,
            _ => 9,
        },
        StepAction::Load { section: PreDeploy } => 1,
        StepAction::Load { section: Trigger } => 3,
        StepAction::Load {
            section: PostDeploy,
        } => 4,
        StepAction::ActivateIndex { .. } => 5,
        StepAction::Load { section: Offline } => 7,
        StepAction::Move { .. } | StepAction::ForPerson { .. } => 8,
    }
}

/// A migration that a project saved before scripts had a `During` phase says
/// `Before` for its copy script. It runs after the pre-deploy section.
#[test]
fn an_old_saved_copy_script_runs_after_the_pre_deploy_section() {
    let base = load(&read("base.df").expect("the base is there"));
    let to = load(&read("type-change.df").expect("the case is there"));
    let saved = oxabl_schema_api::MigrationScript {
        name: "copy-item-price".to_string(),
        phase: ScriptPhase::Before,
        abl: "/* changed by a person */".to_string(),
        generated: false,
    };
    let mine = oxabl_schema_api::MigrationScript {
        name: "check-orders".to_string(),
        phase: ScriptPhase::Before,
        abl: "/* a check */".to_string(),
        generated: false,
    };
    let migration = oxabl_schema_migrate::plan(
        oxabl_schema_migrate::Side {
            name: &oxabl_schema_api::VersionRef::Empty,
            image: &base,
        },
        oxabl_schema_migrate::Side {
            name: &oxabl_schema_api::VersionRef::Empty,
            image: &to,
        },
        &[],
        &[saved, mine],
    );
    let copy = migration
        .scripts
        .iter()
        .find(|s| s.name == "copy-item-price")
        .expect("the copy");
    assert_eq!(
        (copy.phase, copy.abl.as_str()),
        (ScriptPhase::During, "/* changed by a person */")
    );
    let names: Vec<&str> = migration.steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names[0], "Run check-orders", "{names:?}");
    assert_eq!(names[1], "Load the pre-deploy section", "{names:?}");
    assert_eq!(names[2], "Run copy-item-price", "{names:?}");
}

/// A script is generated when its text is the one the app writes, whatever a client says.
#[test]
fn a_script_is_generated_only_with_the_text_that_the_app_wrote() {
    let base = load(&read("base.df").expect("the base is there"));
    let to = load(&read("type-change.df").expect("the case is there"));
    let planned = |given: &[MigrationScript]| {
        oxabl_schema_migrate::plan(
            oxabl_schema_migrate::Side {
                name: &oxabl_schema_api::VersionRef::Empty,
                image: &base,
            },
            oxabl_schema_migrate::Side {
                name: &oxabl_schema_api::VersionRef::Empty,
                image: &to,
            },
            &[],
            given,
        )
        .scripts
    };
    let written = planned(&[]);
    let copy = written
        .iter()
        .find(|s| s.name == "copy-item-price")
        .expect("the copy");
    assert!(copy.generated);
    let mut edited = copy.clone();
    edited.abl.push_str("/* changed */\n");
    let mut same = copy.clone();
    same.generated = false;
    let mut late = copy.clone();
    late.phase = ScriptPhase::After;
    let mut early = copy.clone();
    early.phase = ScriptPhase::Before;
    assert_eq!(copy.phase, ScriptPhase::During);
    let stranger = MigrationScript {
        name: "check-orders".to_string(),
        phase: ScriptPhase::Before,
        abl: "/* Safe to run again. */".to_string(),
        generated: true,
    };
    let flags = |scripts: Vec<MigrationScript>| -> Vec<(String, bool)> {
        scripts.into_iter().map(|s| (s.name, s.generated)).collect()
    };
    assert_eq!(
        flags(planned(&[edited, stranger.clone()])),
        vec![
            ("copy-item-price".to_string(), false),
            ("check-orders".to_string(), false)
        ]
    );
    assert_eq!(
        flags(planned(&[late])),
        vec![("copy-item-price".to_string(), false)]
    );
    assert_eq!(
        flags(planned(&[early])),
        vec![("copy-item-price".to_string(), true)]
    );
    assert_eq!(
        flags(planned(&[same, stranger])),
        vec![
            ("copy-item-price".to_string(), true),
            ("check-orders".to_string(), false)
        ]
    );
}

#[test]
fn changes_name_objects_and_suggest_renames() {
    let base = load(&read("base.df").expect("the base is there"));
    let to = load(&read("rename-field.df").expect("the case is there"));
    let suggested = likely_renames(&base, &to);
    assert_eq!(
        suggested,
        vec![rename(ObjectKind::Field, Some("Item"), "Code", "Sku")]
    );
    let plain = changes(&base, &to, &[]);
    assert_eq!(plain.objects.len(), 1);
    assert_eq!(plain.objects[0].members.len(), 2);
    assert!(
        plain.objects[0]
            .old_df
            .as_deref()
            .is_some_and(|t| t.contains("\"Code\""))
    );
    assert!(
        plain.objects[0]
            .new_df
            .as_deref()
            .is_some_and(|t| t.contains("\"Sku\""))
    );
    let renamed = changes(&base, &to, &suggested);
    assert_eq!(renamed.objects[0].members.len(), 1);
    assert_eq!(
        renamed.objects[0].members[0].old_name.as_deref(),
        Some("Code")
    );
    let wrong = vec![rename(ObjectKind::Field, Some("Item"), "Nope", "Sku")];
    assert_eq!(changes(&base, &to, &wrong).problems.len(), 1);
}

/// A small generator, so that a failure names the seed that makes it again.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound.max(1)).unwrap_or(u64::MAX);
        usize::try_from(self.next() % bound).unwrap_or(0)
    }
}

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");
/// The seeds of one run. `MIGRATE_SEEDS` sets more.
const SEEDS: u64 = 40;
const EDITS_MAX: usize = 6;

fn attribute(keyword: &str, value: &str) -> AttrText {
    AttrText {
        keyword: keyword.to_string(),
        value: Some(value.to_string()),
    }
}

type Edit = (DfEdit, Option<RenameHint>);

/// One random edit of `image`, with the rename that a person would give
/// for it.
fn random_edit(image: &Image, random: &mut Random) -> Option<Edit> {
    let tables: Vec<Table> = image.schema().tables().map(|(_, t)| t.clone()).collect();
    let table = &tables[random.below(tables.len())];
    let field = &table.fields[random.below(table.fields.len())];
    let new_name = format!("{}X{}", field.display_name, random.below(1000));
    match random.below(3) {
        0 => field_edit(table, field, random.below(5)),
        1 => shape_edit(table, field, random, new_name),
        _ => Some((
            DfEdit::SetAttribute {
                object: ObjectRef::table(&table.display_name),
                attribute: attribute("DESCRIPTION", "\"Changed\""),
            },
            None,
        )),
    }
}

fn field_edit(table: &Table, field: &Field, choice: usize) -> Option<Edit> {
    let object = ObjectRef::field(&table.display_name, &field.display_name);
    let indexed = (table.indexes.iter()).any(|i| i.fields.iter().any(|p| p.name == field.name));
    let set = |attribute| DfEdit::SetAttribute {
        object: object.clone(),
        attribute,
    };
    let edit = match choice {
        0 => set(attribute("LABEL", "\"Changed\"")),
        1 => set(attribute("FORMAT", "\"x(4)\"")),
        2 => set(AttrText {
            keyword: "MANDATORY".to_string(),
            value: None,
        }),
        3 if field.data_type == SchemaType::Character => set(attribute("AS", "decimal")),
        3 => set(attribute("AS", "character")),
        _ if indexed => return None,
        _ => DfEdit::RemoveDirective { object },
    };
    Some((edit, None))
}

fn shape_edit(table: &Table, field: &Field, random: &mut Random, new_name: String) -> Option<Edit> {
    let (t, f) = (table.display_name.as_str(), field.display_name.as_str());
    let edit = match random.below(4) {
        0 => DfEdit::AddDirective {
            after: Some(ObjectRef::field(t, f)),
            directive: format!(
                "ADD FIELD \"{new_name}\" OF \"{t}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER {}\n",
                9000 + random.below(900)
            ),
        },
        1 => {
            let hint = rename(ObjectKind::Field, Some(t), f, &new_name);
            let object = ObjectRef::field(t, f);
            return Some((DfEdit::Rename { object, new_name }, Some(hint)));
        }
        2 => {
            if table.indexes.iter().filter(|i| !i.word).count() < 2 {
                return None;
            }
            let index = table.indexes.get(random.below(table.indexes.len()))?;
            DfEdit::RemoveDirective {
                object: ObjectRef::index(t, &index.display_name),
            }
        }
        _ => DfEdit::AddDirective {
            after: None,
            directive: format!(
                "ADD INDEX \"{new_name}\" ON \"{t}\"\n  AREA \"Schema Area\"\n  INDEX-FIELD \"{f}\" ASCENDING\n"
            ),
        },
    };
    Some((edit, None))
}

#[test]
fn random_edits_of_a_schema_plan_and_prove() {
    let from = load(SPORTS);
    let mut fallbacks = Vec::new();
    let seeds = std::env::var("MIGRATE_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(SEEDS);
    for seed in 1..=seeds {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut to = from.clone();
        let mut renames = Vec::new();
        let count = 1 + random.below(EDITS_MAX);
        for _ in 0..count * 4 {
            if renames.len() + to.changed_keys(&from).len() >= count {
                break;
            }
            let Some((edit, hint)) = random_edit(&to, &mut random) else {
                continue;
            };
            if let Ok(edited) = to.edit(&[edit]) {
                to = edited;
                renames.extend(hint);
            }
        }
        let migration = plan_of(&from, &to, &renames);
        let failure = |what: String| format!("seed {seed}: {what}\nrenames {renames:?}");
        assert!(
            migration.blockers.is_empty(),
            "{}",
            failure(format!("{:?}", migration.blockers))
        );
        if migration.risks.iter().any(|r| r.code == "MG000") {
            fallbacks.push(seed);
        }
        check_sections(&from, &to, &migration).unwrap_or_else(|e| panic!("{}", failure(e)));
        check_down(&from, &to, &migration).unwrap_or_else(|e| panic!("{}", failure(e)));
        check_scripts(&migration).unwrap_or_else(|e| panic!("{}", failure(e)));
    }
    assert!(
        fallbacks.is_empty(),
        "the steps did not load for seeds {fallbacks:?}"
    );
}

/// Every file of the bundle of each case, and the renames that the plan guesses, against
/// `tests/golden/<case>.txt`, which a person read. `OXS_BLESS=1` writes them again after a
/// change that is meant.
#[test]
fn every_bundle_is_what_a_person_read() {
    let base = read("base.df").expect("the base is there");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let bless = std::env::var_os("OXS_BLESS").is_some();
    let mut differ = Vec::new();
    for &(name, ..) in CASES {
        let from = load(&read(&format!("{name}.from.df")).unwrap_or_else(|| base.clone()));
        let to = load(&read(&format!("{name}.df")).expect("the case is there"));
        let migration = plan_of(&from, &to, &renames_of(name));
        let mut text = format!("=== likely renames ===\n{:?}\n", likely_renames(&from, &to));
        for file in bundle(&migration) {
            text.push_str(&format!("=== {} ===\n{}\n", file.path, file.text));
        }
        let path = golden.join(format!("{name}.txt"));
        if bless {
            std::fs::create_dir_all(&golden).expect("a golden folder");
            std::fs::write(&path, &text).expect("a golden file");
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            differ.push(name);
        }
    }
    assert!(
        differ.is_empty(),
        "these bundles differ from tests/golden: {differ:?}; read the change, then OXS_BLESS=1"
    );
}

fn table_text(name: &str, dump_name: &str) -> String {
    format!(
        "ADD TABLE \"{name}\"\n  AREA \"Data\"\n  DUMP-NAME \"{dump_name}\"\n\nADD FIELD \"Id\" OF \"{name}\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  POSITION 2\n  ORDER 10\n\nADD INDEX \"Id\" ON \"{name}\"\n  AREA \"Index\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"Id\" ASCENDING\n\n"
    )
}

#[test]
fn exports_of_dropped_tables_never_share_or_leave_the_folder() {
    let from = [
        table_text("Alpha", "same"),
        table_text("Beta", "SAME"),
        table_text("Gamma", "../../escape"),
        table_text("Delta", "C:\\data\\out"),
    ]
    .concat();
    let migration = plan_of(&load(&from), &load(""), &[]);
    let files: Vec<String> = (migration.scripts.iter())
        .filter(|script| script.name.starts_with("export-"))
        .filter_map(|script| {
            let line = script.abl.lines().find(|l| l.starts_with("cFile = "))?;
            Some(
                line.strip_prefix("cFile = \"")?
                    .strip_suffix("\".")?
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(files.len(), 4, "{files:?}");
    let folded: std::collections::BTreeSet<String> =
        files.iter().map(|f| f.to_lowercase()).collect();
    assert_eq!(folded.len(), 4, "two exports write one file: {files:?}");
    for file in &files {
        let stem = file.strip_suffix(".d").unwrap_or(file);
        assert!(
            !stem.is_empty()
                && stem
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{file} could name a folder"
        );
    }
}

#[test]
fn a_script_that_writes_rows_turns_the_schema_triggers_off() {
    let base = read("base.df").expect("the base is there");
    let mut writers = 0;
    for &(name, ..) in CASES {
        let from_text = read(&format!("{name}.from.df")).unwrap_or_else(|| base.clone());
        let to_text = read(&format!("{name}.df")).expect("the case is there");
        let migration = plan_of(&load(&from_text), &load(&to_text), &renames_of(name));
        for script in &migration.scripts {
            let buffer = script.abl.lines().find_map(|line| {
                line.strip_prefix("DEFINE BUFFER bWrite FOR ")
                    .map(|rest| rest.trim_end_matches('.'))
            });
            let Some(table) = buffer else {
                assert!(
                    !script.abl.contains("EXCLUSIVE-LOCK"),
                    "{name}: {}",
                    script.name
                );
                continue;
            };
            writers += 1;
            let off = format!("DISABLE TRIGGERS FOR LOAD OF {table}.\n");
            assert!(
                script.abl.contains(&off),
                "{name}: {}\n{}",
                script.name,
                script.abl
            );
            let first_write = script.abl.find("EXCLUSIVE-LOCK").expect("a write");
            assert!(script.abl.find(&off) < Some(first_write));
        }
    }
    assert!(writers >= 5, "{writers} scripts write rows");
}

const TWINS: &str = "ADD SEQUENCE \"NextA\"\n  INITIAL 1\n  INCREMENT 1\n\nADD SEQUENCE \"NextB\"\n  INITIAL 1\n  INCREMENT 1\n\nADD TABLE \"Active\"\n  AREA \"Data\"\n\nADD FIELD \"Id\" OF \"Active\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD TABLE \"Archive\"\n  AREA \"Data\"\n\nADD FIELD \"Id\" OF \"Archive\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\n";

/// A table that takes the name of an equal one leaves the same text under that name, and the rows
/// of the two must still not change places.
#[test]
fn equal_objects_that_pass_their_names_on_are_renamed() {
    let to = TWINS
        .replace("Archive", "Attic")
        .replace("Active", "Archive")
        .replace("NextB", "NextC")
        .replace("NextA", "NextB");
    let renames = [
        rename(ObjectKind::Table, None, "Active", "Archive"),
        rename(ObjectKind::Table, None, "Archive", "Attic"),
        rename(ObjectKind::Sequence, None, "NextA", "NextB"),
        rename(ObjectKind::Sequence, None, "NextB", "NextC"),
    ];
    let (from, to) = (load(TWINS), load(&to));
    let migration = plan_of(&from, &to, &renames);
    let up = &migration.up;
    assert_eq!(migration.blockers, Vec::<String>::new());
    assert!(!up.contains("DROP ") && !up.contains("ADD "), "{up}");
    let at = |text: &str| up.find(text).unwrap_or_else(|| panic!("no {text} in {up}"));
    assert!(
        at("RENAME TABLE \"Archive\"") < at("RENAME TABLE \"Active\""),
        "{up}"
    );
    assert!(
        at("RENAME SEQUENCE \"NextB\"") < at("RENAME SEQUENCE \"NextA\""),
        "{up}"
    );
    let compared = changes(&from, &to, &renames);
    assert_eq!(compared.problems, Vec::<String>::new());
    assert_eq!(compared.objects.len(), 4, "{:#?}", compared.objects);
}

/// No `.df` file swaps two names, and a plan that did nothing would leave the rows as they are.
#[test]
fn objects_that_trade_names_block_the_plan() {
    let changed = TWINS
        .replace("ORDER 10", "ORDER 20")
        .replace("INCREMENT 1", "INCREMENT 2");
    for (kind, noun, one, two) in [
        (ObjectKind::Table, "tables", "Active", "Archive"),
        (ObjectKind::Sequence, "sequences", "NextA", "NextB"),
    ] {
        let renames = [rename(kind, None, one, two), rename(kind, None, two, one)];
        let said = format!("The {noun} {two} and {one} trade names, and no .df file can do that.");
        for to in [TWINS, &changed] {
            let blockers = plan_of(&load(TWINS), &load(to), &renames).blockers;
            assert!(
                blockers.iter().any(|b| b.starts_with(&said)),
                "{blockers:?}"
            );
        }
    }
}

/// A version keeps its renames, and a database that has them already gets the same plan request.
#[test]
fn renames_that_ran_before_change_nothing() {
    let renames = [
        rename(ObjectKind::Table, None, "First", "ACTIVE"),
        rename(ObjectKind::Table, None, "Active", "Archive"),
        rename(ObjectKind::Sequence, None, "NextA", "NextB"),
    ];
    let to = TWINS.replacen("\"Id\"", "\"Key\"", 1);
    let labelled = to.replace(
        "ADD TABLE \"Archive\"\n",
        "ADD TABLE \"Archive\"\n  LABEL \"Old\"\n",
    );
    let to = load(&to);
    for hints in [&renames[..], &renames[1..2], &renames[2..]] {
        let migration = plan_of(&to, &to, hints);
        assert_eq!(migration.up, "", "{hints:?}");
        assert!(changes(&to, &to, hints).objects.is_empty(), "{hints:?}");
        let up = plan_of(&to, &load(&labelled), hints).up;
        assert!(up.contains("LABEL \"Old\""), "{up}");
        assert!(!up.contains("DROP ") && !up.contains("RENAME "), "{up}");
    }
}

#[test]
fn a_dump_name_that_two_tables_of_the_target_have_blocks_the_plan() {
    let held = [("Aone", "x")];
    for (before, after, blocked) in [
        (&held[..], &[("Aone", "x"), ("Btwo", "x")][..], true),
        (&[], &[("Aone", "x"), ("Btwo", "x")], true),
        (
            &[("Aone", "x"), ("Btwo", "y")],
            &[("Aone", "x"), ("Btwo", "x")],
            true,
        ),
        (&held, &[("Aone", "x"), ("Btwo", "X")], false),
        // A file that has it already: the plan takes no dump name.
        (
            &[("Aone", "x"), ("Btwo", "x")],
            &[("Aone", "x"), ("Btwo", "x"), ("Cthree", "z")],
            false,
        ),
    ] {
        let blockers = plan_of(&with_dump_names(before), &with_dump_names(after), &[]).blockers;
        let wanted = "The tables Aone and Btwo both have the dump name x. Give each table its own.";
        let wanted: &[&str] = if blocked { &[wanted] } else { &[] };
        assert_eq!(blockers, wanted, "{after:?}");
    }
}

/// The dump name of each table after the directives of `up`, one at a time, as OpenEdge loads
/// them: a name that another table has is refused.
fn loaded_dump_names(from: &Image, up: &str) -> BTreeMap<String, String> {
    let schema = from.schema();
    let mut names: BTreeMap<String, String> = (schema.tables())
        .map(|(_, t)| {
            let dump = t.dump_name.clone().unwrap_or_default();
            (t.display_name.clone(), dump)
        })
        .collect();
    let mut table = String::new();
    for line in up.lines() {
        let words: Vec<&str> = line.split('"').collect();
        match words[0] {
            "ADD TABLE " | "UPDATE TABLE " => table = words[1].to_string(),
            "DROP TABLE " => drop(names.remove(words[1])),
            "RENAME TABLE " => {
                let name = names.remove(words[1]).unwrap_or_default();
                names.insert(words[3].to_string(), name);
            }
            "  DUMP-NAME " => {
                let taken = names.values().any(|name| name == words[1]);
                assert!(!taken, "{} is in use: {up}", words[1]);
                names.insert(table.clone(), words[1].to_string());
            }
            _ => {}
        }
    }
    names
}

/// A case: the tables before and after as `(name, dump name)`, the renames, and whether a table
/// has a spare name for a while.
type DumpNames<'t> = (
    &'t [(&'t str, &'t str)],
    &'t [(&'t str, &'t str)],
    &'t [(&'t str, &'t str)],
    bool,
);

const DUMP_NAMES: [DumpNames<'_>; 8] = [
    // A new table with the dump name of one that goes.
    (&[("Item", "item")], &[("Product", "item")], &[], true),
    // Two tables that pass their names on, in both orders of the alphabet.
    (
        &[("Active", "active"), ("Archive", "archive")],
        &[("Archive", "archive"), ("Attic", "attic")],
        &[("Active", "Archive"), ("Archive", "Attic")],
        false,
    ),
    (
        &[("Zone", "zone"), ("Archive", "archive")],
        &[("Archive", "archive"), ("Able", "able")],
        &[("Zone", "Archive"), ("Archive", "Able")],
        false,
    ),
    // A table that takes the name of one that goes.
    (
        &[("Active", "active"), ("Archive", "archive")],
        &[("Archive", "archive")],
        &[("Active", "Archive")],
        true,
    ),
    // Two dump names that change places.
    (
        &[("Aone", "x"), ("Btwo", "y")],
        &[("Aone", "y"), ("Btwo", "x")],
        &[],
        true,
    ),
    // Three that move on, while another table has a name like a spare one.
    (
        &[
            ("Aone", "x"),
            ("Btwo", "y"),
            ("Cthree", "z"),
            ("Dfour", "oxs-dump-1"),
        ],
        &[
            ("Aone", "y"),
            ("Btwo", "z"),
            ("Cthree", "w"),
            ("Dfour", "oxs-dump-1"),
        ],
        &[],
        true,
    ),
    // A table that keeps its name and takes the dump name of one that goes.
    (&[("Aone", "x"), ("Btwo", "y")], &[("Btwo", "x")], &[], true),
    // Names that differ in case only are two names.
    (
        &[("Aone", "x")],
        &[("Aone", "x"), ("Btwo", "X")],
        &[],
        false,
    ),
];

fn named(tables: &[(&str, &str)]) -> BTreeMap<String, String> {
    (tables.iter())
        .map(|(name, dump)| (name.to_string(), dump.to_string()))
        .collect()
}

fn with_dump_names(tables: &[(&str, &str)]) -> Image {
    let texts = tables.iter().map(|(name, dump)| table_text(name, dump));
    load(&texts.collect::<String>())
}

#[test]
fn a_dump_name_is_free_before_another_table_takes_it() {
    for (before, after, names, spare) in DUMP_NAMES {
        let renames: Vec<RenameHint> = (names.iter())
            .map(|(old, new)| rename(ObjectKind::Table, None, old, new))
            .collect();
        let (from, to) = (with_dump_names(before), with_dump_names(after));
        let migration = plan_of(&from, &to, &renames);
        assert_eq!(migration.blockers, Vec::<String>::new(), "{before:?}");
        let up = &migration.up;
        assert_eq!(loaded_dump_names(&from, up), named(after), "{up}");
        assert_eq!(up.contains("DUMP-NAME \"oxs-dump-"), spare, "{up}");
        let down = migration.down.as_deref().expect("a way back");
        assert_eq!(loaded_dump_names(&to, down), named(before), "{down}");
    }
}
