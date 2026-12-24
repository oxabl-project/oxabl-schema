//! The versions where one object changed.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use oxabl_schema_api::VersionId;
use oxabl_schema_image::{Digest, Object, ObjectKey};

use crate::file::FileStore;
use crate::format::Ref;
use crate::{Store, StoreError, Touches};

/// The versions where `key` changed, from whole images.
pub(crate) fn by_images<S: Store + ?Sized>(
    store: &mut S,
    key: &ObjectKey,
    at: VersionId,
    limit: usize,
) -> Result<Touches, StoreError> {
    let mut out = Vec::new();
    let mut newer = store.image(at)?.object(key).cloned();
    let mut version = at.0;
    while version > 0 && out.len() < limit {
        let older = match version - 1 {
            0 => None,
            id => store.image(VersionId(id))?.object(key).cloned(),
        };
        let digest = |object: &Option<Arc<Object>>| object.as_ref().map(|o| *o.digest());
        if digest(&older) != digest(&newer) {
            out.push((VersionId(version), newer));
        }
        newer = older;
        version -= 1;
    }
    Ok(out)
}

impl FileStore {
    /// The versions where `key` changed, from the layers in memory. Only the
    /// objects that it returns are read from the file.
    pub(crate) fn history_of(
        &mut self,
        key: &ObjectKey,
        at: VersionId,
        limit: usize,
    ) -> Result<Touches, StoreError> {
        self.known(at)?;
        let mut touches: Vec<(u32, Option<Ref>)> = Vec::new();
        let mut version = at.0;
        while version > 0 && touches.len() < limit {
            if let Some(layer) = self.state.version(version) {
                let entry = (layer.delta.entries.iter()).find(|(k, _)| k == key);
                if let Some((_, reference)) = entry {
                    touches.push((version, Some(*reference)));
                } else if layer.delta.removed.contains(key) {
                    touches.push((version, None));
                }
            }
            version -= 1;
        }
        let mut wanted: BTreeMap<u32, Vec<(u32, &ObjectKey, Digest)>> = BTreeMap::new();
        for reference in touches.iter().filter_map(|(_, r)| r.as_ref()) {
            let list = wanted.entry(reference.loc.blob).or_default();
            list.push((reference.loc.index, key, reference.digest));
        }
        let mut found: HashMap<Digest, Arc<Object>> = HashMap::new();
        for (blob, objects) in wanted {
            self.read_objects(blob, &objects, &mut found)?;
        }
        let out = touches
            .into_iter()
            .map(|(version, reference)| {
                let object = reference.and_then(|r| found.get(&r.digest).cloned());
                (VersionId(version), object)
            })
            .collect();
        self.remember(found.into_values());
        Ok(out)
    }
}
