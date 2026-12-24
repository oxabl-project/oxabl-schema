use std::collections::HashMap;
use std::sync::Arc;

use oxabl_common::FileId;
use oxabl_schema::{Schema, SchemaLoader, Sequence, Table};
use oxabl_schema_image::{Digest, Object, ObjectKey};

/// The most parsed objects that the engine keeps.
pub const CATALOG_MAX: usize = 2 * oxabl_schema_image::OBJECTS_MAX;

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
        Some(parsed)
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
