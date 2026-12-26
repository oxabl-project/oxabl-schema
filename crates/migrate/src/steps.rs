use oxabl_schema_api::{
    MigrationScript, MigrationSection, MigrationStep, ScriptPhase, SectionKind, StepAction,
};

use crate::script::{Repeats, is_copy};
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
    exports: &'m Repeats,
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

    /// The copies and the exports again, for the rows that the clients wrote after the first
    /// run, as the first steps after they stop.
    fn copies_again(&mut self) {
        let scripts = self.scripts;
        let copies = scripts
            .iter()
            .filter(|script| script.phase == ScriptPhase::During && is_copy(&script.name));
        let exports = scripts
            .iter()
            .filter(|script| script.phase == ScriptPhase::Before)
            .filter(|script| self.exports.offline.contains(&script.name));
        let again: Vec<&str> = copies.chain(exports).map(|s| s.name.as_str()).collect();
        for name in again {
            self.push(
                format!("Run {name} again"),
                StepAction::Script {
                    name: name.to_string(),
                },
            );
        }
    }

    /// The exports of the tables that the post-deploy section drops, run again as the last step
    /// before it loads.
    fn exports_again(&mut self) {
        let scripts = self.scripts;
        let names = scripts
            .iter()
            .filter(|script| script.phase == ScriptPhase::Before)
            .filter(|script| self.exports.post.contains(&script.name))
            .map(|script| script.name.as_str());
        for name in names.collect::<Vec<_>>() {
            self.push(
                format!("Run {name} again"),
                StepAction::Script {
                    name: name.to_string(),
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
/// old schema, the pre-deploy section, the copies and fills, the trigger section, the exports
/// again of the tables that the post-deploy section drops, the post-deploy section, the index
/// builds, the copies and exports again, the offline section, the area moves, and the scripts on the new schema.
pub(crate) fn steps(
    sections: &[MigrationSection],
    (scripts, exports): (&[MigrationScript], &Repeats),
    plans: Option<&[TablePlan<'_>]>,
    moves: &[Move],
) -> Vec<MigrationStep> {
    let mut steps = Steps {
        list: Vec::new(),
        sections,
        scripts,
        exports,
    };
    steps.scripts(ScriptPhase::Before);
    steps.load(SectionKind::PreDeploy);
    steps.scripts(ScriptPhase::During);
    steps.load(SectionKind::Trigger);
    if sections.iter().any(|s| s.kind == SectionKind::PostDeploy) {
        steps.exports_again();
    }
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
