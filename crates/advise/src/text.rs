pub(crate) const DATE: u32 = 1;
pub(crate) const NUMBER_TYPE: u32 = 1 << 1;
pub(crate) const TEXT: u32 = 1 << 2;
pub(crate) const PASSWORD: u32 = 1 << 3;
pub(crate) const TOKEN: u32 = 1 << 4;
pub(crate) const API: u32 = 1 << 5;
pub(crate) const KEY: u32 = 1 << 6;
pub(crate) const PRIVATE: u32 = 1 << 7;
pub(crate) const CARD_WORD: u32 = 1 << 8;
pub(crate) const CARD: u32 = 1 << 9;
pub(crate) const CREDIT: u32 = 1 << 10;
pub(crate) const COUNT_WORD: u32 = 1 << 11;
pub(crate) const TAX_WORD: u32 = 1 << 12;
pub(crate) const TAX: u32 = 1 << 13;

const WORD_BYTES_MAX: usize = 16;

/// What the words of a name suggest, as a set of the bits above.
pub(crate) fn name_bits(name: &str) -> u32 {
    let mut bits = 0;
    for word in word_slices(name) {
        bits |= word_bits(word);
    }
    bits
}

fn word_bits(word: &str) -> u32 {
    let mut buffer = [0_u8; WORD_BYTES_MAX];
    let Some(target) = buffer.get_mut(..word.len()) else {
        return 0;
    };
    target.copy_from_slice(word.as_bytes());
    target.make_ascii_lowercase();
    let Ok(lower) = std::str::from_utf8(target) else {
        return 0;
    };
    match lower {
        "date" | "dt" | "datetime" | "timestamp" | "dob" => DATE,
        "amount" | "amt" | "qty" | "quantity" | "price" | "cost" | "total" | "balance" | "rate"
        | "percent" | "pct" => NUMBER_TYPE,
        "description" | "desc" | "comment" | "comments" | "note" | "notes" | "remark"
        | "remarks" | "memo" | "text" | "summary" => TEXT,
        "password" | "passwd" | "pwd" | "passphrase" | "secret" => PASSWORD,
        "token" => TOKEN,
        "api" => API,
        "key" => KEY,
        "private" => PRIVATE,
        "creditcard" | "cardnumber" | "cardnum" | "cardno" | "ccnum" | "ccnumber" => CARD_WORD,
        "card" | "cc" => CARD,
        "credit" => CREDIT,
        "num" | "no" | "number" | "nbr" | "id" => COUNT_WORD,
        "ssn" | "taxid" | "taxnum" | "taxno" | "vatno" | "vatnum" => TAX_WORD,
        "tax" | "vat" => TAX,
        _ => 0,
    }
}

/// The words of a name, split at separators and at changes of case.
pub(crate) fn word_slices(name: &str) -> impl Iterator<Item = &str> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = name.get(at..)?;
        let skipped = rest.len()
            - rest
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len();
        let start = at + skipped;
        let tail = name.get(start..)?;
        if tail.is_empty() {
            return None;
        }
        let mut end = tail.len();
        let mut before: Option<char> = None;
        for (offset, c) in tail.char_indices() {
            let after = tail[offset + c.len_utf8()..].chars().next();
            let boundary = !c.is_alphanumeric()
                || before.is_some_and(|b| {
                    c.is_uppercase()
                        && (b.is_lowercase()
                            || b.is_ascii_digit()
                            || (b.is_uppercase() && after.is_some_and(char::is_lowercase)))
                });
            if boundary && offset > 0 {
                end = offset;
                break;
            }
            before = Some(c);
        }
        at = start + end;
        tail.get(..end)
    })
}

/// The name in lower case with only letters and digits.
pub(crate) fn squash(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    let percent = u128::from(part) * 100 / u128::from(whole);
    u64::try_from(percent).unwrap_or(u64::MAX)
}

/// A list of names for a sentence: at most three, then a count of the rest.
pub(crate) fn list(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let shown = names
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().checked_sub(SHOWN) {
        Some(rest) if rest > 0 => format!("{shown} and {rest} more"),
        _ => shown,
    }
}

pub(crate) fn noun(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// "3 of 40 tables, such as A, B and C".
pub(crate) fn some_of(names: &[String], total: usize, what: &str) -> String {
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    let tail = match shown.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_string(),
        None => String::new(),
    };
    format!("{} of {total} {what}, such as {tail}", names.len())
}

/// `1 index` or `3 indexes`.
pub(crate) fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}
