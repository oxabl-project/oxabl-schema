use oxabl_schema_api::AppliedMigration;

use crate::codec::Bad;
use crate::disk::Disk;
use crate::format::{decode_draft, decode_layer, decode_text};
use crate::frame::{self, HEAD_BYTES, Head, Kind};
use crate::state::{HEADER_BYTES, Span, State};
use crate::{Limits, OnDamage, StoreError};

pub(crate) const MAGIC: [u8; 8] = *b"OXSCHEMA";
const FORMAT: u32 = 1;

/// Whether bytes are the start of a project file.
#[must_use]
pub fn is_project(start: &[u8]) -> bool {
    start.starts_with(&MAGIC)
}

pub(crate) fn header() -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&FORMAT.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    assert_eq!(bytes.len() as u64, HEADER_BYTES);
    bytes
}

pub(crate) fn damaged(at: u64) -> StoreError {
    StoreError::Damaged(format!("The project file is damaged at byte {at}."))
}

/// A whole record, or `None` when the bytes at `at` are not one.
pub(crate) fn read_record(
    disk: &mut dyn Disk,
    at: u64,
) -> Result<Option<(Head, Vec<u8>)>, StoreError> {
    let len = disk.size();
    if len.saturating_sub(at) < HEAD_BYTES as u64 {
        return Ok(None);
    }
    let mut head_bytes = [0; HEAD_BYTES];
    disk.read_at(at, &mut head_bytes)?;
    if frame::is_of_newer_app(&head_bytes) {
        return Err(StoreError::TooNew);
    }
    let Some(head) = frame::parse_head(&head_bytes) else {
        return Ok(None);
    };
    let payload_at = at + HEAD_BYTES as u64;
    if len - payload_at < head.payload_bytes as u64 {
        return Ok(None);
    }
    let mut payload = vec![0; head.payload_bytes];
    disk.read_at(payload_at, &mut payload)?;
    if !frame::payload_is_whole(&head_bytes, &payload) {
        return Ok(None);
    }
    Ok(Some((head, payload)))
}

/// Reads every record. The file ends at the first bytes that are not a whole
/// record that fits the ones before it: they and all after them are cut off,
/// after a copy of the file was put beside it. With [`OnDamage::Refuse`] nothing is cut, and the
/// open fails.
pub(crate) fn scan(
    disk: &mut dyn Disk,
    limits: &Limits,
    on_damage: OnDamage,
) -> Result<State, StoreError> {
    let mut state = read(disk, limits)?;
    if state.end < disk.size() {
        if on_damage == OnDamage::Refuse {
            return Err(refused(&state));
        }
        state.repaired = Some(set_aside(disk, &state)?);
        disk.truncate(state.end)?;
        disk.sync()?;
    }
    Ok(state)
}

/// Reads every record of a file that this program wrote just now: a bad one is damage.
pub(crate) fn scan_whole(disk: &mut dyn Disk, limits: &Limits) -> Result<State, StoreError> {
    let state = read(disk, limits)?;
    if state.end < disk.size() {
        return Err(damaged(state.end));
    }
    Ok(state)
}

/// The state of the whole records at the start of the file.
fn read(disk: &mut dyn Disk, limits: &Limits) -> Result<State, StoreError> {
    check_header(disk)?;
    let len = disk.size();
    let mut state = State {
        end: HEADER_BYTES,
        ..State::default()
    };
    while state.end < len {
        let at = state.end;
        let Some((head, payload)) = read_record(disk, at)? else {
            break;
        };
        let span = Span {
            at,
            len: (HEAD_BYTES + head.payload_bytes) as u64,
        };
        if apply(&mut state, head.kind, &payload, span, limits).is_err() {
            break;
        }
        state.end = at + span.len;
    }
    Ok(state)
}

fn whole_versions(state: &State) -> String {
    match state.head() {
        0 => "no version".to_string(),
        1 => "1 whole version".to_string(),
        count => format!("{count} whole versions"),
    }
}

fn refused(state: &State) -> StoreError {
    StoreError::Cut(format!(
        "The project file is damaged after byte {}, and it holds {} before that. This command left the file as it is. Open the project in the app, or use import, commit or serve on it, to repair it. They keep a copy of the damaged file.",
        state.end,
        whole_versions(state)
    ))
}

/// Keeps the file as it is before a cut, and says so.
fn set_aside(disk: &mut dyn Disk, state: &State) -> Result<String, StoreError> {
    let kept = whole_versions(state);
    Ok(match disk.set_aside(state.end)? {
        Some(path) => format!(
            "The project file was damaged. The app opened it with {kept} and kept the damaged file as {path}."
        ),
        None => format!("The project file was damaged. The app opened it with {kept}."),
    })
}

fn check_header(disk: &mut dyn Disk) -> Result<(), StoreError> {
    if disk.size() < HEADER_BYTES {
        return Err(StoreError::NotAProject);
    }
    let mut bytes = [0; 16];
    disk.read_at(0, &mut bytes)?;
    if bytes[..8] != MAGIC {
        return Err(StoreError::NotAProject);
    }
    let format = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if format > FORMAT {
        return Err(StoreError::TooNew);
    }
    if format == 0 {
        return Err(StoreError::NotAProject);
    }
    Ok(())
}

fn apply(
    state: &mut State,
    kind: Kind,
    payload: &[u8],
    span: Span,
    limits: &Limits,
) -> Result<(), Bad> {
    let subject = frame::subject(payload);
    match kind {
        Kind::Objects => state.add_blob(subject, span),
        Kind::Manifest => state.add_manifest(subject, span),
        Kind::Migration => state.add_migration(subject, span),
        Kind::Telemetry => {
            state.add_telemetry(span, limits);
            Ok(())
        }
        Kind::Layer => {
            let body = frame::body(payload, kind).ok_or(Bad)?;
            let (facts, delta) = decode_layer(&body)?;
            state.add_layer(facts, delta, span)
        }
        Kind::Draft => {
            let body = frame::body(payload, kind).ok_or(Bad)?;
            state.set_draft(decode_draft(&body)?, span)
        }
        Kind::Applied => {
            let body = frame::body(payload, kind).ok_or(Bad)?;
            let applied: AppliedMigration = serde_json::from_slice(&body).map_err(|_| Bad)?;
            state.add_applied(&applied.connection, span)
        }
        Kind::Tag => {
            let body = frame::body(payload, kind).ok_or(Bad)?;
            state.add_tag(subject, decode_text(&body)?, span)
        }
    }
}
