use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use oxabl_schema_image::{Digest, OBJECTS_MAX};

use crate::Limits;
use crate::codec::Bad;
use crate::format::{Delta, Facts, Loc, Map};

pub(crate) const HEADER_BYTES: u64 = 16;
pub(crate) const VERSIONS_MAX: usize = 1_000_000;
pub(crate) const TAGS_MAX: usize = 100_000;
/// The most connections with a record of an applied migration.
pub(crate) const APPLIED_MAX: usize = 1_024;

/// The place of a whole record in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) at: u64,
    pub(crate) len: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Version {
    pub(crate) facts: Facts,
    pub(crate) delta: Delta,
    pub(crate) span: Span,
    pub(crate) layer_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Blob {
    pub(crate) span: Span,
    /// Whether a version uses it.
    pub(crate) pinned: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Draft {
    pub(crate) base: u32,
    pub(crate) delta: Delta,
    pub(crate) span: Span,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    pub(crate) loc: Loc,
    in_version: bool,
}

/// What the records of a file say, the newest record winning.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub(crate) versions: Vec<Version>,
    pub(crate) manifests: BTreeMap<u32, Span>,
    pub(crate) blobs: BTreeMap<u32, Blob>,
    pub(crate) index: HashMap<Digest, Known>,
    pub(crate) tags: BTreeMap<String, (u32, Span)>,
    pub(crate) migrations: BTreeMap<u32, Span>,
    /// The newest record of an applied migration, by connection.
    pub(crate) applied: BTreeMap<String, Span>,
    pub(crate) draft: Option<Draft>,
    pub(crate) telemetry: VecDeque<Span>,
    pub(crate) telemetry_bytes: u64,
    pub(crate) head_map: Map,
    pub(crate) end: u64,
    pub(crate) next_blob: u32,
    pub(crate) full_bytes: u64,
    pub(crate) version_objects: u32,
    /// What the open cut off and kept beside the file, for the person.
    pub(crate) set_aside: Option<String>,
}

impl State {
    pub(crate) fn head(&self) -> u32 {
        u32::try_from(self.versions.len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn version(&self, id: u32) -> Option<&Version> {
        self.versions.get(usize::try_from(id).ok()?.checked_sub(1)?)
    }

    pub(crate) fn add_blob(&mut self, id: u32, span: Span) -> Result<(), Bad> {
        let next = id.checked_add(1).ok_or(Bad)?;
        if self
            .blobs
            .insert(
                id,
                Blob {
                    span,
                    pinned: false,
                },
            )
            .is_some()
        {
            return Err(Bad);
        }
        self.next_blob = self.next_blob.max(next);
        Ok(())
    }

    pub(crate) fn add_layer(&mut self, facts: Facts, delta: Delta, span: Span) -> Result<(), Bad> {
        let head = self.head();
        let in_order = facts.id == head + 1 && facts.parent == head;
        if !in_order || self.versions.len() >= VERSIONS_MAX || !self.knows_blobs(&delta) {
            return Err(Bad);
        }
        delta.apply(&mut self.head_map);
        if self.head_map.len() > OBJECTS_MAX {
            return Err(Bad);
        }
        let mut layer_bytes = span.len;
        for (_, reference) in &delta.entries {
            let known = self.index.entry(reference.digest).or_insert(Known {
                loc: reference.loc,
                in_version: false,
            });
            if !known.in_version {
                known.in_version = true;
                self.version_objects += 1;
            }
            if let Some(blob) = self.blobs.get_mut(&reference.loc.blob) {
                if !blob.pinned {
                    blob.pinned = true;
                    layer_bytes += blob.span.len;
                }
            }
        }
        self.full_bytes = self.full_bytes.saturating_add(delta.df_bytes);
        self.draft = None;
        self.versions.push(Version {
            facts,
            delta,
            span,
            layer_bytes,
        });
        Ok(())
    }

    pub(crate) fn add_manifest(&mut self, id: u32, span: Span) -> Result<(), Bad> {
        if id == 0 || id > self.head() || self.manifests.insert(id, span).is_some() {
            return Err(Bad);
        }
        Ok(())
    }

    pub(crate) fn set_draft(&mut self, draft: Option<(u32, Delta)>, span: Span) -> Result<(), Bad> {
        let Some((base, delta)) = draft else {
            self.draft = None;
            return Ok(());
        };
        if base > self.head() || !self.knows_blobs(&delta) {
            return Err(Bad);
        }
        for (_, reference) in &delta.entries {
            self.index.entry(reference.digest).or_insert(Known {
                loc: reference.loc,
                in_version: false,
            });
        }
        self.draft = Some(Draft { base, delta, span });
        Ok(())
    }

    pub(crate) fn add_tag(&mut self, id: u32, name: &str, span: Span) -> Result<(), Bad> {
        let known = self.tags.contains_key(name);
        if id == 0 || id > self.head() || (!known && self.tags.len() >= TAGS_MAX) {
            return Err(Bad);
        }
        self.tags.insert(name.to_string(), (id, span));
        Ok(())
    }

    pub(crate) fn add_migration(&mut self, id: u32, span: Span) -> Result<(), Bad> {
        if id == 0 || id > self.head() {
            return Err(Bad);
        }
        self.migrations.insert(id, span);
        Ok(())
    }

    pub(crate) fn add_applied(&mut self, connection: &str, span: Span) -> Result<(), Bad> {
        let known = self.applied.contains_key(connection);
        if connection.is_empty() || (!known && self.applied.len() >= APPLIED_MAX) {
            return Err(Bad);
        }
        self.applied.insert(connection.to_string(), span);
        Ok(())
    }

    pub(crate) fn add_telemetry(&mut self, span: Span, limits: &Limits) {
        self.telemetry.push_back(span);
        self.telemetry_bytes += span.len;
        let samples = usize::try_from(limits.telemetry_samples).unwrap_or(usize::MAX);
        while self.telemetry.len() > 1
            && (self.telemetry.len() > samples || self.telemetry_bytes > limits.telemetry_bytes)
        {
            if let Some(oldest) = self.telemetry.pop_front() {
                self.telemetry_bytes -= oldest.len;
            }
        }
    }

    /// Every record that a compacted file keeps, in the order of the file.
    pub(crate) fn live_spans(&self) -> Vec<Span> {
        let draft_blobs: BTreeSet<u32> = self
            .draft
            .iter()
            .flat_map(|draft| draft.delta.entries.iter())
            .map(|(_, reference)| reference.loc.blob)
            .collect();
        let blobs = self
            .blobs
            .iter()
            .filter(|(id, blob)| blob.pinned || draft_blobs.contains(id))
            .map(|(_, blob)| blob.span);
        let mut spans: Vec<Span> = self
            .versions
            .iter()
            .map(|version| version.span)
            .chain(self.manifests.values().copied())
            .chain(blobs)
            .chain(self.draft.iter().map(|draft| draft.span))
            .chain(self.tags.values().map(|(_, span)| *span))
            .chain(self.migrations.values().copied())
            .chain(self.applied.values().copied())
            .chain(self.telemetry.iter().copied())
            .collect();
        spans.sort_by_key(|span| span.at);
        spans
    }

    pub(crate) fn garbage_bytes(&self) -> u64 {
        let live: u64 = self.live_spans().iter().map(|span| span.len).sum();
        self.end.saturating_sub(live + HEADER_BYTES)
    }

    fn knows_blobs(&self, delta: &Delta) -> bool {
        delta
            .entries
            .iter()
            .all(|(_, reference)| self.blobs.contains_key(&reference.loc.blob))
    }
}
