use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;

use oxabl_common::FileId;
use oxabl_schema::{Schema, SchemaLoader, Sequence, Table};
use oxabl_schema_api::Finding;
use oxabl_schema_image::{Digest, Image, Object, ObjectKey};

const THREADS_MAX: usize = 16;
const PART_BYTES_MIN: usize = 512 * 1024;
/// The most parts of a model; past it a model is read again as a whole.
const PARTS_MAX: usize = 64;
const FILE: FileId = FileId::new(1);

/// Objects read together, with what the check found in each table.
struct Part {
    schema: Schema,
    keys: Vec<(ObjectKey, Digest)>,
    /// The findings of each table, by its name in lower case.
    found: HashMap<String, Vec<Finding>>,
}

/// A part, less the objects that changed since it was read.
#[derive(Clone)]
struct Use {
    part: Arc<Part>,
    stale: Arc<HashSet<ObjectKey>>,
}

/// The tables and sequences of an image, read in parts on several threads.
pub(crate) struct Model {
    parts: Vec<Use>,
    /// The objects that building this model read.
    read: usize,
}

/// What a worker runs on each table of its part.
pub(crate) type Check = dyn Fn(&Table, &mut Vec<Finding>) + Sync;

fn lower(name: &str) -> String {
    name.to_ascii_lowercase()
}

impl Model {
    /// The model of every object of the image.
    pub(crate) fn checked(image: &Image, check: &Check) -> Model {
        let objects: Vec<&Object> = image.objects().map(AsRef::as_ref).collect();
        Model {
            parts: read_parts(&objects, check),
            read: objects.len(),
        }
    }

    /// The model of `image`, reading again only the objects whose digest is
    /// not one that this model read.
    pub(crate) fn updated(&self, image: &Image, check: &Check) -> Model {
        let now: HashMap<&ObjectKey, &Digest> =
            image.objects().map(|o| (o.key(), o.digest())).collect();
        let mut covered: HashSet<&ObjectKey> = HashSet::with_capacity(now.len());
        let mut parts = Vec::with_capacity(self.parts.len() + 1);
        for used in &self.parts {
            let mut stale = (*used.stale).clone();
            let mut live = 0;
            for (key, digest) in &used.part.keys {
                if stale.contains(key) {
                    continue;
                }
                match now.get_key_value(key) {
                    Some((&key, &now_digest)) if now_digest == digest && !covered.contains(key) => {
                        covered.insert(key);
                        live += 1;
                    }
                    _ => {
                        stale.insert(key.clone());
                    }
                }
            }
            if live > 0 {
                parts.push(Use {
                    part: Arc::clone(&used.part),
                    stale: Arc::new(stale),
                });
            }
        }
        let fresh: Vec<&Object> = image
            .objects()
            .map(AsRef::as_ref)
            .filter(|o| !covered.contains(o.key()))
            .collect();
        if parts.len() + 1 > PARTS_MAX {
            return Model::checked(image, check);
        }
        parts.extend(read_parts(&fresh, check));
        Model {
            parts,
            read: fresh.len(),
        }
    }

    pub(crate) fn objects_read(&self) -> usize {
        self.read
    }

    /// The tables by name, which does not depend on how the parts fell.
    pub(crate) fn tables(&self) -> Vec<&Table> {
        let mut tables: Vec<&Table> = self
            .parts
            .iter()
            .flat_map(|used| {
                used.part
                    .schema
                    .tables()
                    .filter(|(id, _)| !id.is_builtin())
                    .map(|(_, table)| table)
                    .filter(|table| !used.stale.contains(&ObjectKey::table(&table.display_name)))
            })
            .collect();
        tables.sort_by_cached_key(|table| lower(&table.display_name));
        tables
    }

    pub(crate) fn sequences(&self) -> Vec<&Sequence> {
        let mut sequences: Vec<&Sequence> = self
            .parts
            .iter()
            .flat_map(|used| {
                used.part.schema.sequences().filter(|sequence| {
                    !used
                        .stale
                        .contains(&ObjectKey::sequence(&sequence.display_name))
                })
            })
            .collect();
        sequences.sort_by_cached_key(|sequence| lower(&sequence.display_name));
        sequences
    }

    /// What the check found in each table, in the order of [`Model::tables`].
    pub(crate) fn table_findings(&self) -> Vec<Finding> {
        let mut by_name: HashMap<String, &Vec<Finding>> = HashMap::new();
        for used in &self.parts {
            for (name, found) in &used.part.found {
                if !used.stale.contains(&ObjectKey::table(name)) {
                    by_name.insert(name.clone(), found);
                }
            }
        }
        self.tables()
            .iter()
            .filter_map(|table| by_name.get(&lower(&table.display_name)))
            .flat_map(|found| found.iter().cloned())
            .collect()
    }
}

fn read_parts(objects: &[&Object], check: &Check) -> Vec<Use> {
    if objects.is_empty() {
        return Vec::new();
    }
    let total: usize = objects.iter().map(|o| o.text().len()).sum();
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(THREADS_MAX);
    let part_bytes = (total / threads.max(1)).max(PART_BYTES_MIN);
    let parts = split(objects, part_bytes);
    assert!(parts.len() <= threads.max(1) + 1);
    let done: Vec<Part> = if parts.len() <= 1 {
        parts.into_iter().map(|part| work(part, check)).collect()
    } else {
        thread::scope(|scope| {
            let workers: Vec<_> = parts
                .into_iter()
                .map(|part| scope.spawn(move || work(part, check)))
                .collect();
            workers
                .into_iter()
                .map(|worker| match worker.join() {
                    Ok(done) => done,
                    Err(payload) => std::panic::resume_unwind(payload),
                })
                .collect()
        })
    };
    done.into_iter()
        .map(|part| Use {
            part: Arc::new(part),
            stale: Arc::default(),
        })
        .collect()
}

fn split<'o>(objects: &'o [&'o Object], part_bytes: usize) -> Vec<&'o [&'o Object]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (at, object) in objects.iter().enumerate() {
        bytes += object.text().len();
        if bytes >= part_bytes {
            parts.push(&objects[start..=at]);
            start = at + 1;
            bytes = 0;
        }
    }
    if start < objects.len() {
        parts.push(&objects[start..]);
    }
    parts
}

fn work(objects: &[&Object], check: &Check) -> Part {
    let text: String = objects.iter().map(|o| o.text()).collect();
    let schema = SchemaLoader::load_file_after(&text, FILE, Schema::empty()).folded;
    let mut found = HashMap::new();
    for (id, table) in schema.tables() {
        if !id.is_builtin() {
            let mut list = Vec::new();
            check(table, &mut list);
            found.insert(lower(&table.display_name), list);
        }
    }
    Part {
        schema,
        keys: objects
            .iter()
            .map(|o| (o.key().clone(), *o.digest()))
            .collect(),
        found,
    }
}
