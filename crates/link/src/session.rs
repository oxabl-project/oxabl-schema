//! One runtime that speaks the protocol: its start, its requests and its end.

use std::time::{Duration, Instant};

use oxabl_schema_api::Access;

use crate::child::{Child, Spawn};
use crate::command::Launch;
use crate::explain::{self, Cause};
use crate::frame::{self, Frame};
use crate::secret;
use crate::{Cancel, LinkError};

/// How long the runtime has to start and connect.
pub const START_TIMEOUT: Duration = Duration::from_secs(90);
/// The most frames of one reply.
const FRAMES_MAX: usize = 4_000_000;
/// The longest text line that goes to the runtime, in bytes; a longer line
/// goes in parts.
const PART_BYTES_MAX: usize = 8 * 1024;

/// The frames of a reply and its last line, `OK`.
pub struct Reply {
    pub frames: Vec<Frame>,
    pub end: Frame,
}

pub struct Session {
    child: Child,
}

/// A random token, so that a reply comes from this program.
#[must_use]
pub fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

impl Session {
    pub fn start(
        launch: &Launch,
        token: &str,
        access: Access,
        wait: Duration,
        cancel: &Cancel,
    ) -> Result<Session, LinkError> {
        let (argv, parameters) = secret::hide(&launch.argv, &launch.directory, token)?;
        let child = Child::spawn(&Spawn {
            argv: &argv,
            environment: &launch.environment,
            directory: &launch.directory,
            secrets: &launch.secrets,
        })?;
        let mut session = Session { child };
        let deadline = Instant::now() + wait;
        let sent = match &launch.program_input {
            Some(text) => session.child.send(text.as_bytes()),
            None => Ok(()),
        };
        let started = sent.and_then(|()| session.greet(token, access, deadline, cancel));
        drop(parameters);
        let cause = match started {
            Ok(()) => return Ok(session),
            Err(LinkError::Lost(_)) => Cause::Ended,
            Err(LinkError::Slow(_)) => Cause::Silent(wait),
            Err(error) => return Err(error),
        };
        session.child.settle();
        let noise = session.child.noise();
        Err(LinkError::Start(explain::start_failure(
            &launch.argv,
            cause,
            &noise,
        )))
    }

    fn greet(
        &mut self,
        token: &str,
        access: Access,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<(), LinkError> {
        let ready = self.child.next(deadline, cancel)?;
        if ready.kind != "READY" {
            return Err(self
                .child
                .lost("OpenEdge did not start the program of the app"));
        }
        let access = match access {
            Access::ReadOnly => "read_only",
            Access::Develop => "develop",
        };
        self.child.send(&frame::line("HELLO", &[token, access]))?;
        let hello = self.child.next(deadline, cancel)?;
        if hello.kind != "HELLO" || hello.field(0) != "1" || hello.field(1) != token {
            return Err(self.child.lost("OpenEdge answered with another program"));
        }
        Ok(())
    }

    /// Whether the runtime has ended.
    pub fn is_ended(&self) -> bool {
        self.child.is_ended()
    }

    /// Sends a request and reads its reply up to `OK`. The request fails
    /// when no line comes for `timeout`. After a cancel the runtime gets `grace` to
    /// finish the reply, which is dropped, and goes on; with no grace, or when the grace
    /// is over, it is ended.
    pub fn request(
        &mut self,
        lines: &[Vec<u8>],
        (timeout, grace): (Duration, Duration),
        bytes_max: usize,
        cancel: &Cancel,
    ) -> Result<Reply, LinkError> {
        let mut deadline = Instant::now() + timeout;
        if cancel.is_cancelled() {
            return Err(LinkError::Cancelled);
        }
        self.child.send(&lines.concat())?;
        let mut frames = Vec::new();
        let mut bytes = 0usize;
        let mut dropped = None;
        let never = Cancel::default();
        loop {
            let frame = match dropped {
                None => self.child.next_kept(deadline, cancel),
                Some(until) => self.child.next_kept(until, &never),
            };
            let frame = match frame {
                Err(LinkError::Cancelled) if !grace.is_zero() => {
                    dropped = Some(Instant::now() + grace);
                    continue;
                }
                Err(LinkError::Cancelled) => {
                    self.child.end();
                    return Err(LinkError::Cancelled);
                }
                Err(LinkError::Slow(_)) if dropped.is_some() => return Err(LinkError::Cancelled),
                other => other?,
            };
            if dropped.is_none() {
                deadline = Instant::now() + timeout;
            }
            match frame.kind.as_str() {
                "OK" if dropped.is_some() => return Err(LinkError::Cancelled),
                "OK" => return Ok(Reply { frames, end: frame }),
                "REFUSED" => return Err(LinkError::Refused(frame.field(0).to_string())),
                "ERROR" => {
                    let why = format!("The program of the app failed: {}", frame.field(0));
                    return Err(self.child.lost(&why));
                }
                _ => {}
            }
            let texts = frame.fields.iter().chain([&frame.kind]);
            bytes += texts.map(String::len).sum::<usize>();
            if bytes > bytes_max || frames.len() == FRAMES_MAX {
                return Err(self.child.lost("The answer of the database is too large"));
            }
            frames.push(frame);
        }
    }

    pub fn quit(&mut self) {
        self.child.quit(&frame::line("QUIT", &[]));
    }

    /// Quits and keeps the scratch database for the next runtime.
    pub fn quit_keeping(&mut self) {
        self.child.quit(&frame::line("QUIT", &["keep"]));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.quit();
    }
}

/// The lines of a text request: its kind, then the text in `TEXT` and
/// `PART` lines, then `END`.
#[must_use]
pub fn text_request(kind: &str, text: &str) -> Vec<Vec<u8>> {
    let mut lines = vec![frame::line(kind, &[])];
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut rest = line;
        while rest.len() > PART_BYTES_MAX {
            let mut cut = PART_BYTES_MAX;
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            lines.push(frame::line("PART", &[&rest[..cut]]));
            rest = &rest[cut..];
        }
        lines.push(frame::line("TEXT", &[rest]));
    }
    lines.push(frame::line("END", &[]));
    lines
}
