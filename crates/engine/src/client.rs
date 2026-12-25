use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{
    Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use oxabl_schema_api::{Command, ConnectionState, Event, Failure, FailureKind, Reply};
use oxabl_schema_link::Cancel;

use crate::database::DatabaseSide;
use crate::schema::SchemaSide;
use crate::{DatabaseJob, EVENTS_MAX, Engine, Parts, STEPS_MAX, Shared, Step, lock};

/// The most requests that wait for the engine thread, and for the database thread.
pub const REQUESTS_MAX: usize = 64;

/// The most listeners of events.
pub const LISTENERS_MAX: usize = 64;

/// The longest time that an edit waits before the draft is saved.
pub const SAVE_DELAY: Duration = Duration::from_secs(2);

/// How often the engine thread looks whether findings of another thread are done.
pub const ADVICE_POLL: Duration = Duration::from_millis(10);

/// The shortest time between two measurements of periodic sampling.
pub const SAMPLE_EVERY_MIN: Duration = Duration::from_secs(1);

type Answer = Result<Reply, Failure>;
type Callback = Box<dyn FnOnce(Answer) + Send>;

fn closing() -> Failure {
    Failure::new(FailureKind::Cancelled, "The app is closing.")
}

enum Respond {
    Channel(SyncSender<Answer>),
    Callback(Callback),
    Nobody,
}

impl Respond {
    fn send(self, answer: Answer) {
        match self {
            Respond::Channel(sender) => {
                // The person may have dropped the `Pending`.
                if sender.try_send(answer).is_err() {}
            }
            Respond::Callback(callback) => {
                if catch_unwind(AssertUnwindSafe(|| callback(answer))).is_err() {}
            }
            Respond::Nobody => {}
        }
    }
}

struct Request {
    step: Step,
    cancel: Cancel,
    respond: Respond,
    hops: usize,
}

enum ToEngine {
    Request(Request),
    Sample(Option<Duration>),
    Close,
}

type Listeners = Arc<Mutex<Vec<SyncSender<Event>>>>;

fn publish(listeners: &Listeners, events: &mut Vec<Event>) {
    if events.is_empty() {
        return;
    }
    let mut list = lock(listeners);
    for event in events.drain(..) {
        list.retain(|listener| listener.try_send(event.clone()).is_ok());
    }
}

fn panicked() -> Failure {
    Failure::new(
        FailureKind::Invalid,
        "Something went wrong in the app. The project on disk is unchanged.",
    )
}

/// An answer that arrives later.
pub struct Pending {
    receiver: Receiver<Answer>,
    cancel: Cancel,
}

impl Pending {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn wait(self) -> Answer {
        self.receiver.recv().unwrap_or_else(|_| Err(closing()))
    }

    /// The answer when it is there. It is given once.
    pub fn try_take(&mut self) -> Option<Answer> {
        match self.receiver.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(closing())),
        }
    }
}

struct Inner {
    shared: Arc<Shared>,
    to_engine: SyncSender<ToEngine>,
    listeners: Listeners,
    running: Arc<Mutex<Option<Cancel>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(cancel) = lock(&self.running).as_ref() {
            cancel.cancel();
        }
        let current = std::thread::current().id();
        let mut threads = lock(&self.threads);
        let inside = threads.iter().any(|thread| thread.thread().id() == current);
        let closed = if inside {
            self.to_engine.try_send(ToEngine::Close).is_ok()
        } else {
            self.to_engine.send(ToEngine::Close).is_ok()
        };
        if !closed {
            return;
        }
        for thread in threads.drain(..) {
            if thread.thread().id() != current && thread.join().is_err() {}
        }
    }
}

/// Sends commands to one engine. Clones share the engine.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl Client {
    #[must_use]
    pub fn start(parts: Parts) -> Client {
        let (schema, database) = Engine::new(parts).split();
        let shared = Arc::clone(&schema.shared);
        let (to_engine, engine_queue) = sync_channel(REQUESTS_MAX);
        let (to_database, database_queue) = sync_channel(REQUESTS_MAX);
        let listeners: Listeners = Arc::default();
        let heard = Arc::clone(&listeners);
        shared.set_notify(Arc::new(move |event| publish(&heard, &mut vec![event])));
        let running: Arc<Mutex<Option<Cancel>>> = Arc::default();
        let database_thread = DatabaseThread {
            side: database,
            queue: database_queue,
            to_engine: to_engine.clone(),
            listeners: Arc::clone(&listeners),
            running: Arc::clone(&running),
        };
        let engine_thread = EngineThread {
            side: schema,
            queue: engine_queue,
            to_database,
            listeners: Arc::clone(&listeners),
            first_unsaved: None,
            sample_every: None,
            next_sample: None,
        };
        let mut threads = Vec::new();
        let spawn = |name: &str, body: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name.to_string())
                .spawn(body)
                .ok()
        };
        threads.extend(spawn(
            "schema engine",
            Box::new(move || engine_thread.run()),
        ));
        threads.extend(spawn("database", Box::new(move || database_thread.run())));
        Client {
            inner: Arc::new(Inner {
                shared,
                to_engine,
                listeners,
                running,
                threads: Mutex::new(threads),
            }),
        }
    }

    fn submit(&self, command: Command, respond: Respond) -> Cancel {
        let connecting = matches!(
            self.inner.shared.state(),
            ConnectionState::Connecting { .. }
        );
        if command == Command::Disconnect && connecting {
            if let Some(running) = lock(&self.inner.running).as_ref() {
                running.cancel();
            }
        }
        let cancel = Cancel::default();
        let request = Request {
            step: Step::first(command),
            cancel: cancel.clone(),
            respond,
            hops: 0,
        };
        match self.inner.to_engine.try_send(ToEngine::Request(request)) {
            Ok(()) => {}
            Err(TrySendError::Full(ToEngine::Request(request))) => request.respond.send(Err(
                Failure::new(FailureKind::Cancelled, "The app is busy. Try again."),
            )),
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(ToEngine::Request(request))) => {
                request.respond.send(Err(closing()));
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
        cancel
    }

    #[must_use]
    pub fn send(&self, command: Command) -> Pending {
        let (sender, receiver) = sync_channel(1);
        let cancel = self.submit(command, Respond::Channel(sender));
        Pending { receiver, cancel }
    }

    /// Sends a command and calls `done` with its answer on an engine thread.
    pub fn send_with(
        &self,
        command: Command,
        done: impl FnOnce(Answer) + Send + 'static,
    ) -> Cancel {
        self.submit(command, Respond::Callback(Box::new(done)))
    }

    pub fn call(&self, command: Command) -> Answer {
        self.send(command).wait()
    }

    /// Every event from now on. A listener that falls `EVENTS_MAX` behind is dropped.
    #[must_use]
    pub fn events(&self) -> Receiver<Event> {
        let (sender, receiver) = sync_channel(EVENTS_MAX);
        let mut list = lock(&self.inner.listeners);
        if list.len() < LISTENERS_MAX {
            list.push(sender);
        }
        receiver
    }

    /// Measures the connected database every `every`, or stops with `None`.
    pub fn sample(&self, every: Option<Duration>) {
        let every = every.map(|every| every.max(SAMPLE_EVERY_MIN));
        if self
            .inner
            .to_engine
            .try_send(ToEngine::Sample(every))
            .is_err()
        {}
    }
}

struct EngineThread {
    side: SchemaSide,
    queue: Receiver<ToEngine>,
    to_database: SyncSender<Request>,
    listeners: Listeners,
    first_unsaved: Option<Instant>,
    sample_every: Option<Duration>,
    next_sample: Option<Instant>,
}

impl EngineThread {
    fn run(mut self) {
        loop {
            let advice = self
                .side
                .advice_pending()
                .then(|| Instant::now() + ADVICE_POLL);
            let deadline = [
                self.first_unsaved.map(|at| at + SAVE_DELAY),
                self.next_sample,
                advice,
            ]
            .into_iter()
            .flatten()
            .min();
            let message = match deadline {
                Some(at) => self
                    .queue
                    .recv_timeout(at.saturating_duration_since(Instant::now())),
                None => self
                    .queue
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(ToEngine::Request(request)) => self.handle(request),
                Ok(ToEngine::Sample(every)) => {
                    self.sample_every = every;
                    self.next_sample = every.map(|every| Instant::now() + every);
                }
                Ok(ToEngine::Close) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.timers();
        }
        if self.side.save_draft().is_err() {}
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if self.side.advice_done() {
            let mut events = Vec::new();
            self.side.changed(&mut events);
            publish(&self.listeners, &mut events);
        }
        if self.side.draft_unsaved() {
            let first = *self.first_unsaved.get_or_insert(now);
            if now >= first + SAVE_DELAY {
                let mut events = Vec::new();
                let saved = self.side.autosave(&mut events);
                publish(&self.listeners, &mut events);
                self.first_unsaved = (!saved).then_some(now);
            }
        } else {
            self.first_unsaved = None;
        }
        if let (Some(every), Some(at)) = (self.sample_every, self.next_sample) {
            if now >= at {
                self.next_sample = Some(now + every);
                let request = Request {
                    step: Step::Database(DatabaseJob::Command(Command::Measure)),
                    cancel: Cancel::default(),
                    respond: Respond::Nobody,
                    hops: 0,
                };
                if self.to_database.try_send(request).is_err() {}
            }
        }
    }

    fn handle(&mut self, mut request: Request) {
        let mut events = Vec::new();
        loop {
            if request.hops > STEPS_MAX {
                request.respond.send(Err(panicked()));
                return;
            }
            request.hops += 1;
            let step = std::mem::replace(&mut request.step, Step::Done(Err(closing())));
            let next = match step {
                Step::Schema(job) => {
                    let side = &mut self.side;
                    let cancel = &request.cancel;
                    let ran = catch_unwind(AssertUnwindSafe(|| side.run(job, cancel, &mut events)));
                    ran.unwrap_or_else(|_| Step::Done(Err(panicked())))
                }
                other => other,
            };
            publish(&self.listeners, &mut events);
            match next {
                Step::Done(answer) => return request.respond.send(answer),
                Step::Schema(job) => request.step = Step::Schema(job),
                Step::Database(job) => {
                    request.step = Step::Database(job);
                    return self.forward(request);
                }
            }
        }
    }

    fn forward(&self, request: Request) {
        match self.to_database.try_send(request) {
            Ok(()) => {}
            Err(TrySendError::Full(request)) => request.respond.send(Err(Failure::new(
                FailureKind::Cancelled,
                "The database is busy. Try again.",
            ))),
            Err(TrySendError::Disconnected(request)) => request.respond.send(Err(closing())),
        }
    }
}

struct DatabaseThread {
    side: DatabaseSide,
    queue: Receiver<Request>,
    to_engine: SyncSender<ToEngine>,
    listeners: Listeners,
    running: Arc<Mutex<Option<Cancel>>>,
}

impl DatabaseThread {
    fn run(mut self) {
        while let Ok(mut request) = self.queue.recv() {
            *lock(&self.running) = Some(request.cancel.clone());
            let step = std::mem::replace(&mut request.step, Step::Done(Err(closing())));
            let next = match step {
                Step::Database(job) => self.job(job, &request.cancel),
                other => other,
            };
            *lock(&self.running) = None;
            match next {
                Step::Done(answer) => request.respond.send(answer),
                Step::Schema(job) => {
                    request.step = Step::Schema(job);
                    request.hops += 1;
                    if let Err(error) = self.to_engine.send(ToEngine::Request(request)) {
                        if let ToEngine::Request(request) = error.0 {
                            request.respond.send(Err(closing()));
                        }
                    }
                }
                Step::Database(_) => request.respond.send(Err(panicked())),
            }
        }
    }

    fn job(&mut self, job: DatabaseJob, cancel: &Cancel) -> Step {
        let mut events = Vec::new();
        let side = &mut self.side;
        let ran = catch_unwind(AssertUnwindSafe(|| side.run(job, cancel, &mut events)));
        let step = ran.unwrap_or_else(|_| {
            self.side.reset(&mut events);
            Step::Done(Err(panicked()))
        });
        publish(&self.listeners, &mut events);
        step
    }
}
