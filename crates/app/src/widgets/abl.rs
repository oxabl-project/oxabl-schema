//! The tokens of an ABL program, for highlighting.

use super::df_highlight::Tokens;

/// The deepest nesting of comments that the tokens follow.
const COMMENT_DEPTH_MAX: u32 = 64;

/// The tokens of ABL text, in order and apart.
#[must_use]
pub fn tokens(text: &str) -> Tokens {
    let bytes = text.as_bytes();
    let mut tokens = Tokens::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let (end, name) = match byte {
            b'/' if bytes.get(at + 1) == Some(&b'*') => (comment_end(bytes, at), Some("comment")),
            b'"' | b'\'' => (quote_end(bytes, at, byte), Some("string")),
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

fn comment_end(bytes: &[u8], start: usize) -> usize {
    let mut depth: u32 = 0;
    let mut at = start;
    while at + 1 < bytes.len() {
        match (bytes[at], bytes[at + 1]) {
            (b'/', b'*') => {
                depth = depth.saturating_add(1).min(COMMENT_DEPTH_MAX);
                at += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return at;
                }
            }
            _ => at += 1,
        }
    }
    bytes.len()
}

fn quote_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'~' => at += 2,
            byte if byte == quote => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start;
    while at < bytes.len()
        && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'-' | b'_' | b'.' | b':'))
    {
        at += 1;
    }
    while at > start + 1 && matches!(bytes[at - 1], b'.' | b':') {
        at -= 1;
    }
    at.max(start + 1)
}

fn word_kind(word: &str) -> Option<&'static str> {
    let lower = word.to_ascii_lowercase();
    if matches!(lower.as_str(), "yes" | "no" | "true" | "false") {
        return Some("boolean");
    }
    let letters = word.bytes().any(|b| b.is_ascii_uppercase());
    let upper = word.bytes().all(|b| !b.is_ascii_lowercase());
    (letters && upper && !word.contains('.')).then_some("keyword")
}
