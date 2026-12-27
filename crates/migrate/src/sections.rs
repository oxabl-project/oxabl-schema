use oxabl_schema::{
    DeltaError, DeltaOptions, LineEnd, ObjectRef, PrintOptions, RenameHints, write_delta_with,
};
use oxabl_schema_api::{MigrationSection, SectionKind};
use oxabl_schema_image::Image;

use crate::dumps::freed;
use crate::stage::Stages;

/// The sections of a plan, and how they were made.
pub(crate) struct Outcome {
    pub sections: Vec<MigrationSection>,
    /// Whether the sections are the steps, not one offline delta.
    pub staged: bool,
    pub physical: bool,
    pub blockers: Vec<String>,
}

/// The sections that turn `from` into `to`: the steps when they load in
/// order and give the target, else one offline delta. `extra` is text for
/// the pre-deploy section that the loader of the app does not read.
pub(crate) fn outcome(
    from: &Image,
    to: &Image,
    hints: &RenameHints,
    stages: Option<&Stages>,
    extra: &str,
) -> Outcome {
    let physical = describes_storage(from) && describes_storage(to);
    let mut blockers = Vec::new();
    for physical in [physical, false]
        .into_iter()
        .take(1 + usize::from(physical))
    {
        if let Some(stages) = stages {
            if let Ok(mut sections) = staged(from, stages, physical) {
                add_extra(&mut sections, extra);
                return Outcome {
                    sections,
                    staged: true,
                    physical,
                    blockers,
                };
            }
        }
        match whole(from, to, hints, physical) {
            Ok(sections) => {
                return Outcome {
                    sections,
                    staged: false,
                    physical,
                    blockers,
                };
            }
            Err(lines) => blockers = lines,
        }
    }
    Outcome {
        sections: Vec::new(),
        staged: false,
        physical: false,
        blockers,
    }
}

fn describes_storage(image: &Image) -> bool {
    image
        .schema()
        .tables()
        .any(|(_, table)| table.area.is_some())
}

/// The delta from `from` to `to`, with no trailer.
pub(crate) fn delta(
    from: &Image,
    to: &Image,
    hints: &RenameHints,
    physical: bool,
) -> Result<String, Vec<String>> {
    let mut compared = from.compare(to, hints);
    let mut text = String::new();
    if let Some((lines, image)) = freed(from, &compared)? {
        text = lines;
        compared = image.compare(to, hints);
    }
    let options = PrintOptions {
        codepage: None,
        line_end: LineEnd::Lf,
    };
    write_delta_with(
        &compared.diff,
        &compared.from,
        &compared.to,
        &options,
        DeltaOptions { physical },
    )
    .map(|delta| text + &delta.text)
    .map_err(|DeltaError::NotWritable(lines)| lines)
}

/// The way back from `target` to `from`. A field that went from integer to int64 goes back
/// only by being made again, with the indexes that use it. When the delta that does all at once
/// does not load, the other changes go back first and the `widened` fields after them.
pub(crate) fn way_back(
    target: &Image,
    from: &Image,
    hints: &RenameHints,
    physical: bool,
    widened: &[ObjectRef],
) -> Option<String> {
    let back = hints.reversed();
    let whole = delta(target, from, &back, physical);
    if whole.is_ok() || widened.is_empty() {
        return whole.ok();
    }
    let mut middle = from.clone();
    for field in widened {
        middle = middle.set_type(field, "int64").ok()?;
    }
    let mut text = delta(target, &middle, &back, physical).ok()?;
    text.push_str(&delta(&middle, from, &RenameHints::default(), physical).ok()?);
    let section = MigrationSection {
        kind: SectionKind::Offline,
        df: text.clone(),
    };
    prove(target, &[section], from, physical).ok()?;
    Some(text)
}

fn staged(
    from: &Image,
    stages: &Stages,
    physical: bool,
) -> Result<Vec<MigrationSection>, Vec<String>> {
    let mut sections: Vec<MigrationSection> = Vec::with_capacity(4);
    let mut previous = from;
    for step in &stages.steps {
        let text = delta(previous, &step.image, &step.hints, physical)?;
        push(&mut sections, step.kind, &text);
        previous = &step.image;
    }
    prove(from, &sections, &stages.target, physical)?;
    Ok(sections)
}

fn whole(
    from: &Image,
    to: &Image,
    hints: &RenameHints,
    physical: bool,
) -> Result<Vec<MigrationSection>, Vec<String>> {
    let text = delta(from, to, hints, physical)?;
    let mut sections = Vec::with_capacity(1);
    push(&mut sections, SectionKind::Offline, &text);
    prove(from, &sections, to, physical)?;
    Ok(sections)
}

fn push(sections: &mut Vec<MigrationSection>, kind: SectionKind, text: &str) {
    if text.is_empty() {
        return;
    }
    match sections.last_mut() {
        Some(last) if last.kind == kind => last.df.push_str(text),
        _ => {
            assert!(
                sections.last().is_none_or(|last| last.kind < kind),
                "the sections are in order"
            );
            sections.push(MigrationSection {
                kind,
                df: text.to_string(),
            });
        }
    }
}

fn add_extra(sections: &mut Vec<MigrationSection>, extra: &str) {
    if extra.is_empty() {
        return;
    }
    match sections.first_mut() {
        Some(first) if first.kind == SectionKind::PreDeploy => first.df.push_str(extra),
        _ => sections.insert(
            0,
            MigrationSection {
                kind: SectionKind::PreDeploy,
                df: extra.to_string(),
            },
        ),
    }
}

/// Loads the sections over `from`, one after the other, and compares the
/// result with `target`.
///
/// # Errors
///
/// The problems of the load, or the differences that are left.
pub(crate) fn prove(
    from: &Image,
    sections: &[MigrationSection],
    target: &Image,
    physical: bool,
) -> Result<(), Vec<String>> {
    let mut image = from.clone();
    for section in sections {
        let loaded = image
            .apply_df(&section.df)
            .map_err(|error| vec![error.to_string()])?;
        if !loaded.problems.is_empty() {
            return Err(loaded.problems);
        }
        image = loaded.image;
    }
    let mut rest = image.compare(target, &RenameHints::default()).diff;
    if !physical {
        rest = rest.logical_only();
    }
    if rest.is_empty() {
        Ok(())
    } else {
        Err(rest.to_text().lines().map(str::to_string).collect())
    }
}
