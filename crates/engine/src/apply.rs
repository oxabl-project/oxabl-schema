use std::time::Instant;

use oxabl_schema::{AttrText, DfEdit, ObjectRef};
use oxabl_schema_api::{
    ASK_SCRIPT_RAN, AppliedMigration, Event, Failure, FailureKind, Reply, Simulation,
    SimulationStep, VersionId,
};
use oxabl_schema_image::{Digest, Image};
use oxabl_schema_link::{Cancel, Storage};

use crate::database::{
    Action, DatabaseSide, Planned, announce_end, announce_start, differ, for_person, planned,
};
use crate::exports::Exports;
use crate::schema::storage;
use crate::{Leg, Record, Run, lock};

fn refused(message: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Refused, message)
}

/// The digest of a schema as the text of the record.
pub(crate) fn digest_text(digest: &Digest) -> String {
    digest
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The schema after the first `count` steps of the leg: their loads, index
/// builds and area moves, and the LOB areas that a person moves.
fn after(leg: &Leg, steps: &[Planned<'_>], count: usize) -> Result<Image, Failure> {
    let invalid = |text: String| Failure::new(FailureKind::Invalid, text);
    let mut image = leg.from.clone();
    for planned in steps.iter().take(count) {
        if let Action::Person(_) = planned.action {
            image = lob_areas(image, &leg.to);
            continue;
        }
        let edit = match planned.action {
            Action::Load(df) => {
                let loaded = image.apply_df(df).map_err(|e| invalid(e.to_string()))?;
                image = retyped(loaded.image, df)?;
                continue;
            }
            Action::Activate { table, index } => DfEdit::RemoveAttribute {
                object: ObjectRef::index(table, index),
                keyword: "INACTIVE".to_string(),
            },
            Action::Move { table, index, area } => DfEdit::SetAttribute {
                object: index
                    .map_or_else(|| ObjectRef::table(table), |i| ObjectRef::index(table, i)),
                attribute: AttrText {
                    keyword: "AREA".to_string(),
                    value: Some(format!("\"{area}\"")),
                },
            },
            Action::Script(_) | Action::Person(_) => continue,
        };
        if let Ok(edited) = image.edit(&[edit]) {
            image = edited;
        }
    }
    Ok(image)
}

/// `image` with the LOB areas of the fields of `to`: what a person does
/// when OpenEdge cannot move a LOB field.
fn lob_areas(image: Image, to: &Image) -> Image {
    let changes = oxabl_schema_migrate::changes(&image, to, &[]);
    let mut edits = Vec::new();
    for table in &changes.objects {
        for field in &table.members {
            let area = field
                .attributes
                .iter()
                .find(|a| a.keyword == "LOB-AREA" && a.new.is_some());
            if let Some(area) = area {
                edits.push(DfEdit::SetAttribute {
                    object: ObjectRef::field(&table.object.name, &field.object.name),
                    attribute: AttrText {
                        keyword: "LOB-AREA".to_string(),
                        value: area.new.clone(),
                    },
                });
            }
        }
    }
    image.edit(&edits).unwrap_or(image)
}

/// Makes the type changes of `UPDATE FIELD … AS`, which a database makes and
/// the loader of an image leaves out.
fn retyped(mut image: Image, df: &str) -> Result<Image, Failure> {
    for line in df.lines().filter(|line| line.starts_with("UPDATE FIELD ")) {
        let parts: Vec<&str> = line.split('"').collect();
        let data_type = parts
            .get(4)
            .and_then(|rest| rest.trim().strip_prefix("AS "));
        let (Some(data_type), Some(field), Some(table)) = (data_type, parts.get(1), parts.get(3))
        else {
            continue;
        };
        let field = oxabl_schema::ObjectRef::field(table, field);
        image = image
            .set_type(&field, data_type.trim())
            .map_err(|problem| Failure::new(FailureKind::Invalid, problem.to_string()))?;
    }
    Ok(image)
}

/// Where the apply starts, and the steps that ran before.
struct Start {
    at: usize,
    steps: Vec<SimulationStep>,
    started_ms: Option<i64>,
}

/// The message of a script that started and has no outcome yet.
const STARTED: &str = "It started, and the app stopped before it ended.";

/// The message of a script that failed after it started.
const FAILED: &str = "It failed after it started, so it may have changed some rows.";

fn start_of(
    leg: &Leg,
    record: &Record,
    steps: &[Planned<'_>],
    live: &Image,
) -> Result<Start, Failure> {
    let version = leg.version.0;
    let connection = &record.connection;
    let Some(previous) = &record.previous else {
        differ(live, &leg.from).map_err(|message| {
            refused(format!(
                "The database of {connection} is not at the version before {version}. {message}"
            ))
        })?;
        return Ok(Start {
            at: 0,
            steps: Vec::new(),
            started_ms: None,
        });
    };
    if previous.done {
        if previous.schema_digest.as_deref() != Some(digest_text(&live.digest()).as_str()) {
            return Err(refused(format!(
                "The database of {connection} changed after version {} was applied. Compare it with that version first.",
                previous.to.0
            )));
        }
        if ended(previous) {
            return after_ended(leg, previous, live);
        }
        return Ok(Start {
            at: 0,
            steps: Vec::new(),
            started_ms: None,
        });
    }
    continue_of(leg, (previous, record.script_ran), steps, live)
}

/// The name of the step that records an apply that a person ended.
pub(crate) const ENDED: &str = "End the apply";

/// Whether a person ended the apply of `previous` with the database as it was.
fn ended(previous: &AppliedMigration) -> bool {
    previous.done && previous.steps.last().is_some_and(|step| step.name == ENDED)
}

/// Where an apply starts after a person ended the one before with the database as it was:
/// at the first step when the database is at the version before, and nowhere else.
fn after_ended(leg: &Leg, previous: &AppliedMigration, live: &Image) -> Result<Start, Failure> {
    differ(live, &leg.from).map_err(|differ_from| {
        refused(format!(
            "The database of {} is not at version {}, where version {} starts, because the apply of version {} ended with the database as it was. {differ_from} Choose Import from database, commit it as a new version, and apply that version: it runs nothing.",
            previous.connection,
            previous.to.0,
            leg.version.0,
            previous.to.0
        ))
    })?;
    Ok(Start {
        at: 0,
        steps: Vec::new(),
        started_ms: None,
    })
}

/// The first leg whose version the database has already, after a person ended the apply
/// before with the database as it was, and where it starts: after its last step.
fn reached(legs: &[Leg], record: &Record, live: &Image) -> Option<(usize, Start)> {
    let previous = record
        .previous
        .as_ref()
        .filter(|previous| ended(previous))?;
    let digest = digest_text(&live.digest());
    if previous.schema_digest.as_deref() != Some(digest.as_str())
        || differ(live, &legs.first()?.from).is_ok()
    {
        return None;
    }
    let index = legs.iter().position(|leg| differ(live, &leg.to).is_ok())?;
    let leg = &legs[index];
    let step = SimulationStep {
        name: "Read the database".to_string(),
        passed: true,
        elapsed_ms: 0,
        message: Some(format!(
            "The database has version {} already, so nothing ran.",
            leg.version.0
        )),
        version: Some(leg.version),
        todo: None,
    };
    let start = Start {
        at: planned(&leg.migration).len(),
        steps: vec![step],
        started_ms: None,
    };
    Some((index, start))
}

/// Where a migration that stopped goes on: after the steps that passed, or
/// after one more load when the database shows that it ran.
fn continue_of(
    leg: &Leg,
    (previous, script_ran): (&AppliedMigration, Option<bool>),
    steps: &[Planned<'_>],
    live: &Image,
) -> Result<Start, Failure> {
    let passed = previous.steps.iter().take_while(|step| step.passed).count();
    let same_steps = passed <= steps.len()
        && steps
            .iter()
            .zip(&previous.steps[..passed])
            .all(|(planned, step)| planned.name == step.name);
    if !same_steps {
        return Err(refused(
            "The migration changed since it stopped. Compare the database with its version first.",
        ));
    }
    let mut done = previous.steps[..passed].to_vec();
    let next = steps.get(passed).map(|planned| planned.action);
    let started = matches!(next, Some(Action::Script(_)))
        && !steps.get(passed).is_some_and(|planned| planned.again)
        && previous
            .steps
            .get(passed)
            .and_then(|s| s.message.as_deref())
            .is_some_and(|m| m.contains(STARTED) || m.contains(FAILED));
    let here = differ(live, &after(leg, steps, passed)?).is_ok();
    if started && here {
        return started_script(leg, previous, &steps[passed], script_ran, done);
    }
    if here {
        return Ok(Start {
            at: passed,
            steps: done,
            started_ms: Some(previous.started_ms),
        });
    }
    let modelled = next.is_some_and(|a| a.changes_schema() || matches!(a, Action::Person(_)));
    let ran = modelled && differ(live, &after(leg, steps, passed + 1)?).is_ok();
    if ran {
        let message = match next {
            Some(Action::Load(_)) => "It had run before the migration stopped.",
            _ => "Done by hand, as the database shows.",
        };
        done.push(SimulationStep {
            name: steps[passed].name.clone(),
            passed: true,
            elapsed_ms: 0,
            message: Some(message.to_string()),
            version: Some(leg.version),
            todo: None,
        });
        return Ok(Start {
            at: passed + 1,
            steps: done,
            started_ms: Some(previous.started_ms),
        });
    }
    let name = previous
        .steps
        .get(passed)
        .map_or("the end", |step| step.name.as_str());
    Err(refused(format!(
        "The database of {} is not where version {} stopped, at {name}. Compare it with the version before.",
        previous.connection, leg.version.0
    )))
}

/// Where a migration goes on after a script that started and has no
/// outcome: after it when the person says it ran, at it when they say to
/// run it again, and nowhere until they say.
fn started_script(
    leg: &Leg,
    previous: &AppliedMigration,
    planned: &Planned<'_>,
    script_ran: Option<bool>,
    mut done: Vec<SimulationStep>,
) -> Result<Start, Failure> {
    let at = done.len();
    match script_ran {
        None => {
            let failed = (previous.steps.get(at))
                .and_then(|step| step.message.as_deref())
                .is_some_and(|message| message.contains(FAILED));
            let what = if failed {
                "failed after it started"
            } else {
                "started, and the app stopped before it ended"
            };
            Err(refused(format!(
                "{} {what} in the database of {}. Check the database, then apply again and {ASK_SCRIPT_RAN}.",
                planned.name, previous.connection
            )))
        }
        Some(false) => Ok(Start {
            at,
            steps: done,
            started_ms: Some(previous.started_ms),
        }),
        Some(true) => {
            done.push(SimulationStep {
                name: planned.name.clone(),
                passed: true,
                elapsed_ms: 0,
                message: Some("It ran, as you said.".to_string()),
                version: Some(leg.version),
                todo: None,
            });
            Ok(Start {
                at: at + 1,
                steps: done,
                started_ms: Some(previous.started_ms),
            })
        }
    }
}

/// What a stop in the middle of a step leaves, after `Cancelled.`.
fn stopped(action: Action<'_>) -> String {
    let left = match action {
        Action::Load(_) => {
            "The database may hold part of the load. Apply again: the app reads the database and goes on where it can."
        }
        Action::Script(_) => STARTED,
        Action::Activate { .. } | Action::Move { .. } => {
            "proutil stopped in the middle; OpenEdge repairs the database when it opens next. Apply again: the app reads the database and goes on where it can."
        }
        Action::Person(_) => return "Cancelled.".to_string(),
    };
    format!("Cancelled. {left}")
}

/// How a step on the database ended.
enum Ran {
    Passed,
    /// A script that passed, with what it printed.
    Said(String),
    Failed(String),
    /// A person does it: what to say, and the exact text, such as a
    /// `proutil` line.
    Todo(String, String),
}

/// How a script ended. An export says where it wrote its rows.
fn ran(run: oxabl_schema_api::ScriptRun, exported: bool) -> Ran {
    match (run.passed, exported) {
        (true, true) => Ran::Said(run.output.trim().to_string()),
        (true, false) => Ran::Passed,
        (false, _) => Ran::Failed(run.output),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl DatabaseSide {
    /// Runs the migration of each version in the connected database, records
    /// each step, and stops at the first step that fails.
    pub(crate) fn apply(
        &mut self,
        run: &Run,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        self.develop(&run.confirm)?;
        let Some(record) = &run.record else {
            return Err(Failure::new(
                FailureKind::Invalid,
                "The migration has no record.",
            ));
        };
        let live = self.dump(cancel, events)?;
        let (skip, first) = match reached(&run.legs, record, &live) {
            Some((index, start)) => (index, start),
            None => {
                let steps = planned(&run.legs[0].migration);
                (0, start_of(&run.legs[0], record, &steps, &live)?)
            }
        };
        let mut start = Some(first);
        let exports = Exports::apply(
            &record.connection,
            self.shared.world().now_ms(),
            self.last_exports.as_ref(),
        );
        self.last_exports = Some(exports.clone());
        let mut done = Vec::new();
        for leg in &run.legs[skip..] {
            let applied =
                self.apply_leg((leg, start.take()), (record, &exports), cancel, events)?;
            let passed = applied.done;
            done.extend(applied.steps);
            if !passed {
                break;
            }
        }
        events.push(Event::ConnectionChanged);
        let passed =
            done.last().is_some_and(|step| step.passed) && done.iter().all(|step| step.passed);
        Ok(Reply::Simulation(Simulation {
            passed,
            steps: done,
        }))
    }

    /// Runs the migration of one version from `start`, or from its first step.
    fn apply_leg(
        &mut self,
        (leg, start): (&Leg, Option<Start>),
        (record, exports): (&Record, &Exports),
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<AppliedMigration, Failure> {
        let steps = planned(&leg.migration);
        let start = start.unwrap_or(Start {
            at: 0,
            steps: Vec::new(),
            started_ms: None,
        });
        let now = self.shared.world().now_ms();
        let mut applied = AppliedMigration {
            connection: record.connection.clone(),
            from: leg.from_version,
            to: leg.version,
            started_ms: start.started_ms.unwrap_or(now),
            updated_ms: now,
            steps: start.steps,
            done: false,
            schema_digest: None,
        };
        self.keep(record, &mut applied)?;
        for planned in &steps[start.at.min(steps.len())..] {
            if let Action::Script(_) = planned.action {
                applied.steps.push(SimulationStep {
                    name: planned.name.clone(),
                    passed: false,
                    elapsed_ms: 0,
                    message: Some(STARTED.to_string()),
                    version: Some(leg.version),
                    todo: None,
                });
                self.keep(record, &mut applied)?;
                applied.steps.pop();
            }
            let step = self.step((planned, leg.version), exports, cancel, events);
            let passed = step.passed;
            applied.steps.push(step);
            self.keep(record, &mut applied)?;
            if !passed {
                return Ok(applied);
            }
        }
        self.finish((leg, record), &mut applied, cancel, events)?;
        Ok(applied)
    }

    /// Reads the schema of the database: the run is done only when it is
    /// the schema of the version.
    fn finish(
        &mut self,
        (leg, record): (&Leg, &Record),
        applied: &mut AppliedMigration,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<(), Failure> {
        let name = "Read the new schema";
        announce_start(&self.shared, name, Some(applied.to), events);
        let started = Instant::now();
        let dumped = self.dump(cancel, events);
        let (passed, message) = match &dumped {
            Ok(image) => match differ(image, &leg.to) {
                Ok(()) => {
                    applied.schema_digest = Some(digest_text(&image.digest()));
                    (true, None)
                }
                Err(found) => (
                    false,
                    Some(format!(
                        "The database is not at version {} after the steps. {found}",
                        leg.version.0
                    )),
                ),
            },
            Err(failure) => (false, Some(failure.message.clone())),
        };
        let step = SimulationStep {
            name: name.to_string(),
            passed,
            elapsed_ms: elapsed_ms(started),
            message,
            version: Some(applied.to),
            todo: None,
        };
        announce_end(&self.shared, &step, events);
        applied.steps.push(step);
        applied.done = passed;
        self.keep(record, applied)
    }

    /// Writes the record now, so that a stop shows where it happened.
    fn keep(&self, record: &Record, applied: &mut AppliedMigration) -> Result<(), Failure> {
        applied.updated_ms = self.shared.world().now_ms();
        lock(&record.store).record_applied(applied).map_err(storage)
    }

    fn step(
        &mut self,
        (planned, version): (&Planned<'_>, VersionId),
        exports: &Exports,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> SimulationStep {
        announce_start(&self.shared, &planned.name, Some(version), events);
        let started = Instant::now();
        let storage = |done: Storage| match done {
            Storage::Done => Ran::Passed,
            Storage::ForPerson(line) => {
                Ran::Todo(format!("run `{line}` where the database is"), line)
            }
        };
        let outcome = self.with_link(events, |link| match planned.action {
            Action::Load(df) => link.load(df, cancel).map(|()| Ran::Passed),
            Action::Script(abl) => {
                let placed = exports.place(abl, version);
                let exported = placed != abl;
                link.run(&placed, cancel).map(|run| ran(run, exported))
            }
            Action::Activate { table, index } => {
                link.activate_index(table, index, cancel).map(storage)
            }
            Action::Move { table, index, area } => {
                link.move_to_area(table, index, area, cancel).map(storage)
            }
            Action::Person(text) => Ok(Ran::Todo(text.to_string(), text.to_string())),
        });
        let passed = matches!(outcome, Ok(Ran::Passed | Ran::Said(_)));
        let (message, todo) = match outcome {
            Ok(Ran::Passed) => (None, None),
            Ok(Ran::Said(output)) => (Some(output), None),
            Ok(Ran::Failed(output)) => (Some(format!("{FAILED} {output}")), None),
            Ok(Ran::Todo(what, todo)) => (Some(for_person(&what)), Some(todo)),
            Err(failure) if failure.kind == FailureKind::Cancelled => {
                (Some(stopped(planned.action)), None)
            }
            Err(failure) if matches!(planned.action, Action::Script(_)) => {
                (Some(format!("{STARTED} {}", failure.message)), None)
            }
            Err(failure) => (Some(failure.message), None),
        };
        let step = SimulationStep {
            name: planned.name.clone(),
            passed,
            elapsed_ms: elapsed_ms(started),
            message,
            version: Some(version),
            todo,
        };
        announce_end(&self.shared, &step, events);
        step
    }
}
