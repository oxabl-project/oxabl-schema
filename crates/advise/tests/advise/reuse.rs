//! A reading that reuses an earlier one answers as a fresh reading does, and
//! reads only the objects that changed.

use oxabl_schema_advise::Reading;
use oxabl_schema_image::Image;

use crate::common::load;

const SEEDS: u64 = 120;
const ROUNDS: usize = 6;
const TABLES_MAX: usize = 30;
const TYPES: [&str; 5] = ["character", "integer", "decimal", "date", "logical"];
const AREAS: [&str; 3] = ["Schema Area", "Data", "Big Data"];
const SHARED: [&str; 4] = ["CustNum", "OrderNum", "ItemNum", "Region"];

/// A small pseudo-random sequence, the same for the same seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((z ^ (z >> 31)) % u64::try_from(bound.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone)]
struct Field {
    name: String,
    kind: &'static str,
    label: bool,
}

#[derive(Clone)]
struct Index {
    name: String,
    unique: bool,
    word: bool,
    fields: Vec<String>,
}

#[derive(Clone)]
struct Table {
    name: String,
    area: &'static str,
    description: bool,
    fields: Vec<Field>,
    indexes: Vec<Index>,
}

#[derive(Clone, Default)]
struct Spec {
    tables: Vec<Table>,
    sequences: Vec<String>,
    made: usize,
}

impl Spec {
    fn field(&mut self, rng: &mut Rng) -> Field {
        self.made += 1;
        let name = if rng.chance(30) {
            SHARED[rng.below(SHARED.len())].to_string()
        } else {
            format!("Fld{}", self.made)
        };
        Field {
            name,
            kind: TYPES[rng.below(TYPES.len())],
            label: rng.chance(60),
        }
    }

    fn index(&mut self, table: &Table, rng: &mut Rng) -> Option<Index> {
        let pick = &table.fields[rng.below(table.fields.len())];
        let word = pick.kind == "character" && rng.chance(20);
        let mut fields = vec![pick.name.clone()];
        if !word && rng.chance(40) {
            let other = &table.fields[rng.below(table.fields.len())];
            if other.name != pick.name {
                fields.push(other.name.clone());
            }
        }
        self.made += 1;
        Some(Index {
            name: format!("Ix{}", self.made),
            unique: !word && rng.chance(50),
            word,
            fields,
        })
    }

    fn table(&mut self, rng: &mut Rng) -> Table {
        self.made += 1;
        let mut table = Table {
            name: format!("Tbl{}", self.made),
            area: AREAS[rng.below(AREAS.len())],
            description: rng.chance(50),
            fields: Vec::new(),
            indexes: Vec::new(),
        };
        for _ in 0..=rng.below(6) {
            let field = self.field(rng);
            if !table.fields.iter().any(|f| f.name == field.name) {
                table.fields.push(field);
            }
        }
        for _ in 0..rng.below(4) {
            if let Some(index) = self.index(&table, rng) {
                table.indexes.push(index);
            }
        }
        table
    }

    fn change(&mut self, rng: &mut Rng) {
        let at = rng.below(self.tables.len());
        match rng.below(10) {
            0 if self.tables.len() < TABLES_MAX => {
                let table = self.table(rng);
                self.tables.push(table);
            }
            1 if self.tables.len() > 1 => {
                self.tables.remove(at);
            }
            2 => {
                self.made += 1;
                self.tables[at].name = format!("Renamed{}", self.made);
            }
            3 => self.tables[at].area = AREAS[rng.below(AREAS.len())],
            4 => {
                let field = self.field(rng);
                let table = &mut self.tables[at];
                if !table.fields.iter().any(|f| f.name == field.name) {
                    table.fields.push(field);
                }
            }
            5 => {
                let table = &mut self.tables[at];
                let pick = rng.below(table.fields.len());
                table.fields[pick].label = !table.fields[pick].label;
            }
            6 => {
                let table = self.tables[at].clone();
                if let Some(index) = self.index(&table, rng) {
                    self.tables[at].indexes.push(index);
                }
            }
            7 if !self.tables[at].indexes.is_empty() => {
                let pick = rng.below(self.tables[at].indexes.len());
                self.tables[at].indexes.remove(pick);
            }
            8 => {
                self.made += 1;
                self.sequences.push(format!("Seq{}", self.made));
            }
            _ if !self.sequences.is_empty() => {
                let pick = rng.below(self.sequences.len());
                self.sequences.remove(pick);
            }
            _ => self.tables[at].description = !self.tables[at].description,
        }
    }

    fn text(&self) -> String {
        let mut text = String::new();
        for sequence in &self.sequences {
            text.push_str(&format!(
                "ADD SEQUENCE \"{sequence}\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\n"
            ));
        }
        for table in &self.tables {
            text.push_str(&table_text(table));
        }
        text
    }
}

fn table_text(table: &Table) -> String {
    let name = &table.name;
    let mut text = format!("ADD TABLE \"{name}\"\n  AREA \"{}\"\n", table.area);
    if table.description {
        text.push_str("  DESCRIPTION \"Rows of a part\"\n");
    }
    text.push('\n');
    for (at, field) in table.fields.iter().enumerate() {
        text.push_str(&format!(
            "ADD FIELD \"{}\" OF \"{name}\" AS {}\n  ORDER {}\n",
            field.name,
            field.kind,
            (at + 1) * 10
        ));
        if field.label {
            text.push_str(&format!("  LABEL \"{}\"\n", field.name));
        }
        text.push('\n');
    }
    for index in &table.indexes {
        let mut flags = String::new();
        if index.unique {
            flags.push_str("  UNIQUE\n");
        }
        if index.word {
            flags.push_str("  WORD\n");
        }
        text.push_str(&format!(
            "ADD INDEX \"{}\" ON \"{name}\"\n  AREA \"{}\"\n{flags}",
            index.name, table.area
        ));
        for field in &index.fields {
            text.push_str(&format!("  INDEX-FIELD \"{field}\" ASCENDING\n"));
        }
        text.push('\n');
    }
    text
}

/// The objects of `now` whose text `before` does not hold.
fn changed(before: &Image, now: &Image) -> usize {
    now.objects()
        .filter(|object| {
            before
                .object(object.key())
                .is_none_or(|old| old.digest() != object.digest())
        })
        .count()
}

#[test]
fn a_reused_reading_answers_as_a_fresh_one_and_reads_only_what_changed() {
    let mut reads = 0;
    for seed in 0..SEEDS {
        let mut rng = Rng(seed);
        let mut spec = Spec::default();
        for _ in 0..=rng.below(TABLES_MAX) {
            let table = spec.table(&mut rng);
            spec.tables.push(table);
        }
        let mut image = load(&spec.text());
        let mut reading = Reading::new(&image);
        for round in 0..ROUNDS {
            for _ in 0..=rng.below(3) {
                spec.change(&mut rng);
            }
            let next = load(&spec.text());
            let reused = reading.updated(&next);
            let fresh = Reading::new(&next);
            assert_eq!(
                reused.findings(None, &[]),
                fresh.findings(None, &[]),
                "findings, seed {seed} round {round}"
            );
            assert_eq!(
                reused.relations(),
                fresh.relations(),
                "relations, seed {seed} round {round}"
            );
            assert_eq!(
                reused.objects_read(),
                changed(&image, &next),
                "work, seed {seed} round {round}"
            );
            reads += reused.objects_read();
            image = next;
            reading = reused;
        }
    }
    assert!(reads > 0, "the edits changed something");
}

#[test]
fn an_edit_of_one_table_of_many_reads_one_object() {
    let mut rng = Rng(7);
    let mut spec = Spec::default();
    for _ in 0..TABLES_MAX {
        let table = spec.table(&mut rng);
        spec.tables.push(table);
    }
    let image = load(&spec.text());
    let reading = Reading::new(&image);
    assert_eq!(reading.objects_read(), image.len());
    spec.tables[3].area = "Big Data";
    spec.tables[3].description = !spec.tables[3].description;
    let next = load(&spec.text());
    assert_eq!(reading.updated(&next).objects_read(), 1);
    assert_eq!(reading.updated(&image).objects_read(), 0);
}

const MANY: usize = 70;
const PARTS_MAX: usize = 64;

fn plain(flipped: &[bool]) -> Image {
    let mut text = String::new();
    for (at, flip) in flipped.iter().enumerate() {
        let table = Table {
            name: format!("Plain{at}"),
            area: "Data",
            description: *flip,
            fields: vec![Field {
                name: "Id".into(),
                kind: "integer",
                label: true,
            }],
            indexes: Vec::new(),
        };
        text.push_str(&table_text(&table));
    }
    load(&text)
}

#[test]
fn a_reading_that_was_updated_many_times_reads_everything_again_past_64_parts() {
    let mut flipped = vec![false; MANY];
    let mut reading = Reading::new(&plain(&flipped));
    let mut work = Vec::new();
    for at in 0..MANY - 1 {
        flipped[at] = true;
        reading = reading.updated(&plain(&flipped));
        work.push(reading.objects_read());
    }
    let first_full = work.iter().position(|read| *read == MANY).unwrap_or(0);
    assert_eq!(first_full, PARTS_MAX - 1, "{work:?}");
    assert!(work[..first_full].iter().all(|read| *read == 1), "{work:?}");
    assert_eq!(work[first_full + 1], 1, "{work:?}");
}

#[test]
fn a_part_with_no_object_left_is_not_kept() {
    let mut flipped = vec![false; MANY];
    let mut reading = Reading::new(&plain(&flipped));
    for round in 0..PARTS_MAX - 1 {
        flipped.fill(round % 2 == 0);
        reading = reading.updated(&plain(&flipped));
        assert_eq!(reading.objects_read(), MANY, "round {round}");
    }
    flipped[5] = !flipped[5];
    assert_eq!(reading.updated(&plain(&flipped)).objects_read(), 1);
}
