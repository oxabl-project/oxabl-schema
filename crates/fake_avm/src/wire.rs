//! Lines of the protocol, as the ABL program writes and reads them.

use std::io::Write;

/// The longest request line that the fake reads.
pub const LINE_BYTES_MAX: usize = 64 * 1024;

pub fn encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if (0x20..=0x7E).contains(&byte) && byte != b'%' {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

pub fn decode(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = bytes.get(at + 1..at + 3).and_then(|pair| {
            let text = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(text, 16).ok()
        });
        match (bytes[at], pair) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A value that may be unknown: `?`, or `=` and the text.
pub fn value(found: Option<&str>) -> String {
    found.map_or_else(|| "?".to_string(), |text| format!("={}", encode(text)))
}

/// A request: its kind and its decoded fields.
pub struct Request {
    pub kind: String,
    pub fields: Vec<String>,
}

impl Request {
    pub fn parse(line: &str) -> Option<Request> {
        let rest = line
            .strip_suffix('\r')
            .unwrap_or(line)
            .strip_prefix("OXS1\t")?;
        let mut parts = rest.split('\t');
        let kind = parts.next()?.to_string();
        Some(Request {
            kind,
            fields: parts.map(decode).collect(),
        })
    }

    pub fn field(&self, number: usize) -> &str {
        self.fields.get(number).map_or("", String::as_str)
    }
}

pub struct Out<W: Write> {
    pub writer: W,
    /// The wait before each line, as over a slow network.
    pub delay: std::time::Duration,
}

impl<W: Write> Out<W> {
    /// Writes a line of encoded fields. A broken output ends the fake.
    pub fn send(&mut self, kind: &str, fields: &[&str]) -> Result<(), ()> {
        let mut line = String::with_capacity(64);
        line.push_str("OXS1\t");
        line.push_str(kind);
        for field in fields {
            line.push('\t');
            line.push_str(field);
        }
        line.push('\n');
        self.raw(line.as_bytes())
    }

    pub fn raw(&mut self, bytes: &[u8]) -> Result<(), ()> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush())
            .map_err(|_| ())
    }

    pub fn refuse(&mut self, text: &str) -> Result<(), ()> {
        self.send("REFUSED", &[&encode(text)])
    }
}
