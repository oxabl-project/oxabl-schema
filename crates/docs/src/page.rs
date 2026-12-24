use std::sync::OnceLock;

/// One page of the guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The name of the page in a link, such as `versions`.
    pub slug: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    /// The place in reading order, from 1.
    pub order: u32,
    /// Markdown without the title.
    pub body: &'static str,
}

/// A heading of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 2 to 4.
    pub level: u8,
    pub text: &'static str,
    /// The name of the heading in a link, such as `fix`.
    pub anchor: String,
}

const SOURCES: [(&str, &str); 25] = [
    ("index", include_str!("../../../docs/book/index.md")),
    ("install", include_str!("../../../docs/book/install.md")),
    (
        "quick-start",
        include_str!("../../../docs/book/quick-start.md"),
    ),
    (
        "open-a-schema",
        include_str!("../../../docs/book/open-a-schema.md"),
    ),
    ("browse", include_str!("../../../docs/book/browse.md")),
    ("edit", include_str!("../../../docs/book/edit.md")),
    ("versions", include_str!("../../../docs/book/versions.md")),
    ("compare", include_str!("../../../docs/book/compare.md")),
    (
        "migrations",
        include_str!("../../../docs/book/migrations.md"),
    ),
    ("database", include_str!("../../../docs/book/database.md")),
    ("data", include_str!("../../../docs/book/data.md")),
    ("diagram", include_str!("../../../docs/book/diagram.md")),
    ("health", include_str!("../../../docs/book/health.md")),
    (
        "assistants",
        include_str!("../../../docs/book/assistants.md"),
    ),
    ("settings", include_str!("../../../docs/book/settings.md")),
    (
        "storage-areas",
        include_str!("../../../docs/book/storage-areas.md"),
    ),
    ("indexes", include_str!("../../../docs/book/indexes.md")),
    (
        "safe-migrations",
        include_str!("../../../docs/book/safe-migrations.md"),
    ),
    (
        "measurements",
        include_str!("../../../docs/book/measurements.md"),
    ),
    (
        "review-with-an-assistant",
        include_str!("../../../docs/book/review-with-an-assistant.md"),
    ),
    (
        "command-line",
        include_str!("../../../docs/book/command-line.md"),
    ),
    ("shortcuts", include_str!("../../../docs/book/shortcuts.md")),
    ("codes", include_str!("../../../docs/book/codes.md")),
    ("files", include_str!("../../../docs/book/files.md")),
    (
        "troubleshooting",
        include_str!("../../../docs/book/troubleshooting.md"),
    ),
];

/// Every page, in reading order.
///
/// A body leaves out the pictures of the page: the app and the assistants
/// read the text, and the docs site shows the pictures.
///
/// # Panics
///
/// When a page of the book has no valid front matter. A test of this crate
/// catches that before a release.
#[must_use]
pub fn pages() -> &'static [Page] {
    static BODIES: OnceLock<Vec<String>> = OnceLock::new();
    static PAGES: OnceLock<Vec<Page>> = OnceLock::new();
    let bodies = BODIES.get_or_init(|| {
        SOURCES
            .iter()
            .map(|&(slug, text)| without_pictures(parse(slug, text).body))
            .collect()
    });
    PAGES.get_or_init(|| {
        SOURCES
            .iter()
            .zip(bodies)
            .map(|(&(slug, text), body)| Page {
                body: body.as_str(),
                ..parse(slug, text)
            })
            .collect()
    })
}

/// The body of a page with its pictures.
pub(crate) fn source(slug: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|&&(name, _)| name == slug)
        .map(|&(name, text)| parse(name, text).body)
}

/// The text and the path of a picture, a line that reads `![text](path)`.
pub(crate) fn picture(line: &str) -> Option<(&str, &str)> {
    let (text, path) = line.trim().strip_prefix("![")?.split_once("](")?;
    let path = path.strip_suffix(')')?;
    (!path.contains([' ', '(', ')'])).then_some((text, path))
}

fn without_pictures(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut skip_blank = false;
    for line in body.split_inclusive('\n') {
        if picture(line).is_some() {
            skip_blank = true;
            continue;
        }
        if skip_blank && line.trim().is_empty() {
            skip_blank = false;
            continue;
        }
        skip_blank = false;
        out.push_str(line);
    }
    out
}

/// The page with this slug.
#[must_use]
pub fn page(slug: &str) -> Option<&'static Page> {
    pages().iter().find(|page| page.slug == slug)
}

fn parse(slug: &'static str, text: &'static str) -> Page {
    let mut title = None;
    let mut summary = None;
    let mut order = None;
    let mut rest = text;
    let mut line = next_line(&mut rest);
    assert!(line == "---", "{slug}: the page starts with ---");
    loop {
        line = next_line(&mut rest);
        assert!(
            !rest.is_empty() || line == "---",
            "{slug}: front matter does not end"
        );
        if line == "---" {
            break;
        }
        let (key, value) = line
            .split_once(':')
            .unwrap_or_else(|| panic!("{slug}: front matter line `{line}` has no colon"));
        let value = value.trim();
        match key {
            "title" => title = Some(value),
            "summary" => summary = Some(value),
            "order" => order = value.parse::<u32>().ok(),
            _ => panic!("{slug}: unknown front matter key `{key}`"),
        }
    }
    let field = |name: &str, value: Option<&'static str>| -> &'static str {
        value
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| panic!("{slug}: front matter has no {name}"))
    };
    Page {
        slug,
        title: field("title", title),
        summary: field("summary", summary),
        order: order.unwrap_or_else(|| panic!("{slug}: front matter has no order")),
        body: rest.trim_start_matches(['\r', '\n']),
    }
}

fn next_line<'t>(rest: &mut &'t str) -> &'t str {
    let (line, tail) = rest.split_once('\n').unwrap_or((rest, ""));
    *rest = tail;
    line.trim_end_matches('\r')
}

impl Page {
    /// The headings of the body, in order. Lines in a code block are not headings.
    #[must_use]
    pub fn headings(&self) -> Vec<Heading> {
        let mut found = Vec::new();
        for (line, _) in lines(self.body) {
            if let Some((level, text)) = heading(line) {
                found.push(Heading {
                    level,
                    text,
                    anchor: anchor(text),
                });
            }
        }
        found
    }
}

/// The lines of `text` outside code blocks, each with its byte offset.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = (&str, usize)> {
    let mut fenced = false;
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |raw| {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            return None;
        }
        (!fenced).then_some((line, start))
    })
}

pub(crate) fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
    let text = line.get(hashes..)?.strip_prefix(' ')?.trim();
    let level = u8::try_from(hashes).ok()?;
    ((2..=4).contains(&level) && !text.is_empty()).then_some((level, text))
}

/// The id that a web page gives a heading: lower case, spaces as hyphens, no marks.
pub(crate) fn anchor(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}
