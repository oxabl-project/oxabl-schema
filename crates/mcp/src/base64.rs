//! The Base64 form of header values: `=?base64?…?=`.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const PREFIX: &str = "=?base64?";
const SUFFIX: &str = "?=";

/// The value of a header, decoded when it has the Base64 form.
pub fn header_value(value: &str) -> Option<String> {
    let Some(inner) = value
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
    else {
        return Some(value.to_string());
    };
    String::from_utf8(decode(inner)?).ok()
}

/// A header value for `text`, in the Base64 form when it is not plain ASCII.
pub fn to_header_value(text: &str) -> String {
    let plain = !text.is_empty()
        && text.bytes().all(|byte| (0x20..0x7f).contains(&byte))
        && text.trim() == text
        && !(text.starts_with(PREFIX) && text.ends_with(SUFFIX));
    if plain {
        return text.to_string();
    }
    format!("{PREFIX}{}{SUFFIX}", encode(text.as_bytes()))
}

fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let mut word = [0_u8; 3];
        word[..group.len()].copy_from_slice(group);
        let bits = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
        for index in 0..4 {
            if index <= group.len() {
                let six = (bits >> (18 - 6 * index)) & 0x3f;
                text.push(char::from(ALPHABET[usize::try_from(six).unwrap_or(0)]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let mut bits: u32 = 0;
    let mut count: u32 = 0;
    for byte in text.bytes() {
        let position = ALPHABET.iter().position(|letter| *letter == byte)?;
        bits = (bits << 6) | u32::try_from(position).ok()?;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from((bits >> count) & 0xff).ok()?);
        }
    }
    Some(bytes)
}
