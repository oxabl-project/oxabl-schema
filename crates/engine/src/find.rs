use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use oxabl_schema_api::{ObjectKind, ObjectName, SearchMatch};
use oxabl_schema_image::{Digest, Image};

use crate::catalog::{Catalog, Parsed};

/// The most matches of one search.
pub const FIND_LIMIT_MAX: u32 = 1_000;

/// The most threads of one search.
const FIND_THREADS_MAX: usize = 4;

/// The most bytes of a search text.
pub const FIND_TEXT_MAX: usize = 256;

const CACHE_MAX: usize = 2 * oxabl_schema_image::OBJECTS_MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Name,
    Label,
    Description,
}

struct Entry {
    object: Arc<ObjectName>,
    source: Source,
    text: Box<str>,
    lower: Box<[u8]>,
    mask: u64,
}

/// The words of every object, by object digest.
#[derive(Default)]
pub struct Finder {
    entries: HashMap<Digest, Arc<[Entry]>>,
}

impl Finder {
    pub fn find(
        &mut self,
        image: &Image,
        catalog: &mut Catalog,
        text: &str,
        limit: u32,
    ) -> Vec<SearchMatch> {
        let query: Vec<u8> = text
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .map(|byte| byte.to_ascii_lowercase())
            .collect();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mask = mask_of(&query);
        let limit = usize::try_from(limit.min(FIND_LIMIT_MAX)).unwrap_or(0);
        catalog.prepare(
            image
                .objects()
                .filter(|object| !self.entries.contains_key(object.digest())),
        );
        let lists: Vec<Arc<[Entry]>> = image
            .objects()
            .map(|object| self.entries_of(object, catalog))
            .collect();
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .clamp(1, FIND_THREADS_MAX);
        let chunk = lists.len().div_ceil(threads).max(1);
        let query = query.as_slice();
        let tops: Vec<Vec<Key>> = std::thread::scope(|scope| {
            let workers: Vec<_> = lists
                .chunks(chunk)
                .enumerate()
                .map(|(at, part)| scope.spawn(move || top(part, at * chunk, query, mask, limit)))
                .collect();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().ok())
                .collect()
        });
        let mut keys: Vec<Key> = tops.into_iter().flatten().collect();
        keys.sort_unstable_by(|a, b| b.cmp(a));
        keys.truncate(limit);
        let mut found: Vec<(i64, &Entry)> = keys
            .into_iter()
            .map(|(score, Reverse(list_at), Reverse(entry_at))| (score, &lists[list_at][entry_at]))
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.text.cmp(&b.1.text)));
        found
            .into_iter()
            .map(|(_, entry)| SearchMatch {
                object: (*entry.object).clone(),
                text: entry.text.to_string(),
                ranges: ranges(query, &entry.lower),
            })
            .collect()
    }

    fn entries_of(
        &mut self,
        object: &oxabl_schema_image::Object,
        catalog: &mut Catalog,
    ) -> Arc<[Entry]> {
        if let Some(entries) = self.entries.get(object.digest()) {
            return Arc::clone(entries);
        }
        let mut list = Vec::new();
        match catalog.get(object).as_deref() {
            Some(Parsed::Table(table)) => table_entries(table, &mut list),
            Some(Parsed::Sequence(sequence)) => {
                let name = name(ObjectKind::Sequence, None, &sequence.display_name);
                push(&mut list, &name, Source::Name, Some(&sequence.display_name));
            }
            None => {}
        }
        let entries: Arc<[Entry]> = list.into();
        if self.entries.len() >= CACHE_MAX {
            self.entries.clear();
        }
        self.entries.insert(*object.digest(), Arc::clone(&entries));
        entries
    }
}

/// A match: higher scores first, then the earlier place.
type Key = (i64, Reverse<usize>, Reverse<usize>);

/// The best `limit` matches in `lists`, whose first list is number `first`.
fn top(lists: &[Arc<[Entry]>], first: usize, query: &[u8], mask: u64, limit: usize) -> Vec<Key> {
    let mut best: BinaryHeap<Reverse<Key>> = BinaryHeap::with_capacity(limit + 1);
    for (offset, list) in lists.iter().enumerate() {
        for (entry_at, entry) in list.iter().enumerate() {
            if entry.mask & mask != mask {
                continue;
            }
            let full = best.len() == limit;
            if full && best.peek().is_some_and(|low| low.0.0 >= ceiling(entry)) {
                continue;
            }
            let Some(score) = score(query, entry) else {
                continue;
            };
            let key = (score, Reverse(first + offset), Reverse(entry_at));
            if best.len() == limit && best.peek().is_some_and(|low| low.0 >= key) {
                continue;
            }
            best.push(Reverse(key));
            if best.len() > limit {
                best.pop();
            }
        }
    }
    best.into_iter().map(|Reverse(key)| key).collect()
}

fn table_entries(table: &oxabl_schema::Table, list: &mut Vec<Entry>) {
    let own = &table.display_name;
    let object = name(ObjectKind::Table, None, own);
    push(list, &object, Source::Name, Some(own));
    push(list, &object, Source::Label, table.label.as_deref());
    push(
        list,
        &object,
        Source::Description,
        table.description.as_deref(),
    );
    for field in &table.fields {
        let object = name(ObjectKind::Field, Some(own), &field.display_name);
        push(list, &object, Source::Name, Some(&field.display_name));
        push(list, &object, Source::Label, field.label.as_deref());
        push(
            list,
            &object,
            Source::Description,
            field.description.as_deref(),
        );
    }
    for index in &table.indexes {
        let object = name(ObjectKind::Index, Some(own), &index.display_name);
        push(list, &object, Source::Name, Some(&index.display_name));
        push(
            list,
            &object,
            Source::Description,
            index.description.as_deref(),
        );
    }
}

fn name(kind: ObjectKind, table: Option<&str>, name: &str) -> Arc<ObjectName> {
    Arc::new(ObjectName {
        kind,
        table: table.map(str::to_string),
        name: name.to_string(),
    })
}

fn push(list: &mut Vec<Entry>, object: &Arc<ObjectName>, source: Source, text: Option<&str>) {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return;
    };
    let lower: Box<[u8]> = text.bytes().map(|b| b.to_ascii_lowercase()).collect();
    list.push(Entry {
        object: Arc::clone(object),
        source,
        text: text.into(),
        mask: mask_of(&lower),
        lower,
    });
}

fn mask_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |mask, byte| {
        let bit = match byte {
            b'a'..=b'z' => byte - b'a',
            b'0'..=b'9' => byte - b'0' + 26,
            _ => 63,
        };
        mask | (1 << bit)
    })
}

fn boundary(text: &[u8], at: usize) -> bool {
    at == 0 || !text[at - 1].is_ascii_alphanumeric()
}

fn score(query: &[u8], entry: &Entry) -> Option<i64> {
    let text = &entry.lower;
    let base = if **text == *query {
        3_000
    } else if text.starts_with(query) {
        2_000
    } else if let Some(at) = text.windows(query.len()).position(|w| w == query) {
        let bonus = if boundary(text, at) { 300 } else { 0 };
        1_500 + bonus - i64::try_from(at).unwrap_or(0).min(200)
    } else {
        subsequence_score(query, text)?
    };
    Some(base + weight(entry))
}

/// What the source, the kind and the length of the text add to a score.
fn weight(entry: &Entry) -> i64 {
    let source = match entry.source {
        Source::Name => 0,
        Source::Label => 700,
        Source::Description => 1_200,
    };
    let kind = match entry.object.kind {
        ObjectKind::Table => 150,
        ObjectKind::Sequence => 100,
        ObjectKind::Field => 50,
        ObjectKind::Index => 0,
    };
    let length = i64::try_from(entry.lower.len())
        .unwrap_or(i64::MAX)
        .min(400);
    kind - source - length / 2
}

/// The highest score that the entry can have.
fn ceiling(entry: &Entry) -> i64 {
    3_000 + weight(entry)
}

fn subsequence_score(query: &[u8], text: &[u8]) -> Option<i64> {
    let mut score = 500_i64;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for &wanted in query {
        let found = text[at..].iter().position(|&b| b == wanted)? + at;
        if boundary(text, found) {
            score += 60;
        }
        match last {
            Some(previous) if previous + 1 == found => score += 40,
            Some(previous) => score -= i64::try_from(found - previous).unwrap_or(0).min(30),
            None => score -= i64::try_from(found).unwrap_or(0).min(60),
        }
        last = Some(found);
        at = found + 1;
    }
    Some(score)
}

fn ranges(query: &[u8], text: &[u8]) -> Vec<(u32, u32)> {
    let span = |start: usize, end: usize| {
        (
            u32::try_from(start).unwrap_or(u32::MAX),
            u32::try_from(end).unwrap_or(u32::MAX),
        )
    };
    if let Some(at) = text.windows(query.len()).position(|w| w == query) {
        return vec![span(at, at + query.len())];
    }
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut at = 0;
    for &wanted in query {
        let Some(found) = text[at..].iter().position(|&b| b == wanted).map(|p| p + at) else {
            break;
        };
        let (start, end) = span(found, found + 1);
        match out.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => out.push((start, end)),
        }
        at = found + 1;
    }
    out
}
