use encoding_rs::Encoding;
use oxabl_schema_api::{Failure, FailureKind};
use oxabl_schema_image::Trailer;

/// The text of a `.df` file, and how it was read.
pub struct Decoded {
    pub text: String,
    /// The code page that the trailer names, or the one that the bytes fit.
    pub codepage: String,
    /// What a person should know when the trailer or the name in it is missing.
    pub guessed: Option<String>,
}

/// Reads the text of a `.df` file in the code page that its trailer names. Without a name it is
/// UTF-8 when the bytes are, and 1252 when they are not.
///
/// # Errors
///
/// A [`Failure`] when the file is empty, the code page is not known or the bytes do not fit it.
pub fn decode(bytes: &[u8]) -> Result<Decoded, Failure> {
    if bytes.trim_ascii().is_empty() {
        return Err(Failure::new(FailureKind::Invalid, "The file is empty."));
    }
    let trailer = Trailer::find(bytes);
    let why = match trailer {
        Some(_) => "The end of the file names no code page.",
        None => "The file has no trailer at its end, so a part of it can be missing.",
    };
    if let Some(name) = trailer.and_then(|trailer| trailer.codepage) {
        return Ok(Decoded {
            text: decode_as(bytes, &name)?,
            codepage: name,
            guessed: None,
        });
    }
    let (text, codepage) = match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_string(), "UTF-8"),
        Err(_) => {
            let (text, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
            (text.into_owned(), "1252")
        }
    };
    Ok(Decoded {
        text,
        codepage: codepage.to_string(),
        guessed: Some(format!("{why} Its text was read as {codepage}.")),
    })
}

fn decode_as(bytes: &[u8], name: &str) -> Result<String, Failure> {
    if is_ibm850(name) {
        return Ok(bytes.iter().map(|byte| ibm850_char(*byte)).collect());
    }
    if oxabl_schema_link::is_latin1(name) {
        return Ok(bytes.iter().map(|byte| char::from(*byte)).collect());
    }
    let (text, had_errors) = encoding(name)?.decode_without_bom_handling(bytes);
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
    let trailer = Trailer::find(text.as_bytes());
    let Some((at, name)) = trailer.and_then(|trailer| Some((trailer.at, trailer.codepage?))) else {
        return Ok(text.as_bytes().to_vec());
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

/// The first character of `text` that the code page `name` cannot hold. A code page that the
/// app does not know holds everything here: nothing can be said of it.
pub fn first_unwritable(text: &str, name: &str) -> Option<char> {
    let known = is_ibm850(name) || oxabl_schema_link::is_latin1(name) || encoding(name).is_ok();
    if !known || encode(text, Some(name)).is_ok() {
        return None;
    }
    let mut buffer = [0u8; 4];
    text.chars()
        .find(|c| encode(c.encode_utf8(&mut buffer), Some(name)).is_err())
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
