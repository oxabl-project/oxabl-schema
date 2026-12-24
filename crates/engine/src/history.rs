//! The versions where one table, sequence, field or index changed.

use std::collections::HashMap;
use std::sync::Arc;

use oxabl_schema_api::{
    ChangeKind, Failure, FailureKind, ObjectChange, ObjectHistory, ObjectKind, ObjectName,
    ObjectVersion, RenameHint, Reply, VersionId, VersionInfo,
};
use oxabl_schema_image::{Image, Object, ObjectKey};

use crate::schema::{Answer, SchemaSide, storage};

/// The most entries of one page.
pub const HISTORY_LIMIT_MAX: u32 = 100;
/// The most versions of the table that one page reads before it ends.
const TOUCHES_MAX: usize = 10_000;
/// The versions that one read of the store asks for.
const CHUNK: usize = 64;

/// Where the walk back through the versions is.
struct Walk {
    /// The table or sequence.
    top: ObjectName,
    /// The field or index, when the object is one.
    member: Option<ObjectName>,
    /// The newest version still to read.
    at: u32,
    done: bool,
}

/// A version of the table and the object as it was before that version.
struct Pair {
    version: VersionId,
    new: Option<Arc<Object>>,
    old: Option<Arc<Object>>,
    /// Whether an older version of the object is known.
    older_exists: bool,
}

fn key_of(top: &ObjectName) -> ObjectKey {
    match top.kind {
        ObjectKind::Sequence => ObjectKey::sequence(&top.name),
        _ => ObjectKey::table(&top.name),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn image(object: Option<&Arc<Object>>) -> Result<Image, Failure> {
    Image::from_objects(object.cloned(), None)
        .map_err(|error| Failure::new(FailureKind::Storage, error.to_string()))
}

fn walk_of(object: &ObjectName, at: u32) -> Result<Walk, Failure> {
    let (top, member) = match object.kind {
        ObjectKind::Table | ObjectKind::Sequence => (object.clone(), None),
        ObjectKind::Field | ObjectKind::Index => {
            let table = object.table.clone().ok_or_else(|| {
                Failure::new(FailureKind::Invalid, "A field or an index needs its table.")
            })?;
            let top = ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: table,
            };
            (top, Some(object.clone()))
        }
    };
    Ok(Walk {
        top,
        member,
        at,
        done: at == 0,
    })
}

impl SchemaSide {
    pub fn object_history(
        &mut self,
        object: &ObjectName,
        before: Option<VersionId>,
        limit: u32,
    ) -> Answer {
        let limit = usize::try_from(limit.clamp(1, HISTORY_LIMIT_MAX)).unwrap_or(1);
        let head = self.work()?.head.map_or(0, |v| v.0);
        let at = before.map_or(head, |b| b.0.saturating_sub(1).min(head));
        let infos: HashMap<VersionId, VersionInfo> = (self.work()?.store().versions())
            .into_iter()
            .map(|info| (info.id, info))
            .collect();
        let mut walk = walk_of(object, at)?;
        let mut entries = Vec::with_capacity(limit);
        let mut read = 0;
        while !walk.done && entries.len() < limit && read < TOUCHES_MAX {
            read += self.walk_chunk(&mut walk, &infos, limit, &mut entries)?;
        }
        let more = !walk.done && walk.at > 0;
        let next = more.then(|| VersionId(walk.at + 1));
        let next_object = more.then(|| walk.member.clone().unwrap_or_else(|| walk.top.clone()));
        Ok(Reply::ObjectHistory(ObjectHistory {
            entries,
            next,
            next_object,
        }))
    }

    /// Reads the next versions of the table and keeps those where the object
    /// changed. Returns how many versions it read.
    fn walk_chunk(
        &mut self,
        walk: &mut Walk,
        infos: &HashMap<VersionId, VersionInfo>,
        limit: usize,
        entries: &mut Vec<ObjectVersion>,
    ) -> Result<usize, Failure> {
        let key = key_of(&walk.top);
        let touches = (self.work()?.store())
            .object_history(&key, VersionId(walk.at), CHUNK + 1)
            .map_err(storage)?;
        if touches.is_empty() {
            walk.done = true;
            return Ok(0);
        }
        let read = touches.len().min(CHUNK);
        for at in 0..read {
            let (version, new) = &touches[at];
            let old = touches.get(at + 1).and_then(|(_, o)| o.clone());
            let older_exists = at + 1 < touches.len();
            walk.at = version.0.saturating_sub(1);
            let pair = Pair {
                version: *version,
                new: new.clone(),
                old,
                older_exists,
            };
            let found = self.step(walk, pair)?;
            if let Some(change) = found {
                let info = infos.get(version);
                entries.push(ObjectVersion {
                    version: *version,
                    created_ms: info.map_or(0, |i| i.created_ms),
                    author: info.map(|i| i.author.clone()).unwrap_or_default(),
                    message: info.map(|i| i.message.clone()).unwrap_or_default(),
                    change,
                });
            }
            if walk.done || entries.len() >= limit || !same(&key_name(&key), &walk.top.name) {
                return Ok(at + 1);
            }
        }
        walk.done = touches.len() <= CHUNK;
        Ok(read)
    }

    /// The change of the object in one version, and where the walk goes on.
    fn step(&mut self, walk: &mut Walk, pair: Pair) -> Result<Option<ObjectChange>, Failure> {
        let Pair {
            version,
            new,
            mut old,
            older_exists,
        } = pair;
        let renames = self.renames_of(version)?;
        let top_rename = renamed_from(&renames, &walk.top);
        if new.is_some()
            && !older_exists
            && let Some(old_name) = &top_rename
        {
            let old_top = ObjectName {
                name: old_name.clone(),
                ..walk.top.clone()
            };
            old = self.object_at(&key_of(&old_top), version.0.saturating_sub(1))?;
        }
        let changes =
            oxabl_schema_migrate::changes(&image(old.as_ref())?, &image(new.as_ref())?, &renames);
        let Some(top) = changes.objects.into_iter().next() else {
            return Ok(None);
        };
        if top.kind == Some(ChangeKind::Renamed) {
            if let Some(old_name) = top.old_name.clone() {
                walk.top.name = old_name;
                if let Some(member) = &mut walk.member {
                    member.table = Some(walk.top.name.clone());
                }
            }
        }
        let Some(member) = walk.member.clone() else {
            walk.done |= top.kind == Some(ChangeKind::Added);
            return Ok(Some(top));
        };
        Ok(follow_member(walk, &member, top))
    }

    fn renames_of(&mut self, version: VersionId) -> Result<Vec<RenameHint>, Failure> {
        let stored = self.work()?.store().migration(version).map_err(storage)?;
        Ok(stored.map(|s| s.renames).unwrap_or_default())
    }

    /// The object of `key` as version `at` has it.
    fn object_at(&mut self, key: &ObjectKey, at: u32) -> Result<Option<Arc<Object>>, Failure> {
        if at == 0 {
            return Ok(None);
        }
        let touches = (self.work()?.store())
            .object_history(key, VersionId(at), 1)
            .map_err(storage)?;
        Ok(touches.into_iter().next().and_then(|(_, object)| object))
    }
}

fn key_name(key: &ObjectKey) -> String {
    match key {
        ObjectKey::Sequence(name) | ObjectKey::Table(name) => name.clone(),
    }
}

/// The old name of `top` in a version whose saved migration renames it.
fn renamed_from(renames: &[RenameHint], top: &ObjectName) -> Option<String> {
    renames
        .iter()
        .find(|r| r.object.kind == top.kind && same(&r.new_name, &top.name))
        .map(|r| r.object.name.clone())
}

/// The change of a field or index in the change of its table.
fn follow_member(walk: &mut Walk, member: &ObjectName, top: ObjectChange) -> Option<ObjectChange> {
    if matches!(top.kind, Some(ChangeKind::Added | ChangeKind::Removed)) {
        walk.done |= top.kind == Some(ChangeKind::Added);
        return Some(ObjectChange {
            object: member.clone(),
            kind: top.kind,
            old_name: None,
            attributes: Vec::new(),
            members: Vec::new(),
            old_df: None,
            new_df: None,
        });
    }
    let found = (top.members.into_iter())
        .find(|m| m.object.kind == member.kind && same(&m.object.name, &member.name))?;
    match found.kind {
        Some(ChangeKind::Added) => walk.done = true,
        Some(ChangeKind::Renamed) => {
            if let (Some(old), Some(current)) = (&found.old_name, &mut walk.member) {
                current.name = old.clone();
            }
        }
        _ => {}
    }
    Some(found)
}
