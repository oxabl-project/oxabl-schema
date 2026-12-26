/// The most bytes at the end of a `.df` that hold its trailer and what stands after it.
const TRAILER_BYTES_MAX: usize = 4096;

/// The trailer that ends a `.df`: a `.`, `PSC`, settings such as `cpstream=UTF-8`, a `.` and a
/// count. A person or a program may have changed it, so each part can be missing. The count is not
/// read: it is wrong in each file that a person edited, and a file that is cut short has no trailer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trailer {
    /// Where the trailer starts, in bytes.
    pub at: usize,
    /// The code page as the trailer names it.
    pub codepage: Option<String>,
}

impl Trailer {
    /// The last trailer of a text in any code page.
    #[must_use]
    pub fn find(bytes: &[u8]) -> Option<Trailer> {
        let lines = last_lines(bytes);
        let line = |place: usize| lines.get(place).map(|(_, line)| *line);
        let start = lines
            .iter()
            .rposition(|(_, line)| *line == b"PSC")
            .or_else(|| {
                let is_named = |line: &[u8]| line.starts_with(b"cpstream=");
                lines.iter().rposition(|(_, line)| is_named(line))
            })?;
        let settings = lines.get(start..).unwrap_or_default();
        let end = settings.iter().position(|(_, line)| *line == b".");
        let codepage = settings[..end.unwrap_or(settings.len())]
            .iter()
            .rev()
            .find_map(|(_, line)| line.strip_prefix(b"cpstream="))
            .map(|name| String::from_utf8_lossy(name).trim().to_owned())
            .filter(|name| !name.is_empty());
        let dotted = start
            .checked_sub(1)
            .filter(|before| line(*before) == Some(b"."));
        let (at, _) = lines.get(dotted.unwrap_or(start))?;
        Some(Trailer { at: *at, codepage })
    }
}

/// The whole lines at the end of `bytes`, each with its place and without the space at its end.
fn last_lines(bytes: &[u8]) -> Vec<(usize, &[u8])> {
    let start = bytes.len().saturating_sub(TRAILER_BYTES_MAX);
    let mut at = start;
    let mut lines = Vec::new();
    for line in bytes[start..].split(|byte| *byte == b'\n') {
        if at == 0 || bytes.get(at - 1) == Some(&b'\n') {
            lines.push((at, line.trim_ascii_end()));
        }
        at += line.len() + 1;
    }
    lines
}

/// A code page name that a trailer carries as it is, such as `UTF-8` or `ISO8859-15`.
pub(crate) fn is_codepage_name(name: &str) -> bool {
    const NAME_BYTES_MAX: usize = 64;
    !name.is_empty()
        && name.len() <= NAME_BYTES_MAX
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
}
