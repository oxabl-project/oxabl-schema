use std::collections::BTreeSet;
use std::path::Path;

use oxabl_schema_docs::page;

/// The sections of `shortcuts.md` and the key context that each one lists.
const SECTIONS: [(&str, &str); 6] = [
    ("In the window", "Shell"),
    ("On the Schema screen", "SchemaScreen"),
    ("In lists and grids", "ListGrid"),
    (
        "In the field grid, the index list and the table list",
        "SchemaGrid",
    ),
    ("On the Data screen, the charts and the diagram", "DataGrid"),
    ("In the guide", "Guide"),
];

fn app_source(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../app/src")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn context(token: &str) -> &'static str {
    match token.trim() {
        "shell" | "Some(SHELL)" => "Shell",
        "schema" | "Some(SCHEMA)" => "SchemaScreen",
        "list" | "Some(LIST)" => "ListGrid",
        "grid" | "Some(GRID)" => "SchemaGrid",
        "data" | "Some(DATA)" => "DataGrid",
        "Some(\"Guide\")" => "Guide",
        other => {
            panic!("actions.rs binds a key in the context `{other}`, which this test does not know")
        }
    }
}

/// Every `KeyBinding::new("keys", Action, context)` of `actions.rs`.
fn bindings() -> BTreeSet<(String, String)> {
    let source = app_source("actions.rs");
    let mut found = BTreeSet::new();
    for call in source.split("KeyBinding::new(").skip(1) {
        let (keys, rest) = call
            .strip_prefix('"')
            .and_then(|call| call.split_once('"'))
            .unwrap_or_else(|| panic!("a binding without a key string: {call:.40}"));
        found.insert((context(last_argument(rest)).to_owned(), keys.to_owned()));
    }
    assert!(found.len() > 20, "found only {} bindings", found.len());
    found
}

/// The last argument of a call, from the text after its first argument.
fn last_argument(rest: &str) -> &str {
    let mut depth = 0_u32;
    let mut start = 0;
    let mut last = "";
    for (at, character) in rest.char_indices() {
        let argument = rest[start..at].trim();
        match character {
            '(' => depth += 1,
            ')' if depth == 0 => return if argument.is_empty() { last } else { argument },
            ')' => depth -= 1,
            ',' if depth == 0 => {
                if !argument.is_empty() {
                    last = argument;
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    panic!("a binding does not end: {rest:.40}")
}

/// `Ctrl+Shift+Z` as GPUI writes it: `ctrl-shift-z`.
fn gpui_keys(written: &str) -> String {
    let (modifiers, key) = match written.strip_suffix("++") {
        Some(modifiers) => (modifiers, "+"),
        None => written.rsplit_once('+').unwrap_or(("", written)),
    };
    let key = match key {
        "Esc" => "escape".to_owned(),
        "Page Up" => "pageup".to_owned(),
        "Page Down" => "pagedown".to_owned(),
        other => other.to_ascii_lowercase(),
    };
    modifiers
        .split('+')
        .filter(|modifier| !modifier.is_empty())
        .map(str::to_ascii_lowercase)
        .chain(std::iter::once(key))
        .collect::<Vec<_>>()
        .join("-")
}

/// Every key in the first column of the tables of the known sections.
fn documented() -> BTreeSet<(String, String)> {
    let shortcuts = page("shortcuts").unwrap_or_else(|| panic!("there is no page shortcuts"));
    let mut found = BTreeSet::new();
    let mut section = None;
    for line in shortcuts.body.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            section = SECTIONS
                .iter()
                .find(|(title, _)| *title == heading)
                .map(|&(_, context)| context);
            continue;
        }
        let Some(context) = section else { continue };
        let Some(cells) = line.strip_prefix("| ") else {
            continue;
        };
        let keys = cells.split(" | ").next().unwrap_or_default();
        for (at, piece) in keys.split('`').enumerate() {
            if at % 2 == 1 {
                found.insert((context.to_owned(), gpui_keys(piece)));
            }
        }
    }
    found
}

#[test]
fn the_shortcuts_page_lists_exactly_the_key_bindings_of_the_app() {
    let bound = bindings();
    let written = documented();
    let missing: Vec<_> = bound.difference(&written).collect();
    let extra: Vec<_> = written.difference(&bound).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "shortcuts.md does not list {missing:?}, and lists keys the app does not bind: {extra:?}"
    );
}

#[test]
fn every_screen_opens_a_page_of_the_guide() {
    let source = app_source("screens/mod.rs");
    let (_, body) = source
        .split_once("pub fn guide(self)")
        .unwrap_or_else(|| panic!("screens/mod.rs has no `fn guide`"));
    let body = body.split_once("\n    }\n").map_or(body, |(head, _)| head);
    let mut slugs = 0;
    for arm in body.split("=> \"").skip(1) {
        let slug = arm.split('"').next().unwrap();
        assert!(
            page(slug).is_some(),
            "Screen::guide names `{slug}`, which is no page"
        );
        slugs += 1;
    }
    assert!(slugs >= 8, "found only {slugs} screens");
}
