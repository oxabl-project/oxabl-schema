use oxabl_schema_api::{
    MigrationScript, MigrationSection, MigrationStep, ScriptPhase, SectionKind, StepAction,
};

use crate::script::is_copy;
use crate::storage::Move;
use crate::table::TablePlan;

/// The most steps of one migration.
pub const STEPS_MAX: usize = 100_000;

fn section_name(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::PreDeploy => "Load the pre-deploy section",
        SectionKind::Trigger => "Load the trigger section",
        SectionKind::PostDeploy => "Load the post-deploy section",
        SectionKind::Offline => "Load the offline section",
    }
}

/// An area name without the quotes of the `.df`.
fn area_name(area: &str) -> String {
    area.trim_matches('"').to_string()
}

struct Steps<'m> {
    list: Vec<MigrationStep>,
    sections: &'m [MigrationSection],
    scripts: &'m [MigrationScript],
}

impl Steps<'_> {
    fn push(&mut self, name: String, action: StepAction) {
        if self.list.len() < STEPS_MAX {
            self.list.push(MigrationStep { name, action });
        }
    }

    fn load(&mut self, section: SectionKind) {
        if self.sections.iter().any(|s| s.kind == section) {
            self.push(
                section_name(section).to_string(),
                StepAction::Load { section },
            );
        }
    }

    /// The copies again, for the rows that the clients wrote after the first
    /// copy, as the first step after they stop.
    fn copies_again(&mut self) {
        let scripts = self.scripts;
        let copies = scripts
            .iter()
            .filter(|script| script.phase == ScriptPhase::During && is_copy(&script.name));
        for script in copies {
            self.push(
                format!("Run {} again", script.name),
                StepAction::Script {
                    name: script.name.clone(),
                },
            );
        }
    }

    fn scripts(&mut self, phase: ScriptPhase) {
        let scripts = self.scripts;
        for script in scripts.iter().filter(|script| script.phase == phase) {
            self.push(
                format!("Run {}", script.name),
                StepAction::Script {
                    name: script.name.clone(),
                },
            );
        }
    }
}

/// Every step of a migration in the order that it runs: the scripts on the
/// old schema, the pre-deploy section, the copies and fills, the trigger and
/// post-deploy sections, the index builds, the copies again, the offline
/// section, the area moves, and the scripts on the new schema.
pub(crate) fn steps(
    sections: &[MigrationSection],
    scripts: &[MigrationScript],
    plans: Option<&[TablePlan<'_>]>,
    moves: &[Move],
) -> Vec<MigrationStep> {
    let mut steps = Steps {
        list: Vec::new(),
        sections,
        scripts,
    };
    steps.scripts(ScriptPhase::Before);
    steps.load(SectionKind::PreDeploy);
    steps.scripts(ScriptPhase::During);
    steps.load(SectionKind::Trigger);
    steps.load(SectionKind::PostDeploy);
    for plan in plans.unwrap_or_default() {
        let table = &plan.from.display_name;
        for (index, _) in plan.activations() {
            steps.push(
                format!("Build the index {table}.{index}"),
                StepAction::ActivateIndex {
                    table: table.clone(),
                    index,
                },
            );
        }
    }
    if sections.iter().any(|s| s.kind == SectionKind::Offline) {
        steps.copies_again();
    }
    steps.load(SectionKind::Offline);
    for one in moves {
        move_step(&mut steps, one);
    }
    steps.scripts(ScriptPhase::After);
    steps.list
}

fn move_step(steps: &mut Steps<'_>, one: &Move) {
    let area = area_name(&one.new);
    let table = &one.table;
    match (&one.index, &one.field) {
        (_, Some(field)) => steps.push(
            format!("Dump and load {table} for {field}"),
            StepAction::ForPerson {
                text: format!(
                    "OpenEdge cannot move the LOB field {table}.{field} to {area}: dump {table}, load it again with the new area, and choose to go on."
                ),
            },
        ),
        (Some(index), None) => steps.push(
            format!("Move the index {table}.{index} to {area}"),
            StepAction::Move {
                table: table.clone(),
                index: Some(index.clone()),
                area,
            },
        ),
        (None, None) => steps.push(
            format!("Move {table} to {area}"),
            StepAction::Move {
                table: table.clone(),
                index: None,
                area,
            },
        ),
    }
}
