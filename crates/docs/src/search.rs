use std::sync::OnceLock;

use crate::page::{self, Page, anchor, pages};

/// The most words of a query that count. The rest are ignored.
pub const WORDS_MAX: usize = 8;
/// The most bytes of one word that count.
pub const WORD_BYTES_MAX: usize = 64;
/// The most hits that a search returns.
pub const LIMIT_MAX: usize = 50;
const SNIPPET_BYTES: usize = 160;

/// A place in the guide that holds every word of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub slug: &'static str,
    pub page_title: &'static str,
    /// The heading of the part, if it is below one.
    pub heading: Option<&'static str>,
    pub anchor: Option<String>,
    /// A line of the part, with no Markdown marks.
    pub snippet: String,
    /// Byte ranges of `snippet` that match a word.
    pub ranges: Vec<(u32, u32)>,
    /// Higher is better.
    pub score: u32,
}

struct Section {
    page: &'static Page,
    heading: Option<&'static str>,
    text: &'static str,
    folded_text: String,
    folded_head: String,
}

fn sections() -> &'static [Section] {
    static SECTIONS: OnceLock<Vec<Section>> = OnceLock::new();
    SECTIONS.get_or_init(|| pages().iter().flat_map(split).collect())
}

fn split(page: &'static Page) -> Vec<Section> {
    let mut parts = Vec::new();
    let mut heading = None;
    let mut start = 0;
    for (line, offset) in page::lines(page.body) {
        if let Some((_, text)) = page::heading(line) {
            parts.push(section(page, heading, &page.body[start..offset]));
            heading = Some(text);
            start = offset + line.len();
        }
    }
    parts.push(section(page, heading, &page.body[start..]));
    parts
}

fn section(page: &'static Page, heading: Option<&'static str>, text: &'static str) -> Section {
    Section {
        page,
        heading,
        text,
        folded_text: text.to_ascii_lowercase(),
        folded_head: format!("{} {}", page.title, heading.unwrap_or("")).to_ascii_lowercase(),
    }
}

/// Parts of the guide that hold every word of `text`, the best first.
///
/// Case does not matter for the letters a to z. `limit` is at most [`LIMIT_MAX`].
#[must_use]
pub fn search(text: &str, limit: usize) -> Vec<Hit> {
    let words = words(text);
    if words.is_empty() || limit == 0 {
        return Vec::new();
    }
    let phrase = words.join(" ");
    let mut hits: Vec<Hit> = sections()
        .iter()
        .filter_map(|section| hit(section, &words, &phrase))
        .collect();
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.score));
    hits.truncate(limit.min(LIMIT_MAX));
    hits
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .take(WORDS_MAX)
        .map(|word| {
            let end = (0..=WORD_BYTES_MAX.min(word.len()))
                .rev()
                .find(|&end| word.is_char_boundary(end))
                .unwrap_or(0);
            word[..end].to_ascii_lowercase()
        })
        .collect()
}

fn hit(section: &Section, words: &[String], phrase: &str) -> Option<Hit> {
    let mut score = 0_u32;
    for word in words {
        let in_head = section.folded_head.contains(word.as_str());
        let in_text = section.folded_text.matches(word.as_str()).take(5).count();
        if !in_head && in_text == 0 {
            return None;
        }
        score += if in_head { 20 } else { 0 };
        score += u32::try_from(in_text).unwrap_or(5);
    }
    if section.folded_text.contains(phrase) || section.folded_head.contains(phrase) {
        score += 10;
    }
    let (snippet, ranges) = snippet(section, words);
    Some(Hit {
        slug: section.page.slug,
        page_title: section.page.title,
        heading: section.heading,
        anchor: section.heading.map(anchor),
        snippet,
        ranges,
        score,
    })
}

fn snippet(section: &Section, words: &[String]) -> (String, Vec<(u32, u32)>) {
    let line = section
        .text
        .lines()
        .map(plain)
        .find(|line| {
            let folded = line.to_ascii_lowercase();
            words.iter().any(|word| folded.contains(word.as_str()))
        })
        .unwrap_or_else(|| section.heading.unwrap_or(section.page.title).to_owned());
    let folded = line.to_ascii_lowercase();
    let first = words
        .iter()
        .filter_map(|word| folded.find(word.as_str()))
        .min()
        .unwrap_or(0);
    let start = boundary_down(&line, first.saturating_sub(SNIPPET_BYTES / 4));
    let end = boundary_down(&line, (start + SNIPPET_BYTES).min(line.len()));
    (
        line[start..end].to_owned(),
        ranges(&folded[start..end], words),
    )
}

fn boundary_down(text: &str, mut index: usize) -> usize {
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ranges(folded: &str, words: &[String]) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    for word in words {
        for (start, _) in folded.match_indices(word.as_str()).take(16) {
            let end = start + word.len();
            if let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) {
                found.push((start, end));
            }
        }
    }
    found.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (start, end) in found {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// A line without the marks of Markdown for code, bold and links.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("](") {
            rest = rest.find(')').map_or("", |end| &rest[end + 1..]);
        } else {
            if !matches!(c, '`' | '*' | '[') {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out.trim().to_owned()
}
