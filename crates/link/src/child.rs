//! The runtime process, the thread that reads its output, and the end of both.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::explain::{self, Cause};
use crate::frame::{Frame, LINE_BYTES_MAX, PREFIX};
use crate::{Cancel, LinkError};

/// Lines of other output kept for an error text.
const NOISE_LINES_MAX: usize = 12;
const NOISE_LINE_BYTES_MAX: usize = 400;
/// Lines read and not yet taken.
const EVENTS_MAX: usize = 4_096;
/// Requests written and not yet taken by the runtime.
const WRITES_MAX: usize = 16;
/// How long a request waits between two looks at its cancel flag.
const POLL: Duration = Duration::from_millis(25);
/// How long the runtime has to quit before it is ended.
const QUIT_WAIT: Duration = Duration::from_secs(5);
/// How long an ended runtime has to finish what it prints on its error output.
const SETTLE_WAIT: Duration = Duration::from_millis(500);
/// How long a runtime that was asked to end has to log out and exit before it is killed.
const END_WAIT: Duration = Duration::from_secs(5);

pub(crate) enum Event {
    Line(Vec<u8>),
    TooLong,
    End,
}

type Noise = Arc<Mutex<VecDeque<String>>>;

/// The words to start and the secrets that no text may show.
pub struct Spawn<'a> {
    pub argv: &'a [String],
    pub environment: &'a [(String, String)],
    pub directory: &'a Path,
    pub secrets: &'a [String],
}

pub struct Child {
    process: std::process::Child,
    group: group::Group,
    stdin: Option<SyncSender<Vec<u8>>>,
    events: Receiver<Event>,
    noise: Noise,
    errors: Option<std::thread::JoinHandle<()>>,
    secrets: Vec<String>,
    ended: bool,
}

impl Child {
    pub fn spawn(spawn: &Spawn<'_>) -> Result<Child, LinkError> {
        let (program, arguments) = spawn
            .argv
            .split_first()
            .ok_or_else(|| LinkError::Start("The connection has no command.".into()))?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir(spawn.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in spawn.environment {
            command.env(name, value);
        }
        group::prepare(&mut command);
        let mut process = command.spawn().map_err(|error| {
            let text = explain::start_failure(spawn.argv, Cause::Spawn(error.kind()), &[]);
            LinkError::Start(redact(&text, spawn.secrets))
        })?;
        let group = group::adopt(&process);
        let noise: Noise = Arc::new(Mutex::new(VecDeque::new()));
        let (sender, events) = sync_channel(EVENTS_MAX);
        let stdout = process.stdout.take();
        let stderr = process.stderr.take();
        let stdin = process.stdin.take();
        if let Some(stdout) = stdout {
            let noise = Arc::clone(&noise);
            std::thread::spawn(move || read_lines(stdout, &sender, &noise));
        }
        let errors = stderr.map(|stderr| {
            let noise = Arc::clone(&noise);
            std::thread::spawn(move || read_noise(stderr, &noise))
        });
        let stdin = stdin.map(|stdin| {
            let (sender, lines) = sync_channel(WRITES_MAX);
            std::thread::spawn(move || write_lines(stdin, &lines));
            sender
        });
        Ok(Child {
            process,
            group,
            stdin,
            events,
            noise,
            errors,
            secrets: spawn.secrets.to_vec(),
            ended: false,
        })
    }

    pub fn send(&mut self, line: &[u8]) -> Result<(), LinkError> {
        let stdin = self
            .stdin
            .as_ref()
            .ok_or_else(|| LinkError::Lost("The runtime is closed.".into()))?;
        match stdin.try_send(line.to_vec()) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                Err(self.lost("OpenEdge does not read what the app sends"))
            }
            Err(TrySendError::Disconnected(_)) => Err(self.lost("OpenEdge ended")),
        }
    }

    /// The next frame, before `deadline`. A cancel ends the runtime.
    pub fn next(&mut self, deadline: Instant, cancel: &Cancel) -> Result<Frame, LinkError> {
        let frame = self.next_kept(deadline, cancel);
        if matches!(frame, Err(LinkError::Cancelled)) {
            self.end();
        }
        frame
    }

    /// The next frame, before `deadline`. A cancel leaves the runtime as it is.
    pub fn next_kept(&mut self, deadline: Instant, cancel: &Cancel) -> Result<Frame, LinkError> {
        loop {
            if cancel.is_cancelled() {
                return Err(LinkError::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                self.end();
                return Err(LinkError::Slow(
                    "The database took too long to answer. Try again.".into(),
                ));
            }
            match self.events.recv_timeout(POLL.min(deadline - now)) {
                Ok(Event::Line(line)) => {
                    return Frame::parse(&line)
                        .ok_or_else(|| self.lost("OpenEdge sent a broken line"));
                }
                Ok(Event::TooLong) => {
                    return Err(self.lost("OpenEdge sent a line that is too long"));
                }
                Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => {
                    return Err(self.lost("OpenEdge ended"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Ends the runtime and says why, with what it printed.
    pub fn lost(&mut self, why: &str) -> LinkError {
        self.settle();
        LinkError::Lost(self.explain(why))
    }

    pub fn explain(&self, why: &str) -> String {
        explain::with_details(&format!("{why}."), &self.noise())
    }

    /// What the runtime printed that is not the protocol, without secrets.
    pub fn noise(&self) -> Vec<String> {
        let noise = self.noise.lock().unwrap_or_else(PoisonError::into_inner);
        noise
            .iter()
            .map(|line| redact(line, &self.secrets))
            .collect()
    }

    /// Ends the runtime and waits a little for the rest of its error output.
    pub fn settle(&mut self) {
        self.end();
        let deadline = Instant::now() + SETTLE_WAIT;
        while let Some(errors) = &self.errors {
            if errors.is_finished() || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(POLL);
        }
        self.errors = None;
    }

    /// Asks the runtime to quit, waits a little, then ends it.
    pub fn quit(&mut self, line: &[u8]) {
        if self.ended {
            return;
        }
        if self.send(line).is_ok() {
            self.stdin = None;
            let deadline = Instant::now() + QUIT_WAIT;
            while Instant::now() < deadline {
                if matches!(self.process.try_wait(), Ok(Some(_)) | Err(_)) {
                    break;
                }
                std::thread::sleep(POLL);
            }
        }
        self.end();
    }

    /// Whether the runtime has ended.
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Asks the runtime to stop and gives it time to log out of the database,
    /// then ends what is left of it. A runtime that is killed in the middle of
    /// a read can take the whole database down with it.
    pub fn end(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        self.stdin = None;
        let wait = group::ask_to_end(&self.group);
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if matches!(self.process.try_wait(), Ok(Some(_)) | Err(_)) {
                break;
            }
            std::thread::sleep(POLL);
        }
        group::end(&self.group, &mut self.process);
        self.process.wait().ok();
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.end();
    }
}

pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut text = text.to_string();
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret.as_str(), "***");
    }
    text
}

fn keep(noise: &Noise, line: &[u8]) {
    let text = String::from_utf8_lossy(&line[..line.len().min(NOISE_LINE_BYTES_MAX)]);
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let mut noise = noise.lock().unwrap_or_else(PoisonError::into_inner);
    if noise.len() == NOISE_LINES_MAX {
        noise.pop_front();
    }
    noise.push_back(text.to_string());
}

fn read_lines(stdout: impl Read, events: &SyncSender<Event>, noise: &Noise) {
    let sent = split_lines(
        stdout,
        |event| events.send(event).is_ok(),
        |line| keep(noise, line),
    );
    if sent {
        events.send(Event::End).ok();
    }
}

/// Splits the output of the runtime into events: protocol lines, lines that
/// are too long, and other lines, which go to `noise`. Gives false when
/// `event` stops taking events.
pub(crate) fn split_lines(
    stdout: impl Read,
    mut event: impl FnMut(Event) -> bool,
    mut noise: impl FnMut(&[u8]),
) -> bool {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut overflow = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(chunk) => chunk,
        };
        let (take, ended) = match chunk.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at, true),
            None => (chunk.len(), false),
        };
        let room = (LINE_BYTES_MAX + 1).saturating_sub(line.len());
        line.extend_from_slice(&chunk[..take.min(room)]);
        overflow |= take > room;
        reader.consume(take + usize::from(ended));
        if ended {
            let full = std::mem::take(&mut line);
            let taken = if !full.starts_with(PREFIX) {
                noise(&full);
                true
            } else if overflow || full.len() > LINE_BYTES_MAX {
                event(Event::TooLong)
            } else {
                event(Event::Line(full))
            };
            if !taken {
                return false;
            }
            overflow = false;
        }
    }
    if !line.is_empty() && !line.starts_with(PREFIX) {
        noise(&line);
    }
    true
}

fn write_lines(mut stdin: ChildStdin, lines: &Receiver<Vec<u8>>) {
    for line in lines {
        if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

fn read_noise(stderr: impl Read, noise: &Noise) {
    let reader = BufReader::new(stderr.take(64 * 1024 * 1024));
    for line in reader.split(b'\n') {
        let Ok(line) = line else { return };
        keep(noise, &line);
    }
}

#[cfg(unix)]
mod group {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};
    use std::time::Duration;

    use super::END_WAIT;

    use rustix::process::{Pid, Signal, kill_process_group};

    /// The runtime leads a process group, and the end reaches every process of it.
    pub struct Group(u32);

    pub fn prepare(command: &mut Command) {
        command.process_group(0);
    }

    pub fn adopt(child: &Child) -> Group {
        Group(child.id())
    }

    /// Sends the runtime and its group the signal that makes OpenEdge log out and exit,
    /// and says how long to wait for that.
    pub fn ask_to_end(group: &Group) -> Duration {
        match i32::try_from(group.0).ok().and_then(Pid::from_raw) {
            Some(pid) => {
                kill_process_group(pid, Signal::TERM).ok();
                END_WAIT
            }
            None => Duration::ZERO,
        }
    }

    pub fn end(group: &Group, child: &mut Child) {
        if let Some(pid) = i32::try_from(group.0).ok().and_then(Pid::from_raw) {
            kill_process_group(pid, Signal::KILL).ok();
        }
        child.kill().ok();
    }
}

#[cfg(windows)]
mod group {
    use std::process::{Child, Command};
    use std::time::Duration;

    use oxabl_sys::job::JobObject;

    /// A job that ends every process of the runtime when it closes, also when the app dies.
    pub struct Group(Option<JobObject>);

    pub fn prepare(_command: &mut Command) {}

    pub fn adopt(child: &Child) -> Group {
        let job = JobObject::new_kill_on_close()
            .ok()
            .filter(|job| job.assign_process(child).is_ok());
        Group(job)
    }

    /// There is no signal that makes the runtime log out: it gets the end of its
    /// input, which it reads between two requests, and a moment before the job ends.
    pub fn ask_to_end(_group: &Group) -> Duration {
        Duration::from_secs(1)
    }

    pub fn end(group: &Group, child: &mut Child) {
        if let Some(job) = &group.0 {
            job.terminate(1).ok();
        }
        child.kill().ok();
    }
}
