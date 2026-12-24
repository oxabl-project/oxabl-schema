//! A process that writes a project file is killed at random moments. Each
//! open after a kill finds every write that the process saw end, and at most
//! the one that it was in. The test program starts itself as the writer: its
//! test `writer` writes when its arguments name it.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{AppliedMigration, Origin, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{FileShelf, Limits, NewVersion, Shelf, Store, StoreError};

const WRITER: &str = "OXSWRITER=";
const HOLDER: &str = "OXSHOLDER=";
const ROUNDS: u64 = 100;
/// The most writes of one writer before it stops by itself.
const WRITES_MAX: u64 = 40;
const ROUND_TIME_MAX: Duration = Duration::from_secs(20);

/// A shelf that compacts the file often, so that a kill can fall in a compaction.
fn shelf() -> FileShelf {
    FileShelf {
        limits: Limits {
            garbage_bytes: 2_048,
            ..Limits::default()
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Version,
    Draft,
    Record,
}

/// What the write numbered `step` is. Most are drafts, whose garbage makes
/// the file compact often.
fn kind(step: u64) -> Kind {
    match step % 5 {
        0 => Kind::Version,
        4 => Kind::Record,
        _ => Kind::Draft,
    }
}

/// A small seeded sequence.
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

/// The schema of the write numbered `step`: it changes a few tables only.
fn image(step: u64) -> Image {
    let mut text = String::new();
    for table in 0..30 {
        let label = if table == step % 30 { step } else { 0 };
        text.push_str(&format!(
            "ADD TABLE \"t{table}\"\n  AREA \"Data\"\n  LABEL \"{label}\"\n\nADD FIELD \"f\" OF \"t{table}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  POSITION 2\n  ORDER 10\n\n"
        ));
    }
    Image::from_df(&text).must("the text loads").image
}

/// The number of the write that made `image`: the largest label.
fn step_of(image: &Image) -> u64 {
    image
        .to_df()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("LABEL \""))
        .filter_map(|rest| rest.trim_end_matches('"').parse::<u64>().ok())
        .max()
        .must("a label")
}

/// The record of the write numbered `step`.
fn applied(step: u64) -> AppliedMigration {
    AppliedMigration {
        connection: "dev".into(),
        from: None,
        to: VersionId(1),
        started_ms: i64::try_from(step).must("small"),
        updated_ms: 0,
        steps: Vec::new(),
        done: false,
        schema_digest: None,
    }
}

/// What the file says of the writes: the newest of each kind, by number.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Seen {
    version: Option<u64>,
    draft: Option<u64>,
    record: Option<u64>,
}

impl Seen {
    fn newest(self) -> Option<u64> {
        [self.version, self.draft, self.record]
            .into_iter()
            .flatten()
            .max()
    }

    fn of_kind(self, step: u64) -> Option<u64> {
        match kind(step) {
            Kind::Version => self.version,
            Kind::Draft => self.draft,
            Kind::Record => self.record,
        }
    }
}

fn seen(store: &mut dyn Store) -> Seen {
    let version = store.versions().last().map(|info| {
        let step: u64 = info.message.parse().must("a number");
        let kept = store.image(info.id).must("the version reads");
        assert_eq!(kept, image(step), "version {} is not its write", info.id.0);
        step
    });
    let draft = store.draft().must("the draft reads").map(|draft| {
        let step = step_of(&draft);
        assert_eq!(draft, image(step), "the draft is not its write");
        step
    });
    let record = store
        .applied()
        .must("the records read")
        .first()
        .map(|record| u64::try_from(record.started_ms).must("a step"));
    Seen {
        version,
        draft,
        record,
    }
}

/// Writes one thing: a version, a draft or a record, by `step`.
fn write(store: &mut dyn Store, step: u64) -> Result<(), StoreError> {
    match kind(step) {
        Kind::Version => {
            let version = NewVersion {
                created_ms: 0,
                author: "writer".into(),
                message: step.to_string(),
                origin: Origin::Edit,
                tag: None,
            };
            store.commit(&image(step), &version).map(|_| ())
        }
        Kind::Draft => store.save_draft(Some(&image(step))),
        Kind::Record => store.record_applied(&applied(step)),
    }
}

#[test]
fn writer() {
    let Some(path) = std::env::args().find_map(|arg| arg.strip_prefix(WRITER).map(str::to_string))
    else {
        return;
    };
    let path = Path::new(&path);
    let shelf = shelf();
    let mut store = match shelf.open(path) {
        Ok(store) => store,
        Err(_) => shelf.create(path).must("a new project"),
    };
    let first = seen(store.as_mut()).newest().map_or(0, |step| step + 1);
    let mut out = std::io::stdout().lock();
    for step in first..first + WRITES_MAX {
        write(store.as_mut(), step).must("the write works");
        writeln!(out, "ACK {step}").must("the parent reads");
        out.flush().must("the parent reads");
    }
    std::process::exit(0);
}

/// Opens the project, says so, and keeps it open until its input ends.
#[test]
fn holder() {
    let Some(path) = std::env::args().find_map(|arg| arg.strip_prefix(HOLDER).map(str::to_string))
    else {
        return;
    };
    let store = FileShelf::default()
        .open(Path::new(&path))
        .must("the project opens");
    println!("OPEN");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).must("the input ends");
    drop(store);
    std::process::exit(0);
}

/// The number of an `ACK` line. The test harness may write before it on the line.
fn ack(line: &str) -> Option<u64> {
    let at = line.find("ACK ")?;
    Some(line[at + 4..].trim().parse().must("a number"))
}

fn spawn(test: &str, argument: String) -> Child {
    let exe = std::env::current_exe().must("the test program");
    Command::new(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .arg(argument)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .must("the child starts")
}

/// Kills the writer after `acks` writes and a short wait. Gives the newest
/// write that it saw end.
fn round(path: &Path, rng: &mut Rng) -> Option<u64> {
    let started = Instant::now();
    let mut child = spawn("writer", format!("{WRITER}{}", path.display()));
    let stdout = child.stdout.take().must("the output of the child");
    let mut lines = BufReader::new(stdout).lines();
    let acks = rng.below(WRITES_MAX / 2);
    let mut last = None;
    for _ in 0..acks {
        match lines.next() {
            Some(Ok(line)) => {
                last = ack(&line).or(last);
            }
            _ => break,
        }
    }
    std::thread::sleep(Duration::from_micros(rng.below(3_000)));
    child.kill().must("the child stops");
    for line in lines.map_while(Result::ok) {
        last = ack(&line).or(last);
    }
    child.wait().must("the child ends");
    assert!(started.elapsed() < ROUND_TIME_MAX, "a round took too long");
    last
}

#[test]
fn a_killed_writer_loses_no_write_that_it_saw_end() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("crash.oxs");
    let seed = std::env::var("OXS_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(7);
    let mut rng = Rng(seed);
    let mut acked: Option<u64> = None;
    for at in 0..ROUNDS {
        if let Some(step) = round(&path, &mut rng) {
            acked = Some(step);
        }
        let mut store = match shelf().open(&path) {
            Ok(store) => store,
            Err(error) => {
                assert!(
                    acked.is_none(),
                    "round {at}: the project does not open: {error:?}"
                );
                continue;
            }
        };
        let seen = seen(store.as_mut());
        let Some(acked) = acked else {
            continue;
        };
        let newest = seen.newest().must("a write is there");
        assert!(
            newest >= acked,
            "round {at}: write {acked} is lost: {seen:?}"
        );
        assert!(
            newest <= acked + 1,
            "round {at}: {seen:?} is after {acked} + 1"
        );
        for step in acked.saturating_sub(4)..=acked {
            let kept = seen.of_kind(step);
            let replaced =
                kind(step) == Kind::Draft && seen.version.is_some_and(|version| version > step);
            assert!(
                replaced || kept.is_some_and(|kept| kept >= step),
                "round {at}: write {step} is lost: {seen:?}"
            );
        }
    }
    assert!(
        acked.is_some_and(|acked| acked > ROUNDS),
        "too few writes ended: {acked:?}"
    );
}

#[test]
fn a_second_process_is_refused_with_a_clear_message() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("shared.oxs");
    drop(FileShelf::default().create(&path).must("a new project"));
    let mut holder = spawn("holder", format!("{HOLDER}{}", path.display()));
    let stdout = holder.stdout.take().must("the output of the child");
    let opened = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.ends_with("OPEN"));
    assert!(opened, "the holder opened the project");
    let refused = FileShelf::default()
        .open(&path)
        .err()
        .must("a second open is refused");
    assert_eq!(refused, StoreError::Locked);
    assert_eq!(
        refused.to_string(),
        "The project is open in another window."
    );
    drop(holder.stdin.take());
    holder.wait().must("the holder ends");
    assert!(
        FileShelf::default().open(&path).is_ok(),
        "the project opens after the holder"
    );
}
