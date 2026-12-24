//! Highlighting of `.df` and ABL text in the editor.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::EditorState;
use gpui_kit::component::input::{
    FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Window};

/// The language name that the editor knows the highlighter by.
pub const LANGUAGE: &str = "df";
/// The language name of ABL programs.
pub const ABL: &str = "abl";

/// The tokens of a text, in order and apart, with their style names.
pub type Tokens = Vec<(Range<usize>, &'static str)>;

/// The most bytes that the highlighter reads. Text past it stays plain.
const TEXT_BYTES_MAX: usize = 4 * 1024 * 1024;

const TYPES: &[&str] = &[
    "character",
    "integer",
    "int64",
    "decimal",
    "logical",
    "date",
    "datetime",
    "datetime-tz",
    "raw",
    "recid",
    "rowid",
    "blob",
    "clob",
    "handle",
    "com-handle",
];

/// Makes a highlighter for the `.df` and ABL languages.
#[must_use]
pub fn factory() -> InputHighlighterFactory {
    Rc::new(|language: &str| {
        let tokenize: fn(&str) -> Tokens = match language {
            LANGUAGE => tokens,
            ABL => super::abl::tokens,
            _ => return None,
        };
        let highlighter = DfHighlighter {
            language: if language == ABL { ABL } else { LANGUAGE },
            tokenize,
            tokens: Vec::new(),
        };
        Some(Box::new(highlighter) as Box<dyn InputHighlighter>)
    })
}

struct DfHighlighter {
    language: &'static str,
    tokenize: fn(&str) -> Tokens,
    tokens: Tokens,
}

impl InputHighlighter for DfHighlighter {
    fn language(&self) -> SharedString {
        self.language.into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        let text = text.to_string();
        let end = floor_boundary(&text, TEXT_BYTES_MAX);
        self.tokens = (self.tokenize)(&text[..end]);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut runs = Vec::new();
        let mut at = range.start;
        let first = self
            .tokens
            .partition_point(|(token, _)| token.end <= range.start);
        for (token, name) in &self.tokens[first..] {
            if token.start >= range.end {
                break;
            }
            let start = token.start.max(at);
            let end = token.end.min(range.end);
            if start > at {
                runs.push((at..start, HighlightStyle::default()));
            }
            if end > start {
                runs.push((start..end, resolver.style(name).unwrap_or_default()));
                at = end;
            }
        }
        if at < range.end {
            runs.push((at..range.end, HighlightStyle::default()));
        }
        runs
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// The longest prefix of `text` that is at most `at` bytes.
#[must_use]
pub fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The tokens of `.df` text, in order and apart.
#[must_use]
pub fn tokens(text: &str) -> Tokens {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let (end, name) = match byte {
            b'"' => (string_end(bytes, at), Some("string")),
            b'?' => (at + 1, Some("constant")),
            b'0'..=b'9' => (word_end(bytes, at), Some("number")),
            b'a'..=b'z' | b'A'..=b'Z' => {
                let end = word_end(bytes, at);
                (end, word_kind(&text[at..end]))
            }
            _ => (at + 1, None),
        };
        assert!(end > at);
        if let Some(name) = name {
            tokens.push((at..end, name));
        }
        at = end;
    }
    tokens
}

fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while at < bytes.len() {
        if bytes[at] == b'"' {
            if bytes.get(at + 1) == Some(&b'"') {
                at += 2;
                continue;
            }
            return at + 1;
        }
        at += 1;
    }
    bytes.len()
}

fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start;
    while at < bytes.len()
        && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'-' || bytes[at] == b'_')
    {
        at += 1;
    }
    at.max(start + 1)
}

fn word_kind(word: &str) -> Option<&'static str> {
    if TYPES.contains(&word) {
        return Some("type");
    }
    if word == "yes" || word == "no" {
        return Some("boolean");
    }
    let upper = word.bytes().all(|b| !b.is_ascii_lowercase());
    upper.then_some("keyword")
}
