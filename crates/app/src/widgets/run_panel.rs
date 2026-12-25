//! The steps of a simulation or an apply while it runs and after, and where
//! each database stands.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::IconName;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, Role, SharedString, div};
use oxabl_schema_api::{AppliedMigration, Simulation, SimulationStep, VersionId};

use crate::widgets::step_detail::{OnDone, TodoIds, todo_block};

use crate::session::Running;
use crate::theme::Look;
use crate::widgets::caption;
use crate::widgets::format::ago;

/// The most databases that the list shows.
const DATABASES_SHOWN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Simulate,
    Apply,
}

impl RunKind {
    fn title(self) -> &'static str {
        match self {
            RunKind::Simulate => "Test run",
            RunKind::Apply => "Apply",
        }
    }
}

/// What to do about a step that failed, in plain words.
#[must_use]
pub fn advice(kind: RunKind, step: &SimulationStep) -> &'static str {
    if step.todo.is_some() {
        return "This step is for you: run the line below where the database is, then choose \
                I did it. The app checks the database and goes on.";
    }
    let cancelled = step
        .message
        .as_deref()
        .is_some_and(|m| m.starts_with("Cancelled."));
    let script = step.name.starts_with("Run ");
    let load = step.name.starts_with("Load ");
    match (kind, cancelled, script, load) {
        (RunKind::Apply, true, _, _) => "You stopped it. Apply again to go on from this step.",
        (RunKind::Simulate, true, _, _) => "You stopped it. Simulate again when you are ready.",
        (RunKind::Simulate, _, true, _) => {
            "The script failed. Fix it in the step list, save, and simulate again."
        }
        (RunKind::Apply, _, true, _) => {
            "The script failed. Fix it in the step list, save, and apply again: it goes on from this step."
        }
        (_, _, _, true) => {
            "The database refused this part of the schema. Change the schema, commit, and plan again."
        }
        _ if step.name.starts_with("Build the index") => {
            "The index could not be built. Read the message: duplicate keys in a unique index \
             are the usual cause. Fix the rows, then apply again: it goes on from this step."
        }
        _ if step.name.starts_with("Move ") => {
            "The area move failed. Check that the area exists and has room, then apply again: \
             it goes on from this step."
        }
        _ if step.name.starts_with("Dump and load") => {
            "This step is for you. Do what it says, then apply again: the app checks it and goes on."
        }
        _ => match step.name.as_str() {
            "Make a test database" => {
                "The app could not make a test database. Check the connection in Settings."
            }
            "Compare with the new version" => {
                "The database did not end equal to the version. Read the difference and plan again."
            }
            _ => "Read the message, fix what it names, and try again.",
        },
    }
}

/// The steps that ended, the one that runs, and its time so far.
pub fn running(kind: RunKind, running: &Running, cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let current = running.current.as_ref().map(|(name, version, started)| {
        let seconds = started.elapsed().as_secs();
        let spinner = gpui_kit::component::Icon::new(IconName::LoaderCircle)
            .size(look.grid(4))
            .text_color(look.c(|p| p.accent));
        let line = row_line(spinner, *version, name, format!("{seconds} s"), cx);
        div()
            .id("run-current")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(format!("Running {name}, {seconds} s")))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_sm()
            .child(line)
    });
    let waiting = current.is_none().then(|| {
        div()
            .text_sm()
            .text_color(look.c(|p| p.text_muted))
            .child("Starting…")
    });
    panel(kind)
        .children((running.ended.iter().enumerate()).map(|(at, step)| step_row(at, step, cx)))
        .children(current)
        .children(waiting)
        .into_any_element()
}

/// The steps of a run that ended, with advice for the one that failed and,
/// for a step that the person must do, its text with Copy and "I did it".
pub fn ended(
    kind: RunKind,
    simulation: &Simulation,
    on_done: Option<OnDone>,
    cx: &App,
) -> AnyElement {
    let look = *Look::global(cx);
    let (steps, passed) = (&simulation.steps, simulation.passed);
    let failed = steps.iter().find(|step| !step.passed);
    let stopped = failed.is_some_and(|step| {
        step.message
            .as_deref()
            .is_some_and(|m| m.starts_with("Cancelled."))
    });
    let todo = failed.and_then(|step| step.todo.clone());
    let summary = match (passed, stopped, todo.is_some(), kind) {
        (true, _, _, RunKind::Simulate) => "Every step passed.",
        (true, _, _, RunKind::Apply) => "Applied. The database is at this version.",
        (false, true, _, _) => "Stopped.",
        (false, false, true, _) => "Waiting for you.",
        (false, false, false, _) => "A step failed.",
    };
    let on_done = on_done.filter(|_| kind == RunKind::Apply);
    panel(kind)
        .child(
            div()
                .id("run-summary")
                .test_support()
                .role(Role::Status)
                .aria_label(summary)
                .text_sm()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(summary),
        )
        .children(
            steps
                .iter()
                .enumerate()
                .map(|(at, step)| step_row(at, step, cx)),
        )
        .children(failed.map(|step| {
            let text = advice(kind, step);
            div()
                .id("run-advice")
                .test_support()
                .role(Role::Note)
                .aria_label(text)
                .mt(look.grid(1))
                .p(look.grid(2))
                .rounded(look.grid(1))
                .bg(look.c(|p| p.hover))
                .text_sm()
                .child(text)
        }))
        .children(todo.map(|text| todo_block(RUN_IDS, text, on_done, cx)))
        .into_any_element()
}

const RUN_IDS: TodoIds = ("run-todo", "run-copy", "run-did-it");

/// A run that could not start, such as without a connection.
pub fn refused(kind: RunKind, message: &str, cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    panel(kind)
        .child(
            div()
                .id("run-refused")
                .test_support()
                .role(Role::Alert)
                .aria_label(SharedString::from(message.to_string()))
                .text_sm()
                .text_color(look.c(|p| p.removed))
                .child(SharedString::from(message.to_string())),
        )
        .into_any_element()
}

fn panel(kind: RunKind) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id("migration-run")
        .role(Role::Group)
        .aria_label(kind.title())
        .flex()
        .flex_col()
        .gap(gpui_kit::px(4.))
}

/// A time as `420 ms` or `4.2 s`.
fn duration(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else {
        format!("{}.{} s", ms / 1_000, ms % 1_000 / 100)
    }
}

/// One line of a step: a mark, the version, the name and the time, in
/// columns that line up from row to row.
fn row_line(
    mark: impl IntoElement,
    version: Option<VersionId>,
    name: &str,
    time: String,
    cx: &App,
) -> impl IntoElement {
    let look = *Look::global(cx);
    let version = version.map(|v| format!("v{}", v.0)).unwrap_or_default();
    div()
        .flex()
        .items_center()
        .gap(look.grid(2))
        .child(mark)
        .child(
            div()
                .flex_none()
                .w(look.grid(7))
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(version)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(name.to_string())),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(time)),
        )
}

fn step_row(at: usize, step: &SimulationStep, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let (mark, color, word) = if step.passed {
        (IconName::CircleCheck, look.c(|p| p.added), "passed")
    } else {
        (IconName::CircleX, look.c(|p| p.removed), "failed")
    };
    let version = step
        .version
        .map(|v| format!("v{} ", v.0))
        .unwrap_or_default();
    let label = match &step.message {
        Some(message) => format!("{version}{} {word}: {message}", step.name),
        None => format!("{version}{} {word}", step.name),
    };
    let icon = gpui_kit::component::Icon::new(mark)
        .size(look.grid(4))
        .text_color(color);
    div()
        .id(ElementId::NamedInteger("run-step".into(), at as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(label))
        .flex()
        .flex_col()
        .text_sm()
        .child(row_line(
            icon,
            step.version,
            &step.name,
            duration(step.elapsed_ms),
            cx,
        ))
        .children(
            (step.message.clone())
                .filter(|_| step.todo.is_none())
                .map(|message| message_line(at, message, cx)),
        )
}

/// The first line of what the runtime said, with all of it in a tooltip.
fn message_line(at: usize, message: String, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let first = message.lines().next().unwrap_or_default().to_string();
    let more = message.lines().nth(1).is_some();
    div()
        .id(ElementId::NamedInteger("run-message".into(), at as u64))
        .pl(look.grid(15))
        .text_xs()
        .text_color(look.c(|p| p.text_muted))
        .when(more, |this| {
            this.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(message.clone()).build(window, cx)
            })
        })
        .child(SharedString::from(if more {
            format!("{first} …")
        } else {
            first
        }))
}

/// Where each database stands, from the record of applied migrations.
pub fn databases(records: &[AppliedMigration], now_ms: i64, cx: &App) -> Option<AnyElement> {
    let look = *Look::global(cx);
    let mut latest: Vec<&AppliedMigration> = Vec::new();
    for record in records {
        match latest
            .iter_mut()
            .find(|r| r.connection == record.connection)
        {
            Some(slot) if slot.updated_ms < record.updated_ms => *slot = record,
            Some(_) => {}
            None => latest.push(record),
        }
    }
    if latest.is_empty() {
        return None;
    }
    latest.sort_by(|a, b| a.connection.cmp(&b.connection));
    let rows = (latest.iter().take(DATABASES_SHOWN).enumerate())
        .map(|(at, record)| database_row(at, record, now_ms, cx));
    Some(
        div()
            .id("migration-databases")
            .test_support()
            .role(Role::List)
            .aria_label("Databases")
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .child(caption("Databases", cx))
            .children(rows)
            .into_any_element(),
    )
}

/// One database in words, such as `dev is at version 3, 5 min ago`.
#[must_use]
pub fn standing(record: &AppliedMigration, now_ms: i64) -> String {
    let when = ago(record.updated_ms, now_ms);
    if record.done {
        return format!(
            "{} is at version {}, {when}.",
            record.connection, record.to.0
        );
    }
    let failed = record.steps.iter().rev().find(|s| !s.passed);
    if let Some(step) = failed.filter(|s| s.todo.is_some()) {
        return format!(
            "{} waits for you in version {} at {}, {when}.",
            record.connection, record.to.0, step.name
        );
    }
    match failed {
        Some(step) => format!(
            "{} stopped in version {} at {}, {when}. Apply again to go on.",
            record.connection, record.to.0, step.name
        ),
        None => format!(
            "{} is on its way to version {}, {when}.",
            record.connection, record.to.0
        ),
    }
}

fn database_row(at: usize, record: &AppliedMigration, now_ms: i64, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let text = standing(record, now_ms);
    let (mark, color) = if record.done {
        (IconName::CircleCheck, look.c(|p| p.added))
    } else {
        (IconName::TriangleAlert, look.c(|p| p.changed))
    };
    div()
        .id(ElementId::NamedInteger("database".into(), at as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(text.clone()))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_sm()
        .child(
            gpui_kit::component::Icon::new(mark)
                .size(look.grid(4))
                .text_color(color),
        )
        .child(div().flex_1().min_w_0().child(SharedString::from(text)))
}
