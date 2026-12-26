//! Synthetic schemas and a world in memory, for tests and measurements.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use oxabl_schema_api::Connection;
use oxabl_schema_link::{Cancel, Dialer, Link, LinkError};

use crate::{MemoryShelf, Parts, PathKind, Saved, World, lock};

/// The most tables of a synthetic schema.
pub const TABLES_MAX: usize = 20_000;

/// The most fields of one synthetic table.
pub const FIELDS_MAX: usize = 500;

const TYPES: [(&str, &str, &str); 5] = [
    ("character", "x(20)", "\"\""),
    ("integer", "->,>>>,>>9", "0"),
    ("decimal", "->>,>>9.99", "0"),
    ("logical", "yes/no", "no"),
    ("date", "99/99/9999", "?"),
];

/// A small pseudo-random sequence, the same for the same seed.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `bound`, which must not be 0.
    pub fn below(&mut self, bound: u64) -> u64 {
        assert!(bound > 0, "a bound is above 0");
        self.step() % bound
    }
}

/// A `.df` text with `tables` tables of `fields` fields, a primary index each,
/// and a few sequences.
#[must_use]
pub fn schema_df(tables: usize, fields: usize, seed: u64) -> String {
    assert!(tables <= TABLES_MAX, "a synthetic schema is in the limits");
    assert!(
        fields > 0 && fields <= FIELDS_MAX,
        "a synthetic table is in the limits"
    );
    let mut rng = Rng::new(seed);
    let mut text = String::with_capacity(tables * fields * 120);
    for sequence in 0..tables.div_ceil(100) {
        text.push_str(&format!(
            "ADD SEQUENCE \"seq{sequence}\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\n"
        ));
    }
    for table in 0..tables {
        table_df(&mut text, table, fields, &mut rng);
    }
    text.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    text
}

fn table_df(text: &mut String, table: usize, fields: usize, rng: &mut Rng) {
    let name = format!("tab{table:05}");
    text.push_str(&format!(
        "ADD TABLE \"{name}\"\n  AREA \"Data\"\n  LABEL \"Table {table}\"\n  DESCRIPTION \"Holds the rows of part {}\"\n  DUMP-NAME \"{name}\"\n\n",
        rng.below(1_000)
    ));
    for field in 0..fields {
        let pick = if field == 0 { 1 } else { rng.below(5) };
        let (data_type, format, initial) = TYPES[usize::try_from(pick).unwrap_or(0)];
        text.push_str(&format!(
            "ADD FIELD \"fld{field:03}\" OF \"{name}\" AS {data_type}\n  FORMAT \"{format}\"\n  INITIAL {initial}\n  LABEL \"Field {field}\"\n  POSITION {}\n  ORDER {}\n\n",
            field + 2,
            (field + 1) * 10
        ));
    }
    text.push_str(&format!(
        "ADD INDEX \"pk\" ON \"{name}\"\n  AREA \"Index\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"fld000\" ASCENDING\n\n"
    ));
}

/// Files, a clock and connections in memory.
#[derive(Clone, Default)]
pub struct MemoryWorld {
    files: Arc<Mutex<HashMap<PathBuf, Vec<u8>>>>,
    connections: Arc<Mutex<Vec<Saved>>>,
    clock_ms: Arc<Mutex<i64>>,
}

impl MemoryWorld {
    #[must_use]
    pub fn new() -> MemoryWorld {
        MemoryWorld::default()
    }

    pub fn put(&self, path: &str, bytes: &[u8]) {
        lock(&self.files).insert(PathBuf::from(path), bytes.to_vec());
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        lock(&self.files).get(Path::new(path)).cloned()
    }
}

impl World for MemoryWorld {
    fn now_ms(&self) -> i64 {
        let mut clock = lock(&self.clock_ms);
        *clock += 1_000;
        *clock
    }

    fn author(&self) -> String {
        String::from("tester")
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        lock(&self.files)
            .get(path)
            .cloned()
            .ok_or_else(|| format!("{} is not there.", path.display()))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        lock(&self.files).insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn kind(&self, path: &Path) -> Result<PathKind, String> {
        let files = lock(&self.files);
        Ok(if files.contains_key(path) {
            PathKind::File
        } else if files.keys().any(|file| file.starts_with(path)) {
            PathKind::Other
        } else {
            PathKind::Missing
        })
    }

    fn remove(&self, path: &Path) -> Result<(), String> {
        let removed = lock(&self.files).remove(path);
        removed
            .map(|_| ())
            .ok_or_else(|| format!("{} is not there.", path.display()))
    }

    fn connections(&self) -> Result<Vec<Connection>, String> {
        Ok(lock(&self.connections)
            .iter()
            .map(|saved| saved.connection.clone())
            .collect())
    }

    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        let kept = lock(&self.connections).clone();
        let saved: Vec<Saved> = connections
            .iter()
            .map(|connection| Saved {
                connection: connection.clone(),
                earlier_names: kept
                    .iter()
                    .find(|old| old.connection.name == connection.name)
                    .map(|old| old.earlier_names.clone())
                    .unwrap_or_default(),
            })
            .collect();
        *lock(&self.connections) = saved;
        Ok(())
    }

    fn saved(&self) -> Result<Vec<Saved>, String> {
        Ok(lock(&self.connections).clone())
    }

    fn keep_saved(&self, saved: &[Saved]) -> Result<(), String> {
        *lock(&self.connections) = saved.to_vec();
        Ok(())
    }
}

/// A dialer with no database behind it.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDatabase;

impl Dialer for NoDatabase {
    fn dial(&self, _: &Connection, _: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Err(LinkError::Start(String::from("There is no database here.")))
    }

    fn dial_scratch(&self, _: &Connection, _: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Err(LinkError::Start(String::from("There is no database here.")))
    }
}

/// Parts with files in `world`, projects in `shelf` and no database.
#[must_use]
pub fn memory_parts(world: &MemoryWorld, shelf: &MemoryShelf) -> Parts {
    Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(shelf.clone()),
        dialer: Box::new(NoDatabase),
    }
}
