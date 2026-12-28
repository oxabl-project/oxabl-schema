//! Migrations between two schema images.
//!
//! A plan splits the delta into sections that run around a deploy of new
//! programs, proves that the sections give the target, and writes the ABL
//! scripts that move and check data between them.

mod abl;
mod bundle;
mod changes;
mod convert;
mod copy;
mod dumps;
mod hints;
mod names;
mod risk;
mod script;
mod sections;
mod stage;
mod steps;
mod storage;
mod table;
mod width;

use oxabl_schema::{LineEnd, trailer, trailer_count};
use oxabl_schema_api::{
    Migration, MigrationScript, ObjectKind, ObjectName, RenameHint, SchemaChanges, ScriptPhase,
    VersionRef,
};
use oxabl_schema_image::Image;
pub use oxabl_schema_image::default_max_width;

pub use crate::risk::{RISKS, RiskRule};

use crate::hints::rename_hints;
use crate::table::{FieldWay, TablePlan, table_plans};

/// One side of a migration.
#[derive(Debug, Clone, Copy)]
pub struct Side<'i> {
    pub name: &'i VersionRef,
    pub image: &'i Image,
}

/// One file of an exported migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    /// A relative path with `/`.
    pub path: String,
    pub text: String,
}

/// The changes from one image to another.
#[must_use]
pub fn changes(from: &Image, to: &Image, renames: &[RenameHint]) -> SchemaChanges {
    changes::changes(from, to, renames)
}

/// Renames that the changes suggest: a removed and an added object whose
/// definitions are nearly the same. No plan uses one until a person accepts it.
#[must_use]
pub fn likely_renames(from: &Image, to: &Image) -> Vec<RenameHint> {
    changes::likely_renames(from, to)
}

/// Plans the migration. `scripts` replace the generated scripts of the same name.
#[must_use]
pub fn plan(
    from: Side<'_>,
    to: Side<'_>,
    renames: &[RenameHint],
    scripts: &[MigrationScript],
) -> Migration {
    let hints = rename_hints(renames);
    let (old, new) = from.image.as_stored(to.image);
    let (from, to) = (
        Side {
            image: &old,
            ..from
        },
        Side { image: &new, ..to },
    );
    let widths = width::kept(to.image, &from.image.compare(to.image, &hints));
    let wanted = widths.as_ref().unwrap_or(to.image);
    let compared = from.image.compare(wanted, &hints);
    let plans = table_plans(&compared);
    let moves = storage::moves(&compared);
    let moved = storage::kept(wanted, &moves);
    let target = moved.as_ref().unwrap_or(wanted);
    let kept = moved
        .as_ref()
        .map(|image| from.image.compare(image, &hints));
    let kept_plans = kept.as_ref().map(table_plans);
    let (steps, step_plans) = match (&kept, &kept_plans) {
        (Some(kept), Some(plans)) => (kept, plans),
        _ => (&compared, &plans),
    };
    let stages = stage::stages(from.image, target, steps, step_plans, &hints).ok();
    let extra = int64_lines(step_plans);
    let outcome = sections::outcome(from.image, target, &hints, stages.as_ref(), &extra);
    let mut risks = risk::risks(&compared.diff, &plans, outcome.staged);
    let offline = !outcome.staged && !outcome.sections.is_empty();
    if offline {
        let title = "The changes do not load as steps, so they all run offline.";
        risks.insert(
            0,
            risk::risk(risk::Code::AllOffline, first_object(&compared), title),
        );
    }
    let written = script::scripts(steps, step_plans, outcome.staged, offline);
    let codepage = to.image.codepage().or(from.image.codepage());
    let up: String = outcome.sections.iter().map(|s| s.df.as_str()).collect();
    let widened = int64_fields(step_plans);
    let down = sections::way_back(target, from.image, &hints, outcome.physical, &widened);
    let mut sections = outcome.sections;
    for section in &mut sections {
        section.df = with_trailer(&section.df, codepage);
    }
    let mut blockers = names::bad_names(&compared);
    blockers.extend(names::traded(&compared));
    blockers.extend(dumps::shared(target, &compared));
    blockers.extend(written.blockers);
    blockers.extend(outcome.blockers);
    let scripts = merge(written.scripts, scripts);
    let activated = outcome.staged.then_some(step_plans.as_slice());
    let steps = steps::steps(&sections, (&scripts, &written.again), activated, &moves);
    Migration {
        from: from.name.clone(),
        to: to.name.clone(),
        renames: renames.to_vec(),
        up: with_trailer(&up, codepage),
        down: down.map(|text| with_trailer(&text, codepage)),
        sections,
        scripts,
        risks,
        blockers,
        steps,
        digest: String::new(),
    }
}

/// The files of a migration that a person can review and run without the app.
#[must_use]
pub fn bundle(migration: &Migration) -> Vec<BundleFile> {
    bundle::bundle(migration)
}

/// The `MAX-WIDTH` of an `int64` field with no extent, as
/// `prodict/dump_inc.p` writes it. An extent keeps its width.
const INT64_BYTES: u32 = 8;

/// The fields that go from integer to int64, by their names before.
fn int64_fields(plans: &[TablePlan<'_>]) -> Vec<oxabl_schema::ObjectRef> {
    let pairs = plans.iter().flat_map(|plan| {
        let table = &plan.from.display_name;
        let widened = plan.fields.iter().filter(|p| p.way == FieldWay::Int64);
        widened.map(move |pair| oxabl_schema::ObjectRef::field(table, &pair.from.display_name))
    });
    pairs.collect()
}

/// The `UPDATE FIELD` lines that widen `integer` fields to `int64` in place.
fn int64_lines(plans: &[TablePlan<'_>]) -> String {
    let mut text = String::new();
    for plan in plans {
        for pair in plan.fields.iter().filter(|p| p.way == FieldWay::Int64) {
            text.push_str(&format!(
                "UPDATE FIELD \"{}\" OF \"{}\" AS int64\n",
                pair.from.display_name, plan.from.display_name
            ));
            if pair.to.extent.is_none_or(|extent| extent == 0) {
                text.push_str(&format!("  MAX-WIDTH {INT64_BYTES}\n"));
            }
            text.push('\n');
        }
    }
    text
}

fn first_object(compared: &oxabl_schema_image::Compared) -> ObjectName {
    let (kind, name) = match (
        compared.diff.tables.first(),
        compared.diff.sequences.first(),
    ) {
        (Some(table), _) => (ObjectKind::Table, table.name.clone()),
        (None, Some(sequence)) => (ObjectKind::Sequence, sequence.name.clone()),
        (None, None) => (ObjectKind::Table, String::new()),
    };
    ObjectName {
        kind,
        table: None,
        name,
    }
}

fn with_trailer(text: &str, codepage: Option<&str>) -> String {
    match codepage {
        Some(codepage) if !text.is_empty() => {
            let count = trailer_count(text);
            format!("{text}{}", trailer(codepage, count, LineEnd::Lf))
        }
        _ => text.to_string(),
    }
}

/// The generated scripts, each replaced by a given one of the same name, then
/// the other given scripts. A given script that a project saved before the
/// `During` phase existed says `Before`; it takes the phase of the generated
/// script, which needs the fields of the pre-deploy section. A given script is
/// generated only when its text is that of the generated script.
fn merge(generated: Vec<MigrationScript>, given: &[MigrationScript]) -> Vec<MigrationScript> {
    let mut out: Vec<MigrationScript> = generated
        .into_iter()
        .map(
            |script| match given.iter().find(|g| g.name == script.name) {
                Some(mine) => {
                    let mut mine = mine.clone();
                    if mine.phase == ScriptPhase::Before && script.phase == ScriptPhase::During {
                        mine.phase = ScriptPhase::During;
                    }
                    mine.generated = mine.abl == script.abl && mine.phase == script.phase;
                    mine
                }
                None => script,
            },
        )
        .collect();
    for script in given {
        if !out.iter().any(|s| s.name == script.name) {
            let mut script = script.clone();
            script.generated = false;
            out.push(script);
        }
    }
    out
}
