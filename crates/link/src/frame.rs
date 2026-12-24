//! Lines of the protocol: `OXS1`, a kind and percent-encoded fields, joined by tabs.

pub const PREFIX: &[u8] = b"OXS1\t";

/// The longest line, in bytes, without its line end.
pub const LINE_BYTES_MAX: usize = 64 * 1024;

/// The most fields of one line.
const FIELDS_MAX: usize = 64;

/// Percent-encodes `%`, tab, line ends and every byte outside `0x20..=0x7E`.
pub fn encode(out: &mut Vec<u8>, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        if (0x20..=0x7E).contains(&byte) && byte != b'%' {
            out.push(byte);
        } else {
            out.extend_from_slice(&[
                b'%',
                HEX[usize::from(byte >> 4)],
                HEX[usize::from(byte & 15)],
            ]);
        }
    }
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// Reverses [`encode`].
pub fn decode(field: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(field.len());
    let mut at = 0;
    while at < field.len() {
        match field[at] {
            b'%' => {
                let high = hex(*field.get(at + 1)?)?;
                let low = hex(*field.get(at + 2)?)?;
                out.push(high << 4 | low);
                at += 3;
            }
            byte if (0x20..=0x7E).contains(&byte) => {
                out.push(byte);
                at += 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: String,
    pub fields: Vec<String>,
}

impl Frame {
    /// Reads a line without its line end. `None` when it is not a frame.
    pub fn parse(line: &[u8]) -> Option<Frame> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let rest = line.strip_prefix(PREFIX)?;
        let mut parts = rest.split(|byte| *byte == b'\t');
        let kind = parts.next()?;
        if kind.is_empty() || !kind.iter().all(u8::is_ascii_uppercase) {
            return None;
        }
        let mut fields = Vec::new();
        for part in parts {
            if fields.len() == FIELDS_MAX {
                return None;
            }
            let bytes = decode(part)?;
            fields
                .push(String::from_utf8(bytes).unwrap_or_else(|error| {
                    String::from_utf8_lossy(error.as_bytes()).into_owned()
                }));
        }
        Some(Frame {
            kind: String::from_utf8_lossy(kind).into_owned(),
            fields,
        })
    }

    #[must_use]
    pub fn field(&self, number: usize) -> &str {
        self.fields.get(number).map_or("", String::as_str)
    }
}

/// One line with its line end.
pub fn line(kind: &str, fields: &[&str]) -> Vec<u8> {
    assert!(!kind.is_empty() && kind.bytes().all(|byte| byte.is_ascii_uppercase()));
    let mut out = Vec::with_capacity(PREFIX.len() + kind.len() + 1);
    out.extend_from_slice(PREFIX);
    out.extend_from_slice(kind.as_bytes());
    for field in fields {
        out.push(b'\t');
        encode(&mut out, field.as_bytes());
    }
    out.push(b'\n');
    out
}
