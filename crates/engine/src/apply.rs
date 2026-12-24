use std::time::Instant;

use oxabl_schema_api::{
    AppliedMigration, Event, Failure, FailureKind, Reply, Simulation, SimulationStep, VersionId,
};
use oxabl_schema_image::{Digest, Image};
use oxabl_schema_link::Cancel;

use crate::database::{
    Action, DatabaseSide, Planned, announce_end, announce_start, differ, planned,
};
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

/// The schema after the loads of the first `count` steps.
fn after(from: &Image, steps: &[Planned<'_>], count: usize) -> Result<Image, Failure> {
    let mut image = from.clone();
    for planned in steps.iter().take(count) {
        if let Action::Load(df) = planned.action {
            let loaded = image
                .apply_df(df)
                .map_err(|error| Failure::new(FailureKind::Invalid, error.to_string()))?;
            image = retyped(loaded.image, df)?;
        }
    }
    Ok(image)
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
        return Ok(Start {
            at: 0,
            steps: Vec::new(),
            started_ms: None,
        });
    }
    continue_of(leg, previous, steps, live)
}

/// Where a migration that stopped goes on: after the steps that passed, or
/// after one more load when the database shows that it ran.
fn continue_of(
    leg: &Leg,
    previous: &AppliedMigration,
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
    if differ(live, &after(&leg.from, steps, passed)?).is_ok() {
        return Ok(Start {
            at: passed,
            steps: done,
            started_ms: Some(previous.started_ms),
        });
    }
    let next_loads = steps
        .get(passed)
        .is_some_and(|planned| matches!(planned.action, Action::Load(_)));
    if next_loads && differ(live, &after(&leg.from, steps, passed + 1)?).is_ok() {
        done.push(SimulationStep {
            name: steps[passed].name.clone(),
            passed: true,
            elapsed_ms: 0,
            message: Some("It had run before the migration stopped.".to_string()),
            version: Some(leg.version),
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
        let first = planned(&run.legs[0].migration);
        let mut start = Some(start_of(&run.legs[0], record, &first, &live)?);
        let mut done = Vec::new();
        for leg in &run.legs {
            let applied = self.apply_leg((leg, start.take()), record, cancel, events)?;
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
        record: &Record,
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
            let step = self.step(planned, leg.version, cancel, events);
            let passed = step.passed;
            applied.steps.push(step);
            self.keep(record, &mut applied)?;
            if !passed {
                return Ok(applied);
            }
        }
        self.finish(record, &mut applied, cancel, events)?;
        Ok(applied)
    }

    fn finish(
        &mut self,
        record: &Record,
        applied: &mut AppliedMigration,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<(), Failure> {
        let name = "Read the new schema";
        announce_start(&self.shared, name, Some(applied.to), events);
        let started = Instant::now();
        let dumped = self.dump(cancel, events);
        let (passed, message) = match &dumped {
            Ok(image) => {
                applied.schema_digest = Some(digest_text(&image.digest()));
                (true, None)
            }
            Err(failure) => (false, Some(failure.message.clone())),
        };
        let step = SimulationStep {
            name: name.to_string(),
            passed,
            elapsed_ms: elapsed_ms(started),
            message,
            version: Some(applied.to),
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
        planned: &Planned<'_>,
        version: VersionId,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> SimulationStep {
        announce_start(&self.shared, &planned.name, Some(version), events);
        let started = Instant::now();
        let outcome = self.with_link(events, |link| match planned.action {
            Action::Load(df) => link.load(df, cancel).map(|()| None),
            Action::Script(abl) => link
                .run(abl, cancel)
                .map(|run| (!run.passed).then_some(run.output)),
        });
        let message = match outcome {
            Ok(None) => None,
            Ok(Some(output)) => Some(output),
            Err(failure) => Some(failure.message),
        };
        let step = SimulationStep {
            name: planned.name.clone(),
            passed: message.is_none(),
            elapsed_ms: elapsed_ms(started),
            message,
            version: Some(version),
        };
        announce_end(&self.shared, &step, events);
        step
    }
}
