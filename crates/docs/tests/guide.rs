use std::collections::HashSet;
use std::path::Path;

use oxabl_schema_docs::{
    LIMIT_MAX, check_markdown, export, page, pages, pictures, pictures_folder, resolve, search,
};

fn links(body: &str) -> Vec<&str> {
    body.split("](")
        .skip(1)
        .filter_map(|tail| tail.split_once(')').map(|(href, _)| href))
        .collect()
}

#[test]
fn every_file_of_the_book_is_a_page_and_the_other_way_round() {
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/book");
    let mut files: Vec<String> = std::fs::read_dir(book)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".md").map(str::to_owned)
        })
        .collect();
    let mut slugs: Vec<String> = pages().iter().map(|page| page.slug.to_owned()).collect();
    files.sort();
    slugs.sort();
    assert_eq!(files, slugs);
}

#[test]
fn pages_are_in_order_and_described() {
    let mut summaries = HashSet::new();
    for (index, page) in pages().iter().enumerate() {
        assert_eq!(page.order as usize, index + 1, "{}", page.slug);
        assert!(!page.title.is_empty(), "{}", page.slug);
        let length = page.summary.chars().count();
        assert!(
            (50..=160).contains(&length),
            "{}: summary of {length} characters",
            page.slug
        );
        assert!(
            summaries.insert(page.summary),
            "{}: summary repeats",
            page.slug
        );
        check_markdown(page.body).unwrap_or_else(|fault| panic!("{}: {fault}", page.slug));
        let headings = page.headings();
        let anchors: HashSet<_> = headings.iter().map(|heading| &heading.anchor).collect();
        assert_eq!(
            anchors.len(),
            headings.len(),
            "{}: a heading repeats",
            page.slug
        );
    }
}

#[test]
fn links_between_pages_resolve() {
    for page in pages() {
        for href in links(page.body) {
            if href.starts_with("https://") {
                continue;
            }
            let (target, anchor) =
                resolve(href).unwrap_or_else(|| panic!("{}: bad link {href}", page.slug));
            if let Some(anchor) = anchor {
                assert!(
                    target
                        .headings()
                        .iter()
                        .any(|heading| heading.anchor == anchor),
                    "{}: {href} names no heading",
                    page.slug,
                );
            }
        }
    }
}

#[test]
fn the_welcome_page_links_to_every_other_page() {
    let welcome = page("index").unwrap();
    let linked: HashSet<_> = links(welcome.body)
        .into_iter()
        .filter_map(|href| resolve(href).map(|(page, _)| page.slug))
        .collect();
    for page in pages().iter().filter(|page| page.slug != "index") {
        assert!(linked.contains(page.slug), "{} is not linked", page.slug);
    }
}

#[test]
fn export_writes_one_mdx_file_for_each_page_with_site_links() {
    let directory = tempfile::tempdir().unwrap();
    let written = export(directory.path()).unwrap();
    assert_eq!(written.len(), pages().len());
    for path in written {
        let text = std::fs::read_to_string(&path).unwrap();
        let (front, body) = text
            .strip_prefix("---\n")
            .unwrap()
            .split_once("\n---\n\n")
            .unwrap();
        assert!(front.starts_with("title: \""));
        assert!(front.contains("\ndescription: \""));
        assert!(front.contains("\nsidebar:\n  order: "));
        assert!(
            !body.contains(".md)") && !body.contains(".md#"),
            "{}",
            path.display()
        );
        for href in links(body) {
            if let Some(site) = href.strip_prefix("/schema/") {
                let slug = site.split('#').next().unwrap().trim_end_matches('/');
                let slug = if slug.is_empty() { "index" } else { slug };
                assert!(page(slug).is_some(), "{href}");
            }
        }
    }
    let quick = std::fs::read_to_string(directory.path().join("index.mdx")).unwrap();
    assert!(quick.contains("](/schema/quick-start/)"));
}

#[test]
fn markdown_that_mdx_would_read_as_code_is_refused() {
    assert!(check_markdown("Use `{program}` here.\n").is_ok());
    assert!(check_markdown("```\n{ and < in a block }\n```\n").is_ok());
    assert!(check_markdown("Use {program} here.\n").is_err());
    assert!(check_markdown("A <tag> here.\n").is_err());
    assert!(check_markdown("# Title\n").is_err());
    assert!(check_markdown("Open `code\n").is_err());
}

#[test]
fn search_finds_the_page_and_marks_the_words() {
    let hits = search("undo REDO", 10);
    assert!(!hits.is_empty());
    assert_eq!(hits[0].slug, "edit");
    let first = &hits[0];
    for &(start, end) in &first.ranges {
        let word = first.snippet[start as usize..end as usize].to_ascii_lowercase();
        assert!(word == "undo" || word == "redo", "{word}");
    }
    assert!(!first.ranges.is_empty());
}

#[test]
fn search_is_bounded() {
    assert!(search("", 10).is_empty());
    assert!(search("   ", 10).is_empty());
    assert!(search("zzzzqqqq", 10).is_empty());
    assert!(search("the", 0).is_empty());
    assert!(search("the", 1000).len() <= LIMIT_MAX);
    assert_eq!(search("the", 3).len(), 3);
    let long = "é".repeat(10_000);
    assert!(search(&long, 10).is_empty());
}

#[test]
fn every_picture_is_there_and_small() {
    let named = pictures();
    assert!(!named.is_empty());
    for picture in &named {
        if let Some(name) = picture.strip_suffix("-light.png") {
            let twin = format!("{name}-dark.png");
            assert!(named.contains(&twin), "{picture} has no {twin}");
        }
        let file = picture.strip_prefix("images/").unwrap();
        let bytes = std::fs::metadata(pictures_folder().join(file))
            .unwrap_or_else(|error| panic!("{picture}: {error}"))
            .len();
        assert!(bytes <= 160_000, "{picture} has {bytes} bytes");
    }
    for entry in std::fs::read_dir(pictures_folder()).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(
            named.contains(&format!("images/{name}")),
            "no page shows images/{name}"
        );
    }
    for page in pages() {
        assert!(
            !page.body.contains("!["),
            "{}: a picture is left in the body",
            page.slug
        );
    }
    let directory = tempfile::tempdir().unwrap();
    export(directory.path()).unwrap();
    let welcome = std::fs::read_to_string(directory.path().join("index.mdx")).unwrap();
    assert!(welcome.contains("](./images/schema-light.png)"));
    assert!(welcome.contains("](./images/schema-dark.png)"));
    assert!(directory.path().join("images/schema-dark.png").is_file());
}
