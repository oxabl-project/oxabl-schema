//! The reading of the runtime's output without a process, for the fuzz target.

use crate::child::{Event, split_lines};
use crate::frame::{self, Frame};
use crate::reply;
use crate::session::Reply;

/// The most frames of one reply, as a session takes them.
const FRAMES_MAX: usize = 100_000;

/// What the link made of an output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decoded {
    pub frames: usize,
    /// Protocol lines that did not parse.
    pub broken: usize,
    pub too_long: usize,
    /// Replies that ended with `OK`.
    pub replies: usize,
    pub rows: usize,
    pub hits: usize,
    pub text_bytes: usize,
}

/// Reads `output` as the standard output of the runtime, and turns each
/// reply into every kind of answer.
#[must_use]
pub fn decode_output(output: &[u8]) -> Decoded {
    let mut decoded = Decoded::default();
    let mut frames: Vec<Frame> = Vec::new();
    let finished = split_lines(
        output,
        |event| {
            match event {
                Event::Line(line) => match Frame::parse(&line) {
                    Some(found) => {
                        decoded.frames += 1;
                        take(&mut decoded, &mut frames, found);
                    }
                    None => decoded.broken += 1,
                },
                Event::TooLong => decoded.too_long += 1,
                Event::End => {}
            }
            true
        },
        |_| {},
    );
    assert!(finished, "every event is taken");
    assert!(decoded.rows <= decoded.frames && decoded.hits <= decoded.frames);
    decoded
}

fn take(decoded: &mut Decoded, frames: &mut Vec<Frame>, found: Frame) {
    match found.kind.as_str() {
        "OK" => {
            let reply = Reply {
                frames: std::mem::take(frames),
                end: found,
            };
            answer(decoded, &reply);
        }
        "REFUSED" | "ERROR" => frames.clear(),
        _ if frames.len() < FRAMES_MAX => frames.push(found),
        _ => frames.clear(),
    }
}

fn answer(decoded: &mut Decoded, reply: &Reply) {
    decoded.replies += 1;
    let facts = reply::facts(reply);
    assert!(facts.logical_name.len() <= frame::LINE_BYTES_MAX);
    let page = reply::rows(reply);
    assert!(
        page.rows
            .iter()
            .all(|row| row.values.len() <= reply.frames.len())
    );
    decoded.rows += page.rows.len();
    decoded.hits += reply::search(reply).hits.len();
    let measured = reply::measure(reply, 0);
    assert!(measured.tables.len() <= reply.frames.len());
    decoded.text_bytes += reply::text(reply).len();
}

/// Whether `text` comes back the same from a protocol line.
#[must_use]
pub fn line_round_trip(text: &str) -> bool {
    let line = frame::line("TEXT", &[text]);
    let Some(line) = line.strip_suffix(b"\n") else {
        return false;
    };
    line.len() > frame::LINE_BYTES_MAX
        || Frame::parse(line).is_some_and(|parsed| parsed.kind == "TEXT" && parsed.field(0) == text)
}
