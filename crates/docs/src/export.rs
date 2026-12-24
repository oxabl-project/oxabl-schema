use std::io;
use std::path::{Path, PathBuf};

use crate::page::{Page, lines, pages};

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
        ("Schema", Some("Overview"))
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
    out.push_str(&site_links(&page.body.replace("\r\n", "\n")));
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

/// Writes the guide as `.mdx` files, one for each page, in `directory`.
///
/// The page `index` is `index.mdx`. Files that are not pages stay as they are.
///
/// # Errors
///
/// A page that is not valid MDX, or the error of the file system.
pub fn export(directory: &Path) -> io::Result<Vec<PathBuf>> {
    for page in pages() {
        check_markdown(page.body).map_err(|fault| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {fault}", page.slug),
            )
        })?;
    }
    std::fs::create_dir_all(directory)?;
    let mut written = Vec::with_capacity(pages().len());
    for page in pages() {
        let path = directory.join(format!("{}.mdx", page.slug));
        std::fs::write(&path, mdx(page))?;
        written.push(path);
    }
    Ok(written)
}
