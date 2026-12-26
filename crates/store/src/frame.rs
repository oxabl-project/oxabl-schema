use std::io::Read;

use zstd::stream::raw::CParameter;

use crate::StoreError;

pub(crate) const HEAD_BYTES: usize = 25;
pub(crate) const BODY_BYTES_MAX: usize = 64 * 1024 * 1024;
const PAYLOAD_BYTES_MAX: usize = BODY_BYTES_MAX + BODY_BYTES_MAX / 64 + 4096;
const LEVEL: i32 = 3;
const RATIO_SLACK_BYTES: usize = 64 * 1024;
/// How much more a body of keys and digests may hold than its payload.
const INDEX_RATIO: usize = 32;
/// How much more a body of text may hold than its payload.
const TEXT_RATIO: usize = 1024;
const WINDOW_LOG: u32 = 21;
const WINDOW_LOG_MAX: u32 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Objects,
    Layer,
    Manifest,
    Draft,
    Tag,
    Migration,
    Telemetry,
    Applied,
}

const KINDS: [Kind; 8] = [
    Kind::Objects,
    Kind::Layer,
    Kind::Manifest,
    Kind::Draft,
    Kind::Tag,
    Kind::Migration,
    Kind::Telemetry,
    Kind::Applied,
];

impl Kind {
    fn code(self) -> u8 {
        let Some(at) = KINDS.iter().position(|kind| *kind == self) else {
            panic!("every kind is in KINDS")
        };
        u8::try_from(at + 1).unwrap_or(u8::MAX)
    }

    /// How much larger than its payload the body of this kind may be.
    pub(crate) fn ratio(self) -> usize {
        match self {
            Kind::Layer | Kind::Manifest | Kind::Draft | Kind::Tag => INDEX_RATIO,
            Kind::Objects | Kind::Migration | Kind::Telemetry | Kind::Applied => TEXT_RATIO,
        }
    }

    fn of(code: u8) -> Option<Kind> {
        KINDS.get(usize::from(code).checked_sub(1)?).copied()
    }
}

/// The checked head of a record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    pub(crate) payload_bytes: usize,
}

/// A record: length, kind, checks of the head and of the whole, then a subject
/// and the compressed body.
pub(crate) fn encode(kind: Kind, subject: u32, body: &[u8]) -> Result<Vec<u8>, StoreError> {
    if body.len() > BODY_BYTES_MAX {
        return Err(StoreError::Limit("record"));
    }
    let compressed = compress(body)?;
    let payload_bytes = compressed.len() + 4;
    if body.len() > body_bytes_max(payload_bytes, kind) {
        return Err(StoreError::Limit("record"));
    }
    assert!(payload_bytes <= PAYLOAD_BYTES_MAX);
    let Ok(length) = u32::try_from(payload_bytes) else {
        panic!("a payload fits in u32")
    };
    let mut record = Vec::with_capacity(HEAD_BYTES + payload_bytes);
    record.extend_from_slice(&length.to_le_bytes());
    record.push(kind.code());
    let head_check = head_check(&record);
    record.extend_from_slice(&head_check);
    let mut payload = Vec::with_capacity(payload_bytes);
    payload.extend_from_slice(&subject.to_le_bytes());
    payload.extend_from_slice(&compressed);
    let check = payload_check(&record[..5], &payload);
    record.extend_from_slice(&check);
    record.extend_from_slice(&payload);
    assert_eq!(record.len(), HEAD_BYTES + payload_bytes);
    Ok(record)
}

pub(crate) fn parse_head(head: &[u8; HEAD_BYTES]) -> Option<Head> {
    if head[5..9] != head_check(&head[..5]) {
        return None;
    }
    let length = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let payload_bytes = usize::try_from(length).ok()?;
    if !(4..=PAYLOAD_BYTES_MAX).contains(&payload_bytes) {
        return None;
    }
    let kind = Kind::of(head[4])?;
    Some(Head {
        kind,
        payload_bytes,
    })
}

/// Whether a whole head names a kind of record that this app does not know.
pub(crate) fn is_of_newer_app(head: &[u8; HEAD_BYTES]) -> bool {
    head[5..9] == head_check(&head[..5]) && Kind::of(head[4]).is_none()
}

pub(crate) fn payload_is_whole(head: &[u8; HEAD_BYTES], payload: &[u8]) -> bool {
    head[9..25] == payload_check(&head[..5], payload)
}

/// Whether bytes are one record, and a whole one.
pub(crate) fn record_is_whole(record: &[u8]) -> bool {
    let Some((head, payload)) = record.split_first_chunk::<HEAD_BYTES>() else {
        return false;
    };
    parse_head(head).is_some_and(|head| head.payload_bytes == payload.len())
        && payload_is_whole(head, payload)
}

pub(crate) fn subject(payload: &[u8]) -> u32 {
    assert!(payload.len() >= 4);
    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]])
}

/// The body of a whole payload, or `None` when it does not decompress in the limits.
///
/// A body may be only so much larger than its payload, so that a small file
/// cannot fill the memory.
pub(crate) fn body(payload: &[u8], kind: Kind) -> Option<Vec<u8>> {
    let mut decoder = zstd::stream::read::Decoder::with_buffer(payload.get(4..)?)
        .ok()?
        .single_frame();
    decoder.window_log_max(WINDOW_LOG_MAX).ok()?;
    let body_bytes_max = body_bytes_max(payload.len(), kind);
    let limit = u64::try_from(body_bytes_max + 1).ok()?;
    let mut body = Vec::new();
    decoder.take(limit).read_to_end(&mut body).ok()?;
    (body.len() <= body_bytes_max).then_some(body)
}

fn body_bytes_max(payload_bytes: usize, kind: Kind) -> usize {
    payload_bytes
        .saturating_mul(kind.ratio())
        .saturating_add(RATIO_SLACK_BYTES)
        .min(BODY_BYTES_MAX)
}

fn compress(body: &[u8]) -> Result<Vec<u8>, StoreError> {
    let failed = |error: std::io::Error| StoreError::Io(format!("Could not compress: {error}"));
    let mut compressor = zstd::bulk::Compressor::new(LEVEL).map_err(failed)?;
    compressor
        .set_parameter(CParameter::WindowLog(WINDOW_LOG))
        .map_err(failed)?;
    compressor.compress(body).map_err(failed)
}

fn head_check(head: &[u8]) -> [u8; 4] {
    let hash = blake3::hash(&head[..5]);
    let bytes = hash.as_bytes();
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

fn payload_check(head: &[u8], payload: &[u8]) -> [u8; 16] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(head);
    hasher.update(payload);
    let mut check = [0; 16];
    check.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    check
}
