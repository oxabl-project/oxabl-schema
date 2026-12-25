use std::collections::BTreeMap;

use oxabl_schema_api::{
    AppliedMigration, MigrationScript, RenameHint, StoreStats, Telemetry, VersionId, VersionInfo,
};
use oxabl_schema_image::{Image, ObjectKey};

use crate::file::FileStore;
use crate::format::{self, Facts, TEXT_BYTES_MAX};
use crate::frame::{self, Kind};
use crate::scan::damaged;
use crate::state::{APPLIED_MAX, TAGS_MAX, VERSIONS_MAX};
use crate::{NewVersion, Store, StoreError, StoredMigration, Touches};

/// A flat list of every object every this many versions.
const MANIFEST_EVERY: u32 = 16;
const TAG_BYTES_MAX: usize = 256;

impl Store for FileStore {
    fn versions(&self) -> Vec<VersionInfo> {
        let mut tags: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for (name, (id, _)) in &self.state.tags {
            tags.entry(*id).or_default().push(name.clone());
        }
        (1..=self.state.head())
            .filter_map(|id| {
                let mut info = self.info(id)?;
                info.tags = tags.remove(&id).unwrap_or_default();
                Some(info)
            })
            .collect()
    }

    fn head(&self) -> Option<VersionId> {
        let head = self.state.head();
        (head != 0).then_some(VersionId(head))
    }

    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        self.known(version)?;
        let map = self.map_of(version.0)?;
        let Some(delta) = self.state.version(version.0).map(|v| v.delta.clone()) else {
            return Err(StoreError::NoVersion(version));
        };
        self.build(&map, &delta)
    }

    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        self.usable()?;
        check_version(version)?;
        if let Some(tag) = &version.tag {
            self.check_tag(tag)?;
        }
        if self.state.versions.len() >= VERSIONS_MAX {
            return Err(StoreError::Limit("versions"));
        }
        let head = self.state.head();
        let id = head + 1;
        let plan = self.plan(&self.state.head_map, image)?;
        let facts = Facts {
            id,
            parent: head,
            created_ms: version.created_ms,
            author: version.author.clone(),
            message: version.message.clone(),
            origin: version.origin.clone(),
            added: plan.added,
            changed: plan.changed,
            removed: u32::try_from(plan.removed.len()).unwrap_or(u32::MAX),
        };
        let delta = plan.delta(image);
        let mut records = self.plan_records(&plan)?;
        let layer = format::encode_layer(&facts, &delta);
        records.push(frame::encode(Kind::Layer, id, &layer)?);
        let manifest = id.is_multiple_of(MANIFEST_EVERY).then(|| {
            let mut map = self.state.head_map.clone();
            delta.apply(&mut map);
            map
        });
        if let Some(map) = &manifest {
            records.push(frame::encode(Kind::Manifest, id, &format::encode_map(map))?);
        }
        if let Some(tag) = &version.tag {
            records.push(frame::encode(Kind::Tag, id, &format::encode_text(tag))?);
        }
        let spans = self.write(&records)?;
        self.add_blobs(&plan, &spans);
        let mut rest = spans[plan.blobs.len()..].iter().copied();
        let mut next = || {
            let Some(span) = rest.next() else {
                panic!("every record has a span")
            };
            span
        };
        let added = self.state.add_layer(facts, delta, next());
        assert!(added.is_ok(), "a new layer follows the head");
        if manifest.is_some() {
            let added = self.state.add_manifest(id, next());
            assert!(added.is_ok(), "a new manifest is of the head");
        }
        if let Some(tag) = &version.tag {
            let added = self.state.add_tag(id, tag, next());
            assert!(added.is_ok(), "the tag was checked");
        }
        Ok(VersionId(id))
    }

    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        self.usable()?;
        self.known(version)?;
        self.check_tag(tag)?;
        if self
            .state
            .tags
            .get(tag)
            .is_some_and(|(id, _)| *id == version.0)
        {
            return Ok(());
        }
        let record = frame::encode(Kind::Tag, version.0, &format::encode_text(tag))?;
        let spans = self.write(&[record])?;
        let added = self.state.add_tag(version.0, tag, spans[0]);
        assert!(added.is_ok(), "the version is there");
        self.compact_if_due();
        Ok(())
    }

    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        let Some(draft) = self.state.draft.clone() else {
            return Ok(None);
        };
        let mut map = self.map_of(draft.base)?;
        draft.delta.apply(&mut map);
        self.build(&map, &draft.delta).map(Some)
    }

    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        self.usable()?;
        let draft = draft.filter(|image| !self.is_head(image));
        let same = match (draft, &self.state.draft) {
            (None, None) => true,
            (Some(image), Some(saved)) => {
                saved.delta.digest == image.digest()
                    && saved.delta.codepage.as_deref() == image.codepage()
            }
            _ => false,
        };
        if same {
            return Ok(());
        }
        let Some(image) = draft else {
            let record = frame::encode(Kind::Draft, 0, &format::encode_draft(None))?;
            let spans = self.write(&[record])?;
            let cleared = self.state.set_draft(None, spans[0]);
            assert!(cleared.is_ok());
            self.compact_if_due();
            return Ok(());
        };
        let base = self.state.head();
        let plan = self.plan(&self.state.head_map, image)?;
        let delta = plan.delta(image);
        let mut records = self.plan_records(&plan)?;
        let body = format::encode_draft(Some((base, &delta)));
        records.push(frame::encode(Kind::Draft, 0, &body)?);
        let spans = self.write(&records)?;
        self.add_blobs(&plan, &spans);
        let Some(span) = spans.last() else {
            panic!("the draft has a record")
        };
        let saved = self.state.set_draft(Some((base, delta)), *span);
        assert!(saved.is_ok(), "a new draft is over the head");
        self.compact_if_due();
        Ok(())
    }

    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError> {
        self.known(version)?;
        let Some(span) = self.state.migrations.get(&version.0).copied() else {
            return Ok(None);
        };
        let body = self.read_body(span, Kind::Migration)?;
        let (renames, scripts): (Vec<RenameHint>, Vec<MigrationScript>) =
            serde_json::from_slice(&body).map_err(|_| damaged(span.at))?;
        Ok(Some(StoredMigration { renames, scripts }))
    }

    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &StoredMigration,
    ) -> Result<(), StoreError> {
        self.usable()?;
        self.known(version)?;
        let body = serde_json::to_vec(&(&migration.renames, &migration.scripts))
            .map_err(|error| StoreError::Io(format!("Could not keep the migration: {error}.")))?;
        let record = frame::encode(Kind::Migration, version.0, &body)?;
        let spans = self.write(&[record])?;
        let added = self.state.add_migration(version.0, spans[0]);
        assert!(added.is_ok(), "the version is there");
        self.compact_if_due();
        Ok(())
    }

    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError> {
        self.usable()?;
        let body = serde_json::to_vec(telemetry)
            .map_err(|error| StoreError::Io(format!("Could not keep the measurement: {error}.")))?;
        let record = frame::encode(Kind::Telemetry, 0, &body)?;
        let spans = self.write(&[record])?;
        self.state.add_telemetry(spans[0], &self.limits);
        self.compact_if_due();
        Ok(())
    }

    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError> {
        let count = usize::try_from(limit)
            .unwrap_or(usize::MAX)
            .min(self.state.telemetry.len());
        let skip = self.state.telemetry.len() - count;
        let spans: Vec<_> = self.state.telemetry.iter().skip(skip).copied().collect();
        spans
            .into_iter()
            .map(|span| self.decode_telemetry(span))
            .collect()
    }

    fn stats(&self) -> StoreStats {
        FileStore::stats(self)
    }

    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError> {
        self.usable()?;
        let known = self.state.applied.contains_key(&applied.connection);
        if applied.connection.is_empty() || applied.connection.len() > TEXT_BYTES_MAX {
            return Err(StoreError::Limit("connection name"));
        }
        if !known && self.state.applied.len() >= APPLIED_MAX {
            return Err(StoreError::Limit("connections"));
        }
        let body = serde_json::to_vec(applied)
            .map_err(|error| StoreError::Io(format!("Could not keep the record: {error}.")))?;
        let record = frame::encode(Kind::Applied, 0, &body)?;
        let spans = self.write(&[record])?;
        let added = self.state.add_applied(&applied.connection, spans[0]);
        assert!(added.is_ok(), "the connection was checked");
        self.compact_if_due();
        Ok(())
    }

    fn object_history(
        &mut self,
        key: &ObjectKey,
        at: VersionId,
        limit: usize,
    ) -> Result<Touches, StoreError> {
        self.history_of(key, at, limit)
    }

    fn repaired(&self) -> Option<String> {
        self.state.set_aside.clone()
    }

    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError> {
        let spans: Vec<_> = self.state.applied.values().copied().collect();
        spans
            .into_iter()
            .map(|span| {
                let body = self.read_body(span, Kind::Applied)?;
                serde_json::from_slice(&body).map_err(|_| damaged(span.at))
            })
            .collect()
    }
}

impl FileStore {
    fn check_tag(&self, tag: &str) -> Result<(), StoreError> {
        if tag.is_empty() || tag.len() > TAG_BYTES_MAX {
            return Err(StoreError::Limit("tag"));
        }
        if !self.state.tags.contains_key(tag) && self.state.tags.len() >= TAGS_MAX {
            return Err(StoreError::Limit("tags"));
        }
        Ok(())
    }

    fn is_head(&self, image: &Image) -> bool {
        match self.state.versions.last() {
            Some(head) => {
                head.delta.digest == image.digest()
                    && head.delta.codepage.as_deref() == image.codepage()
            }
            None => image.is_empty() && image.codepage().is_none(),
        }
    }
}

fn check_version(version: &NewVersion) -> Result<(), StoreError> {
    if version.author.len() > TEXT_BYTES_MAX {
        return Err(StoreError::Limit("author"));
    }
    if version.message.len() > TEXT_BYTES_MAX {
        return Err(StoreError::Limit("message"));
    }
    if format::origin_bytes(&version.origin) > TEXT_BYTES_MAX {
        return Err(StoreError::Limit("origin"));
    }
    Ok(())
}
