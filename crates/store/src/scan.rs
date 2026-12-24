use oxabl_schema_api::AppliedMigration;

use crate::codec::Bad;
use crate::disk::Disk;
use crate::format::{decode_draft, decode_layer, decode_text};
use crate::frame::{self, HEAD_BYTES, Head, Kind};
use crate::state::{HEADER_BYTES, Span, State};
use crate::{Limits, StoreError};

const MAGIC: [u8; 8] = *b"OXSCHEMA";
const FORMAT: u32 = 1;
const SEARCH_CHUNK_BYTES: usize = 1024 * 1024;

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

/// Reads every record. A tail that a crash tore is cut off.
pub(crate) fn scan(disk: &mut dyn Disk, limits: &Limits) -> Result<State, StoreError> {
    check_header(disk)?;
    let len = disk.size();
    let mut state = State::default();
    let mut at = HEADER_BYTES;
    while at < len {
        let Some((head, payload)) = read_record(disk, at)? else {
            if whole_record_after(disk, at)? {
                return Err(damaged(at));
            }
            disk.truncate(at)?;
            disk.sync()?;
            break;
        };
        let span = Span {
            at,
            len: (HEAD_BYTES + head.payload_bytes) as u64,
        };
        apply(&mut state, head.kind, &payload, span, limits).map_err(|Bad| damaged(at))?;
        at += span.len;
    }
    state.end = at;
    Ok(state)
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

/// Whether a whole record starts anywhere after `at`: then the bad record at
/// `at` is damage, not the torn end of a write.
fn whole_record_after(disk: &mut dyn Disk, at: u64) -> Result<bool, StoreError> {
    let len = disk.size();
    let mut start = at + 1;
    let mut chunk = Vec::new();
    while start + HEAD_BYTES as u64 <= len {
        let chunk_bytes = (len - start).min((SEARCH_CHUNK_BYTES + HEAD_BYTES) as u64);
        chunk.resize(usize::try_from(chunk_bytes).unwrap_or(0), 0);
        disk.read_at(start, &mut chunk)?;
        for (offset, window) in chunk.windows(HEAD_BYTES).enumerate() {
            let mut head = [0; HEAD_BYTES];
            head.copy_from_slice(window);
            if frame::parse_head(&head).is_some()
                && read_record(disk, start + offset as u64)?.is_some()
            {
                return Ok(true);
            }
        }
        start += (chunk.len() + 1 - HEAD_BYTES) as u64;
    }
    Ok(false)
}
