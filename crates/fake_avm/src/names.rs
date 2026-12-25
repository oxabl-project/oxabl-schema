//! The names of the schema that an ABL program uses, so that a program that
//! names a table or a field that is not there fails, as it does on OpenEdge.

use std::collections::BTreeMap;

use crate::data::Database;

/// The most words of a program that the fake reads.
const WORDS_MAX: usize = 1_000_000;

fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '#' | '$' | '%' | '&' | '.')
}

/// The words of a program, without its comments and strings, in lower case.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    let mut word = String::new();
    let mut depth = 0usize;
    while let Some(ch) = chars.next() {
        if out.len() >= WORDS_MAX {
            break;
        }
        if depth > 0 {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                depth -= 1;
            } else if ch == '/' && chars.peek() == Some(&'*') {
                chars.next();
                depth += 1;
            }
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            depth = 1;
        } else if ch == '"' || ch == '\'' {
            while let Some(next) = chars.next() {
                if next == '~' {
                    chars.next();
                } else if next == ch {
                    break;
                }
            }
        } else if is_word(ch) {
            word.push(ch.to_ascii_lowercase());
            continue;
        }
        if !word.is_empty() {
            out.push(std::mem::take(&mut word).trim_end_matches('.').to_string());
        }
    }
    if !word.is_empty() {
        out.push(word.trim_end_matches('.').to_string());
    }
    out
}

/// The first name of the program that the schema lacks, with what it is.
pub fn unknown_name(database: &Database, text: &str) -> Option<String> {
    let words = words(text);
    let mut buffers: BTreeMap<String, String> = BTreeMap::new();
    for at in 0..words.len() {
        let window = |n: usize| words.get(at + n).map_or("", String::as_str);
        if window(0) == "define" && window(1) == "buffer" && window(3) == "for" {
            let table = window(4);
            if database.table(table).is_none() {
                return Some(format!("There is no table {table}."));
            }
            buffers.insert(window(2).to_string(), table.to_string());
        }
    }
    for word in &words {
        let Some((owner, field)) = word.split_once('.') else {
            continue;
        };
        let table = buffers.get(owner).map_or(owner, String::as_str);
        let Some(found) = database.table(table) else {
            continue;
        };
        let known = found
            .fields
            .iter()
            .any(|f| f.display_name.eq_ignore_ascii_case(field));
        if !known {
            return Some(format!(
                "There is no field {field} in {}.",
                found.display_name
            ));
        }
    }
    None
}
