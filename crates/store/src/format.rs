use std::collections::BTreeMap;

use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::{Digest, OBJECTS_MAX, ObjectKey};

use crate::codec::{Bad, Reader, Writer};
use crate::frame::BODY_BYTES_MAX;

/// The most bytes of an author, a message, a path or a tag.
pub(crate) const TEXT_BYTES_MAX: usize = 64 * 1024;
const CODEPAGE_BYTES_MAX: usize = 256;
const KEY_BYTES_MIN: usize = 6;
const ENTRY_BYTES_MIN: usize = KEY_BYTES_MIN + 32 + 8;

/// Where the text of an object is: a record of objects and a place in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Loc {
    pub(crate) blob: u32,
    pub(crate) index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ref {
    pub(crate) digest: Digest,
    pub(crate) loc: Loc,
}

pub(crate) type Map = BTreeMap<ObjectKey, Ref>;

/// The objects that were added or changed over a base, and the keys that went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Delta {
    pub(crate) codepage: Option<String>,
    /// The digest of the whole image.
    pub(crate) digest: Digest,
    pub(crate) df_bytes: u64,
    pub(crate) entries: Vec<(ObjectKey, Ref)>,
    pub(crate) removed: Vec<ObjectKey>,
}

impl Delta {
    pub(crate) fn apply(&self, map: &mut Map) {
        for (key, reference) in &self.entries {
            map.insert(key.clone(), *reference);
        }
        for key in &self.removed {
            map.remove(key);
        }
    }

    /// How many objects a map holds after this delta, at most.
    pub(crate) fn count_over(&self, map: &Map) -> usize {
        let new = |(key, _): &&(ObjectKey, Ref)| !map.contains_key(key);
        let gone = self.removed.iter().filter(|key| map.contains_key(key));
        (map.len() + self.entries.iter().filter(new).count()).saturating_sub(gone.count())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) id: u32,
    /// 0 for none.
    pub(crate) parent: u32,
    pub(crate) created_ms: i64,
    pub(crate) author: String,
    pub(crate) message: String,
    pub(crate) origin: Origin,
    pub(crate) added: u32,
    pub(crate) changed: u32,
    pub(crate) removed: u32,
}

pub(crate) fn encode_layer(facts: &Facts, delta: &Delta) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.u32(facts.id);
    writer.u32(facts.parent);
    writer.i64(facts.created_ms);
    writer.str(&facts.author);
    writer.str(&facts.message);
    write_origin(&mut writer, &facts.origin);
    writer.u32(facts.added);
    writer.u32(facts.changed);
    writer.u32(facts.removed);
    write_delta(&mut writer, delta);
    writer.finish()
}

pub(crate) fn decode_layer(body: &[u8]) -> Result<(Facts, Delta), Bad> {
    let mut reader = Reader::new(body);
    let facts = Facts {
        id: reader.u32()?,
        parent: reader.u32()?,
        created_ms: reader.i64()?,
        author: reader.str(TEXT_BYTES_MAX)?.to_string(),
        message: reader.str(TEXT_BYTES_MAX)?.to_string(),
        origin: read_origin(&mut reader)?,
        added: reader.u32()?,
        changed: reader.u32()?,
        removed: reader.u32()?,
    };
    let delta = read_delta(&mut reader)?;
    reader.end()?;
    Ok((facts, delta))
}

pub(crate) fn encode_draft(draft: Option<(u32, &Delta)>) -> Vec<u8> {
    let mut writer = Writer::default();
    if let Some((base, delta)) = draft {
        writer.u8(1);
        writer.u32(base);
        write_delta(&mut writer, delta);
    } else {
        writer.u8(0);
    }
    writer.finish()
}

pub(crate) fn decode_draft(body: &[u8]) -> Result<Option<(u32, Delta)>, Bad> {
    let mut reader = Reader::new(body);
    let draft = match reader.u8()? {
        0 => None,
        1 => Some((reader.u32()?, read_delta(&mut reader)?)),
        _ => return Err(Bad),
    };
    reader.end()?;
    Ok(draft)
}

pub(crate) fn encode_map(map: &Map) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.len(map.len());
    for (key, reference) in map {
        write_entry(&mut writer, key, reference);
    }
    writer.finish()
}

pub(crate) fn decode_map(body: &[u8]) -> Result<Map, Bad> {
    let mut reader = Reader::new(body);
    let count = reader.count(ENTRY_BYTES_MIN, OBJECTS_MAX)?;
    let mut map = Map::new();
    for _ in 0..count {
        let (key, reference) = read_entry(&mut reader)?;
        if map.insert(key, reference).is_some() {
            return Err(Bad);
        }
    }
    reader.end()?;
    Ok(map)
}

pub(crate) fn encode_texts<'t>(texts: impl ExactSizeIterator<Item = &'t str>) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.len(texts.len());
    for text in texts {
        writer.str(text);
    }
    writer.finish()
}

pub(crate) fn decode_texts(body: &[u8]) -> Result<Vec<&str>, Bad> {
    let mut reader = Reader::new(body);
    let count = reader.count(4, OBJECTS_MAX)?;
    let mut texts = Vec::with_capacity(count);
    for _ in 0..count {
        texts.push(reader.str(BODY_BYTES_MAX)?);
    }
    reader.end()?;
    Ok(texts)
}

pub(crate) fn encode_text(text: &str) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.str(text);
    writer.finish()
}

pub(crate) fn decode_text(body: &[u8]) -> Result<&str, Bad> {
    let mut reader = Reader::new(body);
    let text = reader.str(TEXT_BYTES_MAX)?;
    reader.end()?;
    Ok(text)
}

fn write_delta(writer: &mut Writer, delta: &Delta) {
    match &delta.codepage {
        Some(codepage) => {
            writer.u8(1);
            writer.str(codepage);
        }
        None => writer.u8(0),
    }
    writer.digest(&delta.digest);
    writer.u64(delta.df_bytes);
    writer.len(delta.entries.len());
    for (key, reference) in &delta.entries {
        write_entry(writer, key, reference);
    }
    writer.len(delta.removed.len());
    for key in &delta.removed {
        writer.key(key);
    }
}

fn read_delta(reader: &mut Reader<'_>) -> Result<Delta, Bad> {
    let codepage = match reader.u8()? {
        0 => None,
        1 => Some(reader.str(CODEPAGE_BYTES_MAX)?.to_string()),
        _ => return Err(Bad),
    };
    let digest = reader.digest()?;
    let df_bytes = reader.u64()?;
    let count = reader.count(ENTRY_BYTES_MIN, OBJECTS_MAX)?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        entries.push(read_entry(reader)?);
    }
    let count = reader.count(KEY_BYTES_MIN, OBJECTS_MAX)?;
    let mut removed = Vec::with_capacity(count);
    for _ in 0..count {
        removed.push(reader.key()?);
    }
    Ok(Delta {
        codepage,
        digest,
        df_bytes,
        entries,
        removed,
    })
}

fn write_entry(writer: &mut Writer, key: &ObjectKey, reference: &Ref) {
    writer.key(key);
    writer.digest(&reference.digest);
    writer.u32(reference.loc.blob);
    writer.u32(reference.loc.index);
}

fn read_entry(reader: &mut Reader<'_>) -> Result<(ObjectKey, Ref), Bad> {
    let key = reader.key()?;
    let digest = reader.digest()?;
    let loc = Loc {
        blob: reader.u32()?,
        index: reader.u32()?,
    };
    Ok((key, Ref { digest, loc }))
}

fn write_origin(writer: &mut Writer, origin: &Origin) {
    match origin {
        Origin::File(path) => {
            writer.u8(0);
            writer.str(path);
        }
        Origin::Database(name) => {
            writer.u8(1);
            writer.str(name);
        }
        Origin::Edit => writer.u8(2),
        Origin::Restore(version) => {
            writer.u8(3);
            writer.u32(version.0);
        }
    }
}

fn read_origin(reader: &mut Reader<'_>) -> Result<Origin, Bad> {
    Ok(match reader.u8()? {
        0 => Origin::File(reader.str(TEXT_BYTES_MAX)?.to_string()),
        1 => Origin::Database(reader.str(TEXT_BYTES_MAX)?.to_string()),
        2 => Origin::Edit,
        3 => Origin::Restore(VersionId(reader.u32()?)),
        _ => return Err(Bad),
    })
}

pub(crate) fn origin_bytes(origin: &Origin) -> usize {
    match origin {
        Origin::File(text) | Origin::Database(text) => text.len(),
        Origin::Edit | Origin::Restore(_) => 0,
    }
}

pub(crate) fn codepage_fits(codepage: Option<&str>) -> bool {
    codepage.is_none_or(|codepage| codepage.len() <= CODEPAGE_BYTES_MAX)
}
