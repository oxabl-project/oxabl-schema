use std::collections::BTreeSet;

use oxabl_schema_api::{
    Migration, MigrationScript, MigrationStep, RiskLevel, ScriptPhase, SectionKind, StepAction,
    VersionRef,
};

use crate::script::is_export;
use crate::{BundleFile, storage};

pub(crate) fn section_file(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::PreDeploy => "1-pre-deploy.df",
        SectionKind::Trigger => "2-trigger.df",
        SectionKind::PostDeploy => "3-post-deploy.df",
        SectionKind::Offline => "4-offline.df",
    }
}

fn script_files(scripts: &[MigrationScript], phase: ScriptPhase) -> Vec<BundleFile> {
    let folder = match phase {
        ScriptPhase::Before => "before",
        ScriptPhase::During => "during",
        ScriptPhase::After => "after",
    };
    (scripts.iter())
        .filter(|script| script.phase == phase)
        .enumerate()
        .map(|(at, script)| BundleFile {
            path: format!("{folder}/{:02}-{}.p", at + 1, script.name),
            text: script.abl.clone(),
        })
        .collect()
}

pub(crate) fn bundle(migration: &Migration) -> Vec<BundleFile> {
    let scripts: Vec<BundleFile> = [ScriptPhase::Before, ScriptPhase::During, ScriptPhase::After]
        .into_iter()
        .flat_map(|phase| script_files(&migration.scripts, phase))
        .collect();
    let mut files = Vec::with_capacity(6 + scripts.len());
    files.push(BundleFile {
        path: "README.md".to_string(),
        text: readme(migration, &scripts),
    });
    files.push(BundleFile {
        path: "migration.json".to_string(),
        text: serde_json::to_string_pretty(migration).unwrap_or_default(),
    });
    files.push(BundleFile {
        path: "up.df".to_string(),
        text: migration.up.clone(),
    });
    if let Some(down) = &migration.down {
        files.push(BundleFile {
            path: "down.df".to_string(),
            text: down.clone(),
        });
    }
    for section in &migration.sections {
        files.push(BundleFile {
            path: section_file(section.kind).to_string(),
            text: section.df.clone(),
        });
    }
    files.extend(scripts);
    files
}

fn version_text(version: &VersionRef) -> String {
    match version {
        VersionRef::Draft => "the working copy".to_string(),
        VersionRef::Head => "the newest version".to_string(),
        VersionRef::Empty => "an empty database".to_string(),
        VersionRef::Version(id) => format!("version {}", id.0),
        VersionRef::Tag(tag) => format!("tag {tag}"),
        VersionRef::Database => "the database".to_string(),
        VersionRef::File(path) => format!("the file {path}"),
    }
}

/// The file of the script named `name`, by the end of its path.
fn script_path<'f>(scripts: &'f [BundleFile], name: &'f str) -> &'f str {
    let end = format!("-{name}.p");
    scripts
        .iter()
        .find(|file| file.path.ends_with(&end))
        .map_or(name, |file| file.path.as_str())
}

/// The line of the README for one step. `stopped` says that the clients
/// are stopped, and `again` that the script ran before.
fn step_line(
    step: &MigrationStep,
    scripts: &[BundleFile],
    (stopped, again): (bool, bool),
) -> String {
    let load = |kind| format!("Load `{}` with the Data Dictionary.", section_file(kind));
    match &step.action {
        StepAction::Load { section } => match section {
            SectionKind::PreDeploy => format!("{} The clients can keep running.", load(*section)),
            SectionKind::Trigger => format!(
                "Put the new trigger procedures in place, then {}",
                lower(&load(*section))
            ),
            SectionKind::PostDeploy => load(*section),
            SectionKind::Offline if stopped => load(*section),
            SectionKind::Offline => format!("Stop the clients. {}", load(*section)),
        },
        StepAction::Script { name } if again && is_export(name) => format!(
            "Run `{}` again. It writes the rows as they are now, and replaces the file of the first run only when it ends.",
            script_path(scripts, name)
        ),
        StepAction::Script { name } if again => format!(
            "Run `{}` again. It copies only the rows that changed since the first run.",
            script_path(scripts, name)
        ),
        StepAction::Script { name } => format!("Run `{}`.", script_path(scripts, name)),
        StepAction::ActivateIndex { table, index } => format!(
            "Build the index: `proutil <db> -C idxactivate {table}.{index}`. It runs online on a served database."
        ),
        StepAction::Move { table, index, area } => format!(
            "Move the data: `{}`. A .df does not move data.",
            storage::command(table, index.as_deref(), area)
        ),
        StepAction::ForPerson { text } => text.clone(),
    }
}

/// Whether the new programs go out before this step: after the trigger
/// section and the copies, ahead of every later step.
fn after_deploy(step: &MigrationStep, scripts: &[MigrationScript]) -> bool {
    match &step.action {
        StepAction::Load { section } => {
            matches!(section, SectionKind::PostDeploy | SectionKind::Offline)
        }
        StepAction::Script { name } => scripts
            .iter()
            .any(|script| &script.name == name && script.phase == ScriptPhase::After),
        StepAction::ActivateIndex { .. }
        | StepAction::Move { .. }
        | StepAction::ForPerson { .. } => true,
    }
}

fn readme(migration: &Migration, scripts: &[BundleFile]) -> String {
    let mut steps = vec!["Back up the database.".to_string()];
    let mut deployed = false;
    let mut stopped = false;
    let mut ran = BTreeSet::new();
    for (at, step) in migration.steps.iter().enumerate() {
        let again =
            matches!(&step.action, StepAction::Script { name } if !ran.insert(name.as_str()));
        if !deployed && (again || after_deploy(step, &migration.scripts)) {
            steps.push("Deploy the new programs.".to_string());
            deployed = true;
        }
        let online = migration.steps[at..].iter().any(|later| {
            matches!(
                &later.action,
                StepAction::Load {
                    section: SectionKind::PostDeploy
                }
            )
        });
        if again && !stopped && !online {
            steps.push("Stop the clients.".to_string());
            stopped = true;
        }
        let offline = matches!(
            &step.action,
            StepAction::Load {
                section: SectionKind::Offline
            }
        );
        steps.push(step_line(step, scripts, (stopped, again)));
        stopped |= offline;
    }
    if !deployed {
        steps.push("Deploy the new programs.".to_string());
    }
    if migration.risks.iter().any(|r| r.recompile) {
        steps.push("Recompile the programs.".to_string());
    }
    let mut text = format!(
        "# Migration\n\nFrom {} to {}.\n\n## Steps\n\n",
        version_text(&migration.from),
        version_text(&migration.to)
    );
    for (at, step) in steps.iter().enumerate() {
        text.push_str(&format!("{}. {step}\n", at + 1));
    }
    let back = if migration.down.is_some() {
        "`down.df` goes back; it does not bring data back."
    } else {
        "There is no `down.df`: no `.df` that the app can prove takes these changes back."
    };
    text.push_str(&format!(
        "\n`up.df` holds every section in order. {back} `migration.json` lists the same steps under `steps`.\n"
    ));
    readme_lists(migration, &mut text);
    text
}

fn readme_lists(migration: &Migration, text: &mut String) {
    let risky: Vec<_> = (migration.risks.iter())
        .filter(|risk| risk.level != RiskLevel::Safe)
        .collect();
    if !risky.is_empty() {
        text.push_str("\n## Risks\n\n");
        for risk in risky {
            let object = match &risk.object.table {
                Some(table) => format!("{table}.{}", risk.object.name),
                None => risk.object.name.clone(),
            };
            text.push_str(&format!("- {} {object}: {}\n", risk.code, risk.title));
        }
    }
    if !migration.blockers.is_empty() {
        text.push_str("\n## Not possible with a .df\n\n");
        for blocker in &migration.blockers {
            text.push_str(&format!("- {blocker}\n"));
        }
    }
}

fn lower(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}
