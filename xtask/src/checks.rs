//! Checks that read the checkout. Each gives the text for its log: `Ok` when it passes.

use crate::Context;
use crate::workspace::{APP, Workspace};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub type Outcome = Result<String, String>;

const FILE_COUNT_MAX: usize = 20_000;
const FILE_SIZE_MAX: u64 = 4 * 1024 * 1024;
const PROBLEM_COUNT_MAX: usize = 200;
/// Crates that only the GUI may pull in: the rest of the app runs on plain threads.
const BANNED_CRATES: &[&str] = &["tokio", "reqwest"];
/// The highest major version that a release may have before the owner clears 1.0.0.
pub const MAJOR_MAX: u64 = 0;
pub const PACKAGING_FILES: &[&str] = &[
    "packaging/oxabl-schema.desktop",
    "packaging/icon/oxabl-schema.svg",
    "packaging/icon/oxabl-schema.png",
    "packaging/icon/oxabl-schema.ico",
    "packaging/windows/oxabl-schema.rc",
];

fn verdict(problems: Vec<String>, passed: String) -> Outcome {
    if problems.is_empty() {
        Ok(passed + "\n")
    } else {
        Err(problems.join("\n") + "\n")
    }
}

/// The tracked files of the checkout, relative to it.
fn tracked_files(root: &Path) -> Result<Vec<String>, String> {
    let text = crate::output_of(
        root,
        "git",
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    )?;
    let files: Vec<String> = text.lines().map(str::to_owned).collect();
    if files.len() > FILE_COUNT_MAX {
        return Err(format!("more than {FILE_COUNT_MAX} files"));
    }
    Ok(files)
}

/// The text of a file, or `None` when it is gone, too big or not text.
fn read_text(root: &Path, file: &str) -> Option<String> {
    let path = root.join(file);
    let size = std::fs::metadata(&path).ok()?.len();
    if size > FILE_SIZE_MAX {
        return None;
    }
    let text = String::from_utf8(std::fs::read(&path).ok()?).ok()?;
    (!text.contains('\0')).then_some(text)
}

pub fn conflict_markers(context: &Context) -> Outcome {
    let markers = [
        "<".repeat(7) + " ",
        ">".repeat(7) + " ",
        "|".repeat(7) + " ",
    ];
    let files = tracked_files(&context.root)?;
    let mut problems = Vec::new();
    for file in &files {
        let Some(text) = read_text(&context.root, file) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            if markers
                .iter()
                .any(|marker| line.starts_with(marker.as_str()))
            {
                problems.push(format!("{file}:{}: a conflict marker", number + 1));
            }
        }
        if problems.len() > PROBLEM_COUNT_MAX {
            break;
        }
    }
    verdict(
        problems,
        format!("{} files have no conflict marker", files.len()),
    )
}

/// No crate but the app pulls in a banned crate, through any kind of dependency, and the lock
/// file is in step with the manifests.
pub fn dependency_rules(context: &Context) -> Outcome {
    let text = crate::output_of(
        &context.root,
        "cargo",
        &["metadata", "--format-version", "1", "--locked"],
    )?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let graph = Graph::read(&value)?;
    let mut problems = Vec::new();
    for member in value["workspace_members"].as_array().into_iter().flatten() {
        let Some(id) = member.as_str() else { continue };
        let name = graph.names.get(id).map_or("", String::as_str);
        if name == APP {
            continue;
        }
        if let Some(path) = graph.path_to_banned(id) {
            problems.push(format!(
                "{name} pulls in a banned crate: {}",
                path.join(" -> ")
            ));
        }
    }
    verdict(
        problems,
        "the lock file is in step and no banned crate is used".into(),
    )
}

struct Graph {
    names: BTreeMap<String, String>,
    edges: BTreeMap<String, Vec<String>>,
}

impl Graph {
    fn read(value: &Value) -> Result<Graph, String> {
        let mut names = BTreeMap::new();
        for package in value["packages"].as_array().ok_or("no packages")? {
            if let (Some(id), Some(name)) = (package["id"].as_str(), package["name"].as_str()) {
                names.insert(id.to_owned(), name.to_owned());
            }
        }
        let mut edges = BTreeMap::new();
        for node in value["resolve"]["nodes"]
            .as_array()
            .ok_or("no resolve graph")?
        {
            let id = node["id"].as_str().ok_or("a node has no id")?;
            let deps = node["deps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|dep| dep["pkg"].as_str().map(str::to_owned))
                .collect();
            edges.insert(id.to_owned(), deps);
        }
        Ok(Graph { names, edges })
    }

    /// The names from `start` to a banned crate, breadth first.
    fn path_to_banned(&self, start: &str) -> Option<Vec<String>> {
        let mut parent: BTreeMap<&str, &str> = BTreeMap::new();
        let mut queue = std::collections::VecDeque::from([start]);
        let mut seen = BTreeSet::from([start]);
        while let Some(id) = queue.pop_front() {
            assert!(
                seen.len() <= self.edges.len() + 1,
                "each package is seen once"
            );
            let name = self.names.get(id).map_or("", String::as_str);
            if BANNED_CRATES.contains(&name) {
                let mut path = vec![name.to_owned()];
                let mut at = id;
                while let Some(up) = parent.get(at) {
                    path.push(self.names.get(*up).cloned().unwrap_or_default());
                    at = up;
                }
                path.reverse();
                return Some(path);
            }
            for next in self.edges.get(id).into_iter().flatten() {
                if seen.insert(next.as_str()) {
                    parent.insert(next.as_str(), id);
                    queue.push_back(next.as_str());
                }
            }
        }
        None
    }
}

/// Workflows use the actions of GitHub (`actions/...`) and of this repository (`./...`) only.
pub fn actions(context: &Context) -> Outcome {
    let files = tracked_files(&context.root)?;
    let mut problems = Vec::new();
    let mut count = 0_usize;
    for file in files.iter().filter(|file| file.starts_with(".github/")) {
        let Some(text) = read_text(&context.root, file) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            let line = line.trim_start().trim_start_matches("- ");
            let Some(action) = line.strip_prefix("uses:") else {
                continue;
            };
            count += 1;
            let action = action.trim().trim_matches(['"', '\'']);
            if !(action.starts_with("actions/") || action.starts_with("./")) {
                problems.push(format!(
                    "{file}:{}: {action} is not first-party",
                    number + 1
                ));
            }
        }
    }
    verdict(problems, format!("{count} uses of first-party actions"))
}

/// Every package has the workspace version, and that version is below 1.0.0.
pub fn versions(context: &Context) -> Outcome {
    let workspace = Workspace::load(&context.root)?;
    let version = crate::release::workspace_version(&context.root)?;
    let mut problems = Vec::new();
    for package in &workspace.packages {
        if package.version != version {
            problems.push(format!(
                "{} has version {}, the workspace has {version}",
                package.name, package.version
            ));
        }
    }
    if let Err(message) = crate::release::cleared(&version) {
        problems.push(message);
    }
    verdict(problems, format!("every package has version {version}"))
}

pub fn packaging(context: &Context) -> Outcome {
    let mut problems: Vec<String> = PACKAGING_FILES
        .iter()
        .filter(|file| !context.root.join(file).is_file())
        .map(|file| format!("{file} is missing"))
        .collect();
    let desktop = read_text(&context.root, PACKAGING_FILES[0]).unwrap_or_default();
    for key in [
        "[Desktop Entry]",
        "Type=Application",
        "Name=",
        "Exec=",
        "Icon=",
    ] {
        if !desktop.lines().any(|line| line.starts_with(key)) {
            problems.push(format!("{} has no {key}", PACKAGING_FILES[0]));
        }
    }
    verdict(problems, "the packaging files are there".into())
}

/// Lints are not switched off in the source: the count of allow attributes is zero.
pub fn allow_attributes(context: &Context) -> Outcome {
    let patterns = [
        concat!("#", "[allow("),
        concat!("#!", "[allow("),
        concat!("#", "[expect("),
        concat!("#!", "[expect("),
    ];
    let files = tracked_files(&context.root)?;
    let mut problems = Vec::new();
    let sources: Vec<&String> = files.iter().filter(|file| file.ends_with(".rs")).collect();
    for file in &sources {
        let Some(text) = read_text(&context.root, file) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            let attribute = compact.contains(concat!("cfg_", "attr("))
                && (compact.contains(",allow(") || compact.contains(",expect("));
            if attribute || patterns.iter().any(|pattern| compact.contains(pattern)) {
                problems.push(format!("{file}:{}: {}", number + 1, line.trim()));
            }
        }
    }
    let count = problems.len();
    if count > 0 {
        problems.push(format!("{count} allow attribute(s); the count must be 0"));
    }
    verdict(
        problems,
        format!("{} Rust files, 0 allow attributes", sources.len()),
    )
}

/// Each page of the guide has its front matter, and its links to other pages resolve.
pub fn guide(context: &Context) -> Outcome {
    let book = context.root.join("docs/book");
    let entries = std::fs::read_dir(&book).map_err(|error| format!("docs/book: {error}"))?;
    let mut pages = BTreeSet::new();
    for entry in entries.take(FILE_COUNT_MAX) {
        let name = entry.map_err(|error| error.to_string())?.file_name();
        let name = name.to_string_lossy().into_owned();
        if name.ends_with(".md") {
            pages.insert(name);
        }
    }
    let mut problems = Vec::new();
    for page in &pages {
        let file = format!("docs/book/{page}");
        let text = read_text(&context.root, &file).unwrap_or_default();
        guide_page(&file, &text, &pages, &mut problems);
    }
    verdict(problems, format!("{} pages of the guide", pages.len()))
}

fn guide_page(file: &str, text: &str, pages: &BTreeSet<String>, problems: &mut Vec<String>) {
    let Some(rest) = text.strip_prefix("---\n") else {
        problems.push(format!("{file} has no front matter"));
        return;
    };
    let front = rest.split("\n---").next().unwrap_or_default();
    for key in ["title:", "summary:", "order:"] {
        if !front.lines().any(|line| line.starts_with(key)) {
            problems.push(format!("{file} has no `{key}` in its front matter"));
        }
    }
    for link in text.split("](").skip(1) {
        let target = link.split(')').next().unwrap_or_default();
        let target = target.split('#').next().unwrap_or_default();
        let external = target.contains("://") || target.starts_with("mailto:");
        if !external && target.ends_with(".md") && !pages.contains(target) {
            problems.push(format!("{file} links to {target}, which is not a page"));
        }
    }
}
