use std::collections::HashMap;
use std::sync::Arc;

use oxabl_common::FileId;
use oxabl_schema::{Schema, SchemaLoader, Sequence, Table};
use oxabl_schema_image::{Digest, Object, ObjectKey};

/// The most parsed objects that the engine keeps.
pub const CATALOG_MAX: usize = 2 * oxabl_schema_image::OBJECTS_MAX;

/// The most threads that parse objects.
const THREADS_MAX: usize = 8;

/// The fewest objects that one thread parses.
const CHUNK_MIN: usize = 64;

const FILE: FileId = FileId::new(1);

/// The model of one object.
#[derive(Debug)]
pub enum Parsed {
    Table(Box<Table>),
    Sequence(Sequence),
}

/// Parsed objects by digest. Images that share an object share its model.
#[derive(Default)]
pub struct Catalog {
    parsed: HashMap<Digest, Arc<Parsed>>,
    /// The objects parsed so far.
    pub count: u64,
}

impl Catalog {
    pub fn get(&mut self, object: &Object) -> Option<Arc<Parsed>> {
        if let Some(parsed) = self.parsed.get(object.digest()) {
            return Some(Arc::clone(parsed));
        }
        let parsed = Arc::new(parse(object)?);
        if self.parsed.len() >= CATALOG_MAX {
            self.parsed.clear();
        }
        self.parsed.insert(*object.digest(), Arc::clone(&parsed));
        self.count += 1;
        Some(parsed)
    }

    /// Parses the objects that are not here yet, on several threads.
    pub fn prepare<'o>(&mut self, objects: impl Iterator<Item = &'o Arc<Object>>) {
        let missing: Vec<&Arc<Object>> = objects
            .filter(|object| !self.parsed.contains_key(object.digest()))
            .collect();
        if missing.is_empty() {
            return;
        }
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .clamp(1, THREADS_MAX);
        let chunk = missing.len().div_ceil(threads).max(CHUNK_MIN);
        let parsed: Vec<(Digest, Parsed)> = std::thread::scope(|scope| {
            let workers: Vec<_> = missing
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter()
                            .filter_map(|o| parse(o).map(|p| (*o.digest(), p)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().ok())
                .flatten()
                .collect()
        });
        if self.parsed.len() + parsed.len() > CATALOG_MAX {
            self.parsed.clear();
        }
        for (digest, model) in parsed {
            self.parsed.insert(digest, Arc::new(model));
            self.count += 1;
        }
    }

    pub fn table(&mut self, object: &Object) -> Option<Arc<Parsed>> {
        self.get(object)
            .filter(|parsed| matches!(**parsed, Parsed::Table(_)))
    }
}

fn parse(object: &Object) -> Option<Parsed> {
    let schema = SchemaLoader::load_file_after(object.text(), FILE, Schema::empty()).folded;
    match object.key() {
        ObjectKey::Table(_) => schema
            .tables()
            .find(|(id, _)| !id.is_builtin())
            .map(|(_, table)| Parsed::Table(Box::new(table.clone()))),
        ObjectKey::Sequence(_) => schema.sequences().next().cloned().map(Parsed::Sequence),
    }
}
