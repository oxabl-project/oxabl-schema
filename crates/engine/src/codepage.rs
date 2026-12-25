use encoding_rs::Encoding;
use oxabl_schema_api::{Failure, FailureKind};

const TRAILER_BYTES_MAX: usize = 1024;

/// The code page that the trailer of `bytes` names, as written there.
#[must_use]
pub fn named(bytes: &[u8]) -> Option<String> {
    let start = bytes.len().saturating_sub(TRAILER_BYTES_MAX);
    let tail = String::from_utf8_lossy(&bytes[start..]);
    let line = tail
        .lines()
        .rev()
        .find(|line| line.starts_with("cpstream="))?;
    let name = line.trim_start_matches("cpstream=").trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Reads the text of a `.df` file in the code page that its trailer names.
///
/// # Errors
///
/// A [`Failure`] when the code page is not known or the bytes do not fit it.
pub fn decode(bytes: &[u8]) -> Result<String, Failure> {
    let Some(name) = named(bytes) else {
        return match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => Ok(encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()),
        };
    };
    if is_ibm850(&name) {
        return Ok(bytes.iter().map(|byte| ibm850_char(*byte)).collect());
    }
    if oxabl_schema_link::is_latin1(&name) {
        return Ok(bytes.iter().map(|byte| char::from(*byte)).collect());
    }
    let encoding = encoding(&name)?;
    let (text, had_errors) = encoding.decode_without_bom_handling(bytes);
    if had_errors {
        return Err(Failure::new(
            FailureKind::Invalid,
            format!("The file has bytes that are not {name}."),
        ));
    }
    Ok(text.into_owned())
}

/// Writes a `.df` text in the code page that its trailer names, with the count
/// of the trailer for those bytes rather than for the UTF-8 text.
///
/// # Errors
///
/// A [`Failure`] when the code page is not known or lacks a character.
pub fn encode_df(text: &str) -> Result<Vec<u8>, Failure> {
    let Some(name) = named(text.as_bytes()) else {
        return Ok(text.as_bytes().to_vec());
    };
    let Some(at) = text.rfind("\n.\nPSC\n").map(|at| at + 1) else {
        return encode(text, Some(&name));
    };
    let mut bytes = encode(&text[..at], Some(&name))?;
    let count = bytes.len().saturating_add(2);
    bytes.extend_from_slice(format!(".\nPSC\ncpstream={name}\n.\n{count:010}\n").as_bytes());
    Ok(bytes)
}

/// Writes `text` in the code page `name`; UTF-8 when there is none.
///
/// # Errors
///
/// A [`Failure`] when the code page is not known or lacks a character.
pub fn encode(text: &str, name: Option<&str>) -> Result<Vec<u8>, Failure> {
    let Some(name) = name else {
        return Ok(text.as_bytes().to_vec());
    };
    if is_ibm850(name) {
        return text.chars().map(|c| ibm850_byte(c, name)).collect();
    }
    if oxabl_schema_link::is_latin1(name) {
        return oxabl_schema_link::latin1(text).map_err(|c| {
            Failure::new(
                FailureKind::Invalid,
                format!(
                    "The character {} cannot be written in {name}.",
                    oxabl_schema_link::describe(c)
                ),
            )
        });
    }
    let encoding = encoding(name)?;
    if encoding == encoding_rs::UTF_8 {
        return Ok(text.as_bytes().to_vec());
    }
    let (bytes, _, had_errors) = encoding.encode(text);
    if had_errors {
        return Err(Failure::new(
            FailureKind::Invalid,
            format!("Some text cannot be written in {name}."),
        ));
    }
    Ok(bytes.into_owned())
}

fn encoding(name: &str) -> Result<&'static Encoding, Failure> {
    let lower = name.to_ascii_lowercase();
    let label = match lower.as_str() {
        "iso8859-1" => "iso-8859-1".to_string(),
        "iso8859-15" => "iso-8859-15".to_string(),
        "big-5" => "big5".to_string(),
        "1250" | "1251" | "1252" | "1253" | "1254" | "1255" | "1256" | "1257" | "1258" => {
            format!("windows-{lower}")
        }
        _ => lower.replace("iso8859", "iso-8859"),
    };
    Encoding::for_label(label.as_bytes()).ok_or_else(|| {
        Failure::new(
            FailureKind::Invalid,
            format!("The code page {name} is not supported."),
        )
    })
}

fn is_ibm850(name: &str) -> bool {
    name.eq_ignore_ascii_case("ibm850") || name == "850"
}

fn ibm850_char(byte: u8) -> char {
    oxabl_schema_link::ibm850_char(byte)
}

fn ibm850_byte(c: char, name: &str) -> Result<u8, Failure> {
    oxabl_schema_link::ibm850_byte(c).ok_or_else(|| unwritable(name))
}

fn unwritable(name: &str) -> Failure {
    Failure::new(
        FailureKind::Invalid,
        format!("Some text cannot be written in {name}."),
    )
}
