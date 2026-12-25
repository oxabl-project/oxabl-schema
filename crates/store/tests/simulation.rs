//! Random work on a simulated disk that crashes, fills up and fails to sync, against a plain
//! model.
//!
//! `OXS_SEED` runs one seed, `OXS_SEEDS` sets how many, `OXS_STEPS` how long each runs.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Arc, Mutex, MutexGuard};

use common::Must;
use oxabl_schema_api::{
    MigrationScript, ObjectKind, ObjectName, Origin, RenameHint, ScriptPhase, TableActivity,
    Telemetry, VersionId,
};
use oxabl_schema_image::{Image, Object, ObjectKey};
use oxabl_schema_store::{Disk, FileStore, Limits, NewVersion, Store, StoreError, StoredMigration};

const LIMITS: Limits = Limits {
    telemetry_samples: 8,
    telemetry_bytes: u64::MAX,
    garbage_bytes: 512,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0);
        usize::try_from(self.next() % bound as u64).must("below the bound")
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// The bytes that a write reached, and those that a sync made durable.
struct Platter {
    data: Vec<u8>,
    durable: Vec<u8>,
    crash_in: Option<u32>,
    crashed: bool,
    /// The write that fails while the program goes on, as on a full disk.
    fault_in: Option<u32>,
    faulted: bool,
    rng: Rng,
}

/// What a write meets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Nothing,
    /// The program ends here; `true` when the write reached the disk first.
    Crash(bool),
    /// The write fails and the program goes on.
    Fault,
}

#[derive(Clone)]
struct SimDisk(Arc<Mutex<Platter>>);

impl SimDisk {
    fn new(bytes: Vec<u8>, seed: u64) -> SimDisk {
        SimDisk(Arc::new(Mutex::new(Platter {
            data: bytes.clone(),
            durable: bytes,
            crash_in: None,
            crashed: false,
            fault_in: None,
            faulted: false,
            rng: Rng(seed),
        })))
    }

    fn platter(&self) -> MutexGuard<'_, Platter> {
        self.0.lock().must("the platter")
    }

    fn arm(&self, writes: u32) {
        self.platter().crash_in = Some(writes);
    }

    fn crashed(&self) -> bool {
        self.platter().crashed
    }

    fn arm_fault(&self, writes: u32) {
        self.platter().fault_in = Some(writes);
    }

    /// Whether a fault came since the last call.
    fn take_fault(&self) -> bool {
        let mut platter = self.platter();
        platter.fault_in = None;
        std::mem::take(&mut platter.faulted)
    }

    /// The bytes that a crash leaves: what was synced, then a torn part of the rest,
    /// whose last record may hold garbage where its bytes did not reach the disk.
    fn survivor(&self) -> Vec<u8> {
        let mut platter = self.platter();
        let mut bytes = platter.durable.clone();
        if platter.data.starts_with(&platter.durable) {
            let extra = platter.data[platter.durable.len()..].to_vec();
            let keep = platter.rng.below(extra.len() + 1);
            bytes.extend_from_slice(&extra[..keep]);
            let torn = torn_payload(&extra, keep);
            if let Some(torn) = torn.clone().filter(|_| platter.rng.chance(30)) {
                let start = platter.durable.len() + torn.start;
                let garbled = platter.rng.below((torn.end - torn.start).min(16)) + 1;
                let len = bytes.len();
                for byte in &mut bytes[(len - garbled).max(start)..] {
                    *byte = u8::try_from(platter.rng.below(256)).must("a byte");
                }
            }
            if let Some(end) = unwritten_end(&extra, torn).filter(|_| platter.rng.chance(30)) {
                bytes.resize(platter.durable.len() + end, 0);
            }
        }
        bytes
    }

    /// Counts a write and says what it meets.
    fn write(&self) -> Result<Hit, StoreError> {
        let mut platter = self.platter();
        if platter.crashed {
            return Err(crash());
        }
        match platter.fault_in {
            Some(1) => {
                platter.fault_in = None;
                platter.faulted = true;
                return Ok(Hit::Fault);
            }
            Some(left) => platter.fault_in = Some(left - 1),
            None => {}
        }
        match platter.crash_in {
            Some(1) => {
                platter.crashed = true;
                platter.crash_in = None;
                let survives = platter.rng.chance(50);
                Ok(Hit::Crash(survives))
            }
            Some(left) => {
                platter.crash_in = Some(left - 1);
                Ok(Hit::Nothing)
            }
            None => Ok(Hit::Nothing),
        }
    }
}

/// The bytes of the payload of the record that a cut at `keep` tears, in bytes
/// that hold whole records.
fn torn_payload(records: &[u8], keep: usize) -> Option<std::ops::Range<usize>> {
    let mut at = 0;
    while at + 25 <= records.len() {
        let len = u32::from_le_bytes(records[at..at + 4].try_into().must("four bytes"));
        let end = at + 25 + len as usize;
        if end > keep {
            return (at + 25 < keep).then_some(at + 25..keep);
        }
        at = end;
    }
    None
}

/// The end of the record whose payload a cut tore, when the size of the file
/// may have reached the disk before its last bytes: the rest reads as zeros, at
/// least 16 of them or the whole payload.
fn unwritten_end(records: &[u8], torn: Option<std::ops::Range<usize>>) -> Option<usize> {
    let torn = torn?;
    let at = torn.start - 25;
    let len = u32::from_le_bytes(records[at..at + 4].try_into().must("four bytes")) as usize;
    let end = torn.start + len;
    (end - torn.end >= 16.min(len)).then_some(end)
}

fn full() -> StoreError {
    StoreError::Io("The disk is full.".to_string())
}

fn crash() -> StoreError {
    StoreError::Io("crash".to_string())
}

impl Disk for SimDisk {
    fn size(&self) -> u64 {
        self.platter().data.len() as u64
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let platter = self.platter();
        let start = usize::try_from(at).must("a small file");
        let part = platter.data.get(start..start + bytes.len());
        bytes.copy_from_slice(part.ok_or_else(crash)?);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let hit = self.write()?;
        let mut platter = self.platter();
        if hit == Hit::Nothing {
            platter.data.extend_from_slice(bytes);
            return Ok(());
        }
        let keep = platter.rng.below(bytes.len() + 1);
        platter.data.extend_from_slice(&bytes[..keep]);
        Err(if hit == Hit::Fault { full() } else { crash() })
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        let hit = self.write()?;
        let mut platter = self.platter();
        match hit {
            Hit::Nothing => {
                platter.durable = platter.data.clone();
                Ok(())
            }
            Hit::Crash(true) => {
                platter.durable = platter.data.clone();
                Err(crash())
            }
            Hit::Crash(false) => Err(crash()),
            Hit::Fault => Err(StoreError::Io("The disk did not keep the bytes.".into())),
        }
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        let hit = self.write()?;
        let mut platter = self.platter();
        let len = usize::try_from(len).must("a small file");
        match hit {
            Hit::Fault => return Err(full()),
            Hit::Crash(true) => platter.durable.truncate(len),
            Hit::Crash(false) | Hit::Nothing => {}
        }
        platter.data.truncate(len);
        match hit {
            Hit::Nothing => Ok(()),
            _ => Err(crash()),
        }
    }

    /// A fault fails before or after the new file takes the place of the old one.
    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let hit = self.write()?;
        let mut platter = self.platter();
        let swapped = match hit {
            Hit::Nothing | Hit::Crash(true) => true,
            Hit::Crash(false) => false,
            Hit::Fault => platter.rng.chance(50),
        };
        if swapped {
            platter.data = bytes.to_vec();
            platter.durable = bytes.to_vec();
        }
        match hit {
            Hit::Nothing => Ok(()),
            Hit::Fault => Err(full()),
            Hit::Crash(_) => Err(crash()),
        }
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Model {
    versions: Vec<(NewVersion, Image)>,
    tags: BTreeMap<String, u32>,
    draft: Option<Image>,
    migrations: BTreeMap<u32, StoredMigration>,
    telemetry: VecDeque<Telemetry>,
}

impl Model {
    fn head(&self) -> Image {
        self.versions
            .last()
            .map(|(_, image)| image.clone())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
enum Op {
    Commit(Image, NewVersion),
    Draft(Option<Image>),
    Tag(u32, String),
    Migration(u32, StoredMigration),
    Record(Telemetry),
}

fn object(rng: &mut Rng) -> Object {
    let name = rng.below(12);
    let variant = rng.below(4);
    if rng.chance(20) {
        let text = format!("ADD SEQUENCE \"s{name}\"\n  INITIAL {variant}\n\n");
        return Object::new(ObjectKey::sequence(&format!("s{name}")), text);
    }
    let fields: String = (0..variant * 3)
        .map(|field| format!("ADD FIELD \"f{field}\" OF \"t{name}\" AS character\n\n"))
        .collect();
    let text = format!("ADD TABLE \"t{name}\"\n  DUMP-NAME \"v{variant}\"\n\n{fields}");
    Object::new(ObjectKey::table(&format!("t{name}")), text)
}

fn changed(rng: &mut Rng, image: &Image) -> Image {
    let mut objects: BTreeMap<ObjectKey, Arc<Object>> = image
        .objects()
        .map(|object| (object.key().clone(), Arc::clone(object)))
        .collect();
    for _ in 0..=rng.below(3) {
        if rng.chance(25) && !objects.is_empty() {
            let key = objects.keys().nth(rng.below(objects.len())).cloned();
            objects.remove(&key.must("a key"));
        } else {
            let object = object(rng);
            objects.insert(object.key().clone(), Arc::new(object));
        }
    }
    let codepage = match rng.below(10) {
        0 => None,
        1 => Some("ISO8859-1".to_string()),
        _ => image.codepage().map(str::to_string),
    };
    Image::from_objects(objects.into_values(), codepage).must("a small image")
}

fn telemetry(rng: &mut Rng, step: usize) -> Telemetry {
    Telemetry {
        taken_ms: i64::try_from(step).must("a small step"),
        uptime_s: rng.next() % 1000,
        tables: vec![TableActivity {
            table: format!("t{}", rng.below(12)),
            reads: Some(rng.next() % 100),
            ..TableActivity::default()
        }],
        sequences: vec![("s1".to_string(), 7)],
        ..Telemetry::default()
    }
}

fn migration(rng: &mut Rng) -> StoredMigration {
    let name = format!("t{}", rng.below(12));
    StoredMigration {
        renames: vec![RenameHint {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: name.clone(),
            },
            new_name: format!("{name}x"),
        }],
        scripts: vec![MigrationScript {
            name: "fill".to_string(),
            phase: ScriptPhase::After,
            abl: format!("/* {} */", rng.next()),
            generated: rng.chance(50),
        }],
    }
}

fn choose(rng: &mut Rng, model: &Model, step: usize) -> Op {
    let versions = model.versions.len();
    let roll = rng.below(100);
    if roll < 30 || versions == 0 {
        let base = match &model.draft {
            Some(draft) if rng.chance(50) => draft.clone(),
            _ => model.head(),
        };
        let version = NewVersion {
            created_ms: i64::try_from(step).must("a small step"),
            author: format!("author {}", rng.below(3)),
            message: format!("step {step}"),
            origin: match rng.below(3) {
                0 => Origin::File("a.df".to_string()),
                1 => Origin::Restore(VersionId(1)),
                _ => Origin::Edit,
            },
            tag: None,
        };
        return Op::Commit(changed(rng, &base), version);
    }
    let version = u32::try_from(rng.below(versions) + 1).must("few versions");
    match roll {
        30..=54 => Op::Draft(Some(changed(rng, &model.head()))),
        55..=59 => Op::Draft(if rng.chance(50) {
            None
        } else {
            Some(model.head())
        }),
        60..=71 => Op::Tag(version, format!("tag{}", rng.below(4))),
        72..=81 => Op::Migration(version, migration(rng)),
        _ => Op::Record(telemetry(rng, step)),
    }
}

fn name(op: &Op) -> &'static str {
    match op {
        Op::Commit(..) => "a commit",
        Op::Draft(_) => "a draft",
        Op::Tag(..) => "a tag",
        Op::Migration(..) => "a migration",
        Op::Record(_) => "a measurement",
    }
}

fn apply(model: &mut Model, op: &Op) {
    match op {
        Op::Commit(image, version) => {
            model.versions.push((version.clone(), image.clone()));
            model.draft = None;
        }
        Op::Draft(draft) => {
            let head = model.head();
            model.draft = draft.clone().filter(|draft| *draft != head);
        }
        Op::Tag(version, tag) => {
            model.tags.insert(tag.clone(), *version);
        }
        Op::Migration(version, migration) => {
            model.migrations.insert(*version, migration.clone());
        }
        Op::Record(telemetry) => {
            model.telemetry.push_back(telemetry.clone());
            if model.telemetry.len() > LIMITS.telemetry_samples as usize {
                model.telemetry.pop_front();
            }
        }
    }
}

fn run(store: &mut FileStore, op: &Op) -> Result<(), StoreError> {
    match op {
        Op::Commit(image, version) => store.commit(image, version).map(|_| ()),
        Op::Draft(draft) => store.save_draft(draft.as_ref()),
        Op::Tag(version, tag) => store.tag(VersionId(*version), tag),
        Op::Migration(version, migration) => store.save_migration(VersionId(*version), migration),
        Op::Record(telemetry) => store.record(telemetry),
    }
}

fn counts(before: &Image, after: &Image) -> (u32, u32, u32) {
    let mut counts = (0, 0, 0);
    for key in before.changed_keys(after) {
        match (before.object(&key), after.object(&key)) {
            (None, _) => counts.0 += 1,
            (_, None) => counts.2 += 1,
            _ => counts.1 += 1,
        }
    }
    counts
}

fn check_versions(store: &mut FileStore, model: &Model) -> Result<(), String> {
    let infos = store.versions();
    if infos.len() != model.versions.len() {
        return Err(format!(
            "{} versions, not {}",
            infos.len(),
            model.versions.len()
        ));
    }
    let mut parent = Image::default();
    for (at, (info, (new, image))) in infos.iter().zip(&model.versions).enumerate() {
        let id = u32::try_from(at + 1).must("few versions");
        let tags: Vec<String> = model
            .tags
            .iter()
            .filter(|(_, tagged)| **tagged == id)
            .map(|(tag, _)| tag.clone())
            .collect();
        let facts = (&info.author, &info.message, info.created_ms, &info.origin);
        let expected = (&new.author, &new.message, new.created_ms, &new.origin);
        let wrong = info.id != VersionId(id)
            || info.parent != (id > 1).then_some(VersionId(id - 1))
            || facts != expected
            || info.tags != tags
            || info.has_migration != model.migrations.contains_key(&id)
            || (info.added, info.changed, info.removed) != counts(&parent, image);
        if wrong {
            return Err(format!("version {id} reads {info:?}"));
        }
        let stored = store
            .image(VersionId(id))
            .map_err(|e| format!("version {id}: {e}"))?;
        if stored != *image {
            return Err(format!("version {id} has another image"));
        }
        parent = image.clone();
    }
    Ok(())
}

fn check(store: &mut FileStore, model: &Model) -> Result<(), String> {
    check_versions(store, model)?;
    let draft = store.draft().map_err(|e| format!("draft: {e}"))?;
    if draft != model.draft {
        return Err("the draft differs".to_string());
    }
    for id in 1..=model.versions.len() {
        let id = u32::try_from(id).must("few versions");
        let stored = store.migration(VersionId(id)).map_err(|e| e.to_string())?;
        if stored.as_ref() != model.migrations.get(&id) {
            return Err(format!("the migration of version {id} differs"));
        }
    }
    let history = store.history(u32::MAX).map_err(|e| e.to_string())?;
    if !history.iter().eq(model.telemetry.iter()) {
        return Err("the history differs".to_string());
    }
    Ok(())
}

/// Opens what a crash left, crashing again in the open now and then.
fn reopen(disk: &SimDisk, rng: &mut Rng) -> Result<(SimDisk, FileStore), String> {
    let mut bytes = disk.survivor();
    for attempt in 0..4 {
        let next = SimDisk::new(bytes, rng.next());
        if attempt < 3 && rng.chance(20) {
            next.arm(u32::try_from(rng.below(2)).must("small") + 1);
        }
        match FileStore::open(Box::new(next.clone()), LIMITS) {
            Ok(store) => {
                next.platter().crash_in = None;
                return Ok((next, store));
            }
            Err(_) if next.crashed() => bytes = next.survivor(),
            Err(error) => return Err(format!("the open failed: {error}")),
        }
    }
    Err("the open crashed too often".to_string())
}

fn step(
    rng: &mut Rng,
    disk: &mut SimDisk,
    store: &mut FileStore,
    model: &mut Model,
    at: usize,
) -> Result<(), String> {
    if rng.chance(5) {
        let bytes = disk.platter().data.clone();
        *disk = SimDisk::new(bytes, rng.next());
        *store = FileStore::open(Box::new(disk.clone()), LIMITS).map_err(|e| e.to_string())?;
        return check(store, model);
    }
    let op = choose(rng, model, at);
    let mut after = model.clone();
    apply(&mut after, &op);
    if rng.chance(15) {
        disk.arm(u32::try_from(rng.below(4)).must("small") + 1);
    } else if rng.chance(15) {
        disk.arm_fault(u32::try_from(rng.below(4)).must("small") + 1);
    }
    let result = run(store, &op);
    if !disk.crashed() {
        disk.platter().crash_in = None;
        let faulted = disk.take_fault();
        match result {
            Ok(()) => *model = after,
            Err(_) if faulted => {}
            Err(e) => return Err(format!("{} failed: {e}", name(&op))),
        }
        return check(store, model);
    }
    let (next_disk, mut next_store) = reopen(disk, rng)?;
    match check(&mut next_store, &after) {
        Ok(()) => *model = after,
        Err(after) => check(&mut next_store, model)
            .map_err(|e| format!("after a crash in {}: {e}; or {after}", name(&op)))?,
    }
    *disk = next_disk;
    *store = next_store;
    Ok(())
}

/// Flips a bit of a record, the last one too; the open must name the damage.
fn check_damage(rng: &mut Rng, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() <= 16 {
        return Ok(());
    }
    let mut damaged = bytes.to_vec();
    let at = 16 + rng.below(bytes.len() - 16);
    damaged[at] ^= 1 << rng.below(8);
    match FileStore::open(Box::new(SimDisk::new(damaged, 0)), LIMITS) {
        Err(StoreError::Damaged(_)) => Ok(()),
        Err(error) => Err(format!("a flip at byte {at} reads as {error:?}")),
        Ok(_) => Err(format!("a flip at byte {at} was not seen")),
    }
}

fn simulate(seed: u64, steps: usize) -> Result<(), String> {
    let mut rng = Rng(seed);
    let mut disk = SimDisk::new(Vec::new(), rng.next());
    let mut store = FileStore::create(Box::new(disk.clone()), LIMITS).map_err(|e| e.to_string())?;
    let mut model = Model {
        versions: Vec::new(),
        tags: BTreeMap::new(),
        draft: None,
        migrations: BTreeMap::new(),
        telemetry: VecDeque::new(),
    };
    for at in 0..steps {
        step(&mut rng, &mut disk, &mut store, &mut model, at)
            .map_err(|e| format!("step {at}: {e}"))?;
    }
    let bytes = disk.platter().data.clone();
    check_damage(&mut rng, &bytes)
}

fn variable(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

#[test]
fn the_file_agrees_with_the_model_through_crashes() {
    let steps = variable("OXS_STEPS").map_or(120, |steps| usize::try_from(steps).must("steps"));
    let seeds: Vec<u64> = match variable("OXS_SEED") {
        Some(seed) => vec![seed],
        None => {
            let start = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_secs());
            (0..variable("OXS_SEEDS").unwrap_or(24))
                .map(|offset| start.wrapping_mul(1000).wrapping_add(offset))
                .collect()
        }
    };
    for seed in seeds {
        let outcome = catch_unwind(AssertUnwindSafe(|| simulate(seed, steps)));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => panic!("OXS_SEED={seed} OXS_STEPS={steps}: {error}"),
            Err(panic) => {
                eprintln!("OXS_SEED={seed} OXS_STEPS={steps} panicked");
                resume_unwind(panic)
            }
        }
    }
}
