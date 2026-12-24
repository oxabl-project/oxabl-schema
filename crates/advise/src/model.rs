use std::thread;

use oxabl_common::FileId;
use oxabl_schema::{Schema, SchemaLoader, Sequence, Table};
use oxabl_schema_api::Finding;
use oxabl_schema_image::Image;

const THREADS_MAX: usize = 16;
const PART_BYTES_MIN: usize = 512 * 1024;
const FILE: FileId = FileId::new(1);

/// The tables and sequences of an image, read in parts on several threads.
pub(crate) struct Model {
    schemas: Vec<Schema>,
}

/// What a worker runs on each table of its part.
pub(crate) type Check = dyn Fn(&Table, &mut Vec<Finding>) + Sync;

impl Model {
    pub(crate) fn of(image: &Image) -> Model {
        Model::checked(image, &|_, _| {}).0
    }

    /// The model, and what `check` found in each table, read and checked in parts on several threads.
    pub(crate) fn checked(image: &Image, check: &Check) -> (Model, Vec<Finding>) {
        let texts: Vec<&str> = image.objects().map(|object| object.text()).collect();
        let total: usize = texts.iter().map(|text| text.len()).sum();
        let threads = thread::available_parallelism()
            .map_or(1, usize::from)
            .min(THREADS_MAX);
        let part_bytes = (total / threads.max(1)).max(PART_BYTES_MIN);
        let parts = split(&texts, part_bytes);
        assert!(parts.len() <= threads.max(1) + 1);
        let done: Vec<(Schema, Vec<Finding>)> = if parts.len() <= 1 {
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
        let mut schemas = Vec::with_capacity(done.len());
        let mut found = Vec::new();
        for (schema, findings) in done {
            schemas.push(schema);
            found.extend(findings);
        }
        (Model { schemas }, found)
    }

    pub(crate) fn tables(&self) -> Vec<&Table> {
        self.schemas
            .iter()
            .flat_map(|schema| schema.tables())
            .filter(|(id, _)| !id.is_builtin())
            .map(|(_, table)| table)
            .collect()
    }

    pub(crate) fn sequences(&self) -> Vec<&Sequence> {
        self.schemas
            .iter()
            .flat_map(|schema| schema.sequences())
            .collect()
    }
}

fn split<'t>(texts: &'t [&'t str], part_bytes: usize) -> Vec<&'t [&'t str]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (at, text) in texts.iter().enumerate() {
        bytes += text.len();
        if bytes >= part_bytes {
            parts.push(&texts[start..=at]);
            start = at + 1;
            bytes = 0;
        }
    }
    if start < texts.len() {
        parts.push(&texts[start..]);
    }
    parts
}

fn work(texts: &[&str], check: &Check) -> (Schema, Vec<Finding>) {
    let text = texts.concat();
    let schema = SchemaLoader::load_file_after(&text, FILE, Schema::empty()).folded;
    let mut found = Vec::new();
    for (id, table) in schema.tables() {
        if !id.is_builtin() {
            check(table, &mut found);
        }
    }
    (schema, found)
}
