use std::io;
use std::path::{Path, PathBuf};

use crate::page::{Page, lines, pages, picture, source};

/// The folder of the guide on the docs site.
pub const SITE_PATH: &str = "/schema/";

/// The page and the heading that a link of the guide names.
///
/// A link between pages reads `slug.md` or `slug.md#heading`. Any other link
/// gives `None`.
#[must_use]
pub fn resolve(href: &str) -> Option<(&'static Page, Option<&str>)> {
    let (file, anchor) = match href.split_once('#') {
        Some((file, anchor)) => (file, Some(anchor)),
        None => (href, None),
    };
    let slug = file.strip_suffix(".md")?;
    let page = crate::page(slug)?;
    Some((page, anchor))
}

/// Why `text` is not valid in both the app and an MDX page, if it is not.
///
/// A brace or an angle bracket outside code starts code in MDX. A heading of
/// the first level repeats the title.
///
/// # Errors
///
/// The first fault, with its line.
pub fn check_markdown(text: &str) -> Result<(), String> {
    for (line, offset) in lines(text) {
        let number = text[..offset].matches('\n').count() + 1;
        if line.starts_with("# ") {
            return Err(format!("line {number}: a heading of the first level"));
        }
        let mut code = false;
        for c in line.chars() {
            match c {
                '`' => code = !code,
                '{' | '}' | '<' if !code => {
                    return Err(format!("line {number}: `{c}` outside code"));
                }
                _ => {}
            }
        }
        if code {
            return Err(format!("line {number}: a code mark is not closed"));
        }
    }
    Ok(())
}

/// The page as an MDX file of the docs site.
#[must_use]
pub fn mdx(page: &Page) -> String {
    let (title, label) = if page.slug == "index" {
        ("oxabl schema", Some("Overview"))
    } else {
        (page.title, None)
    };
    let label = label.map_or(String::new(), |label| format!("  label: {label}\n"));
    let mut out = format!(
        "---\ntitle: {}\ndescription: {}\nsidebar:\n  order: {}\n{label}---\n\n",
        quote(title),
        quote(page.summary),
        page.order,
    );
    let body = source(page.slug).unwrap_or(page.body);
    out.push_str(&site_pictures(&site_links(&body.replace("\r\n", "\n"))));
    out
}

/// The folder of the pictures of the guide, in the source tree.
#[must_use]
pub fn pictures_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/book/images")
}

/// The pictures that the pages name, each as `images/name.png`, and the dark
/// twin `name-dark.png` of each `name-light.png` that has one.
#[must_use]
pub fn pictures() -> Vec<String> {
    let mut found = Vec::new();
    for page in pages() {
        let body = source(page.slug).unwrap_or(page.body);
        for (line, _) in lines(body) {
            let Some((_, path)) = picture(line) else {
                continue;
            };
            for path in [Some(path.to_owned()), dark_twin(path)]
                .into_iter()
                .flatten()
            {
                if !found.contains(&path) {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn dark_twin(path: &str) -> Option<String> {
    let twin = format!("{}-dark.png", path.strip_suffix("-light.png")?);
    let file = twin.strip_prefix("images/")?;
    pictures_folder().join(file).is_file().then_some(twin)
}

/// A picture as the docs site shows it: a light one and its dark twin, and
/// the site shows the one of its theme.
fn site_pictures(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 256);
    for line in body.split_inclusive('\n') {
        let Some((text, path)) = picture(line) else {
            out.push_str(line);
            continue;
        };
        out.push_str(&format!("![{text}](./{path})\n"));
        if let Some(twin) = dark_twin(path) {
            out.push_str(&format!("![{text}](./{twin})\n"));
        }
    }
    out
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn site_links(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 64);
    let mut rest = body;
    while let Some(start) = rest.find("](") {
        let (head, tail) = rest.split_at(start + 2);
        out.push_str(head);
        let end = tail.find(')').unwrap_or(tail.len());
        match resolve(&tail[..end]) {
            Some((page, anchor)) => out.push_str(&site_path(page, anchor)),
            None => out.push_str(&tail[..end]),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn site_path(page: &Page, anchor: Option<&str>) -> String {
    let mut path = SITE_PATH.to_owned();
    if page.slug != "index" {
        path.push_str(page.slug);
        path.push('/');
    }
    if let Some(anchor) = anchor {
        path.push('#');
        path.push_str(anchor);
    }
    path
}

/// Writes the guide as `.mdx` files, one for each page, in `directory`, and
/// its pictures in `directory/images`.
///
/// The page `index` is `index.mdx`. Files that are not pages stay as they are.
///
/// # Errors
///
/// A page that is not valid MDX, or the error of the file system.
pub fn export(directory: &Path) -> io::Result<Vec<PathBuf>> {
    for page in pages() {
        check_markdown(source(page.slug).unwrap_or(page.body)).map_err(|fault| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {fault}", page.slug),
            )
        })?;
    }
    std::fs::create_dir_all(directory.join("images"))?;
    let mut written = Vec::with_capacity(pages().len());
    for page in pages() {
        let path = directory.join(format!("{}.mdx", page.slug));
        std::fs::write(&path, mdx(page))?;
        written.push(path);
    }
    for picture in pictures() {
        let file = picture.strip_prefix("images/").unwrap_or(&picture);
        std::fs::copy(pictures_folder().join(file), directory.join(&picture))?;
    }
    Ok(written)
}
