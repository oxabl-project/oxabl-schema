use std::time::Instant;

use oxabl_schema_api::{
    AppliedMigration, Event, Failure, FailureKind, Reply, Simulation, SimulationStep,
};
use oxabl_schema_image::{Digest, Image};
use oxabl_schema_link::Cancel;

use crate::database::{Action, DatabaseSide, Planned, differ, planned};
use crate::schema::storage;
use crate::{Record, Run, lock};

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
            image = loaded.image;
        }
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
    run: &Run,
    record: &Record,
    steps: &[Planned<'_>],
    live: &Image,
) -> Result<Start, Failure> {
    let version = run.version.0;
    let connection = &record.connection;
    let Some(previous) = &record.previous else {
        differ(live, &run.from).map_err(|message| {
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
    continue_of(run, previous, steps, live)
}

/// Where a migration that stopped goes on: after the steps that passed, or
/// after one more load when the database shows that it ran.
fn continue_of(
    run: &Run,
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
    if differ(live, &after(&run.from, steps, passed)?).is_ok() {
        return Ok(Start {
            at: passed,
            steps: done,
            started_ms: Some(previous.started_ms),
        });
    }
    let next_loads = steps
        .get(passed)
        .is_some_and(|planned| matches!(planned.action, Action::Load(_)));
    if next_loads && differ(live, &after(&run.from, steps, passed + 1)?).is_ok() {
        done.push(SimulationStep {
            name: steps[passed].name.clone(),
            passed: true,
            elapsed_ms: 0,
            message: Some("It had run before the migration stopped.".to_string()),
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
        previous.connection, run.version.0
    )))
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl DatabaseSide {
    /// Runs a migration in the connected database and records each step.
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
        let steps = planned(&run.migration);
        let live = self.dump(cancel, events)?;
        let start = start_of(run, record, &steps, &live)?;
        let now = self.shared.world().now_ms();
        let mut applied = AppliedMigration {
            connection: record.connection.clone(),
            from: record.from,
            to: run.version,
            started_ms: start.started_ms.unwrap_or(now),
            updated_ms: now,
            steps: start.steps,
            done: false,
            schema_digest: None,
        };
        self.keep(record, &mut applied)?;
        for planned in &steps[start.at..] {
            let step = self.step(planned, cancel, events);
            let passed = step.passed;
            applied.steps.push(step);
            self.keep(record, &mut applied)?;
            if !passed {
                events.push(Event::ConnectionChanged);
                return Ok(reply(applied));
            }
        }
        self.finish(record, &mut applied, cancel, events)?;
        events.push(Event::ConnectionChanged);
        Ok(reply(applied))
    }

    fn finish(
        &mut self,
        record: &Record,
        applied: &mut AppliedMigration,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<(), Failure> {
        let started = Instant::now();
        let dumped = self.dump(cancel, events);
        let (passed, message) = match &dumped {
            Ok(image) => {
                applied.schema_digest = Some(digest_text(&image.digest()));
                (true, None)
            }
            Err(failure) => (false, Some(failure.message.clone())),
        };
        applied.steps.push(SimulationStep {
            name: "Read the new schema".to_string(),
            passed,
            elapsed_ms: elapsed_ms(started),
            message,
        });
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
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> SimulationStep {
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
        SimulationStep {
            name: planned.name.clone(),
            passed: message.is_none(),
            elapsed_ms: elapsed_ms(started),
            message,
        }
    }
}

fn reply(applied: AppliedMigration) -> Reply {
    Reply::Simulation(Simulation {
        passed: applied.done,
        steps: applied.steps,
    })
}
