//! The schema report: one HTML page with no script and no link to the
//! network. Every word of the schema goes through [`Page::text`], and only
//! literals reach [`Page::raw`].

use std::collections::HashMap;

use oxabl_schema_api::{
    Failure, FailureKind, FieldView, Finding, FindingLevel, IndexView, ObjectKind, Relation, Reply,
    SequenceView, TableView, VersionRef,
};
use oxabl_schema_image::ObjectKey;

use crate::catalog::Parsed;
use crate::schema::{Answer, SchemaSide};
use crate::views;

/// The most tables in one report.
pub const REPORT_TABLES_MAX: usize = 5_000;

/// The most bytes in one report.
pub const REPORT_BYTES_MAX: usize = 128 * 1024 * 1024;

/// The most findings that a report lists.
const FINDINGS_SHOWN_MAX: usize = 5_000;

/// The most joins that a table lists.
const JOINS_SHOWN_MAX: usize = 40;

const STYLE: &str = "\
:root{color-scheme:light dark;--bg:#fff;--text:#1d2229;--muted:#5b6571;--line:#d5dae0;--band:#f3f5f7;--link:#0b5cad;--bad:#b3261e;--warn:#8a5a00}\
@media(prefers-color-scheme:dark){:root{--bg:#14171b;--text:#e4e7eb;--muted:#9aa4af;--line:#323941;--band:#1c2026;--link:#7db4f0;--bad:#ff8a80;--warn:#f0c060}}\
*{box-sizing:border-box}\
body{margin:0 auto;max-width:72rem;padding:1.5rem;background:var(--bg);color:var(--text);font:15px/1.5 system-ui,sans-serif}\
h1{margin:0 0 .25rem;font-size:1.8rem}\
h2{margin:2rem 0 .5rem;font-size:1.3rem;break-after:avoid}\
h3{margin:1.25rem 0 .4rem;font-size:1rem;break-after:avoid}\
a{color:var(--link)}\
p{margin:.25rem 0}\
.muted{color:var(--muted)}\
nav ol{columns:16rem;margin:.5rem 0;padding-left:1.5rem}\
nav li{break-inside:avoid}\
table{width:100%;border-collapse:collapse;font-size:.9rem}\
th,td{padding:.25rem .5rem;border-bottom:1px solid var(--line);text-align:left;vertical-align:top;overflow-wrap:anywhere}\
th{background:var(--band)}\
thead{display:table-header-group}\
tr{break-inside:avoid}\
section.table{margin-top:2rem}\
.problem{color:var(--bad);font-weight:600}\
.warning{color:var(--warn);font-weight:600}\
.hint{color:var(--muted);font-weight:600}\
ul.plain{margin:.25rem 0;padding-left:1.25rem}\
@media print{body{max-width:none;padding:0;background:#fff;color:#000;font-size:11pt}a{color:inherit;text-decoration:none}:root{--band:#eee;--line:#999;--muted:#444}section.table{break-before:auto}}";

struct Page {
    html: String,
}

impl Page {
    fn raw(&mut self, markup: &'static str) {
        self.html.push_str(markup);
    }

    fn text(&mut self, text: &str) {
        for character in text.chars() {
            match character {
                '&' => self.html.push_str("&amp;"),
                '<' => self.html.push_str("&lt;"),
                '>' => self.html.push_str("&gt;"),
                '"' => self.html.push_str("&quot;"),
                '\'' => self.html.push_str("&#39;"),
                '\n' | '\t' => self.html.push(character),
                other if other.is_control() => self.html.push('\u{fffd}'),
                other => self.html.push(other),
            }
        }
    }

    fn number(&mut self, number: usize) {
        self.html.push_str(&number.to_string());
    }

    fn element(&mut self, open: &'static str, text: &str, close: &'static str) {
        self.raw(open);
        self.text(text);
        self.raw(close);
    }

    fn cell(&mut self, text: &str) {
        self.element("<td>", text, "</td>");
    }

    fn cell_optional(&mut self, text: Option<&str>) {
        self.element("<td>", text.unwrap_or(""), "</td>");
    }

    fn link(&mut self, prefix: &'static str, at: usize, text: &str) {
        self.raw("<a href=\"#");
        self.raw(prefix);
        self.number(at);
        self.raw("\">");
        self.text(text);
        self.raw("</a>");
    }
}

/// What a report shows.
pub struct Report<'a> {
    pub title: &'a str,
    pub version: &'a str,
    pub tables: &'a [TableView],
    pub sequences: &'a [SequenceView],
    pub relations: &'a [Relation],
    pub findings: Option<&'a [Finding]>,
}

impl Report<'_> {
    /// The page, or `None` when it passes [`REPORT_BYTES_MAX`].
    pub fn html(&self) -> Option<String> {
        assert!(self.tables.len() <= REPORT_TABLES_MAX);
        let anchors: HashMap<String, usize> = self
            .tables
            .iter()
            .enumerate()
            .map(|(at, table)| (table.name.to_ascii_lowercase(), at))
            .collect();
        let mut page = Page {
            html: String::with_capacity(64 * 1024),
        };
        self.head(&mut page);
        self.contents(&mut page);
        if let Some(findings) = self.findings {
            findings_section(&mut page, findings, &anchors);
        }
        let joins = Joins {
            of: joins_of(self.relations, &anchors),
            tables: self.tables,
            relations: self.relations,
            anchors: &anchors,
        };
        for (at, table) in self.tables.iter().enumerate() {
            table_section(&mut page, at, table, &joins);
            if page.html.len() > REPORT_BYTES_MAX {
                return None;
            }
        }
        self.sequence_section(&mut page);
        page.raw("</body>\n</html>\n");
        (page.html.len() <= REPORT_BYTES_MAX).then_some(page.html)
    }

    fn head(&self, page: &mut Page) {
        page.raw("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
        page.raw("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n");
        page.raw("<meta name=\"color-scheme\" content=\"light dark\">\n");
        page.raw("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n");
        page.element("<title>", self.title, "</title>\n<style>");
        page.raw(STYLE);
        page.raw("</style>\n</head>\n<body>\n<header>\n");
        page.element("<h1>", self.title, "</h1>\n");
        page.element("<p class=\"muted\">", self.version, "</p>\n");
        let fields: usize = self.tables.iter().map(|t| t.fields.len()).sum();
        let indexes: usize = self.tables.iter().map(|t| t.indexes.len()).sum();
        page.raw("<p>");
        page.number(self.tables.len());
        page.raw(" tables · ");
        page.number(fields);
        page.raw(" fields · ");
        page.number(indexes);
        page.raw(" indexes · ");
        page.number(self.sequences.len());
        page.raw(" sequences</p>\n</header>\n");
    }

    fn contents(&self, page: &mut Page) {
        page.raw("<nav aria-label=\"Contents\">\n<h2>Contents</h2>\n<ol>\n");
        if self.findings.is_some() {
            page.raw("<li><a href=\"#findings\">Findings</a></li>\n");
        }
        for (at, table) in self.tables.iter().enumerate() {
            page.raw("<li>");
            page.link("t", at, &table.name);
            page.raw("</li>\n");
        }
        if !self.sequences.is_empty() {
            page.raw("<li><a href=\"#sequences\">Sequences</a></li>\n");
        }
        page.raw("</ol>\n</nav>\n<main>\n");
    }

    fn sequence_section(&self, page: &mut Page) {
        page.raw("</main>\n");
        if self.sequences.is_empty() {
            return;
        }
        page.raw("<section id=\"sequences\">\n<h2>Sequences</h2>\n<table>\n<thead><tr>");
        for head in ["Name", "Start", "Step", "Lowest", "Highest", "Wraps"] {
            page.element("<th>", head, "</th>");
        }
        page.raw("</tr></thead>\n<tbody>\n");
        for sequence in self.sequences {
            page.raw("<tr>");
            page.cell(&sequence.name);
            for number in [
                sequence.initial,
                sequence.increment,
                sequence.minimum,
                sequence.maximum,
            ] {
                page.cell(&number.map_or(String::new(), |n| n.to_string()));
            }
            page.cell(if sequence.cycles { "yes" } else { "no" });
            page.raw("</tr>\n");
        }
        page.raw("</tbody>\n</table>\n</section>\n");
    }
}

struct Joins<'a> {
    /// The relations of each table, by the table's place.
    of: HashMap<usize, Vec<usize>>,
    tables: &'a [TableView],
    relations: &'a [Relation],
    anchors: &'a HashMap<String, usize>,
}

fn joins_of(
    relations: &[Relation],
    anchors: &HashMap<String, usize>,
) -> HashMap<usize, Vec<usize>> {
    let mut joins: HashMap<usize, Vec<usize>> = HashMap::new();
    for (at, relation) in relations.iter().enumerate() {
        for name in [&relation.parent, &relation.child] {
            if let Some(table) = anchors.get(&name.to_ascii_lowercase()) {
                joins.entry(*table).or_default().push(at);
            }
        }
    }
    joins
}

fn level_open(level: FindingLevel) -> (&'static str, &'static str) {
    match level {
        FindingLevel::Problem => ("<span class=\"problem\">", "Problem"),
        FindingLevel::Warning => ("<span class=\"warning\">", "Warning"),
        FindingLevel::Hint => ("<span class=\"hint\">", "Hint"),
    }
}

fn findings_section(page: &mut Page, findings: &[Finding], anchors: &HashMap<String, usize>) {
    page.raw("<section id=\"findings\">\n<h2>Findings</h2>\n");
    if findings.is_empty() {
        page.raw("<p>No findings.</p>\n</section>\n");
        return;
    }
    let mut order: Vec<&Finding> = findings.iter().collect();
    order.sort_by_key(|finding| std::cmp::Reverse(finding.level));
    page.raw("<table>\n<thead><tr><th>Level</th><th>Finding</th><th>Object</th><th>Advice</th></tr></thead>\n<tbody>\n");
    for finding in order.iter().take(FINDINGS_SHOWN_MAX) {
        let (open, word) = level_open(finding.level);
        page.raw("<tr><td>");
        page.raw(open);
        page.text(word);
        page.raw("</span></td>");
        page.raw("<td>");
        page.text(&finding.title);
        page.element(" <span class=\"muted\">", &finding.code, "</span></td><td>");
        object_cell(page, finding, anchors);
        page.raw("</td>");
        page.cell(&finding.advice);
        page.raw("</tr>\n");
    }
    page.raw("</tbody>\n</table>\n");
    if order.len() > FINDINGS_SHOWN_MAX {
        page.raw("<p class=\"muted\">And ");
        page.number(order.len() - FINDINGS_SHOWN_MAX);
        page.raw(" more.</p>\n");
    }
    page.raw("</section>\n");
}

fn object_cell(page: &mut Page, finding: &Finding, anchors: &HashMap<String, usize>) {
    let Some(object) = &finding.object else {
        return;
    };
    let table = match object.kind {
        ObjectKind::Table => Some(&object.name),
        ObjectKind::Field | ObjectKind::Index => object.table.as_ref(),
        ObjectKind::Sequence => None,
    };
    let at = table.and_then(|name| anchors.get(&name.to_ascii_lowercase()));
    match (at, &object.table) {
        (Some(at), Some(table)) => {
            page.link("t", *at, table);
            page.raw(" · ");
            page.text(&object.name);
        }
        (Some(at), None) => page.link("t", *at, &object.name),
        _ => page.text(&object.name),
    }
}

fn table_section(page: &mut Page, at: usize, table: &TableView, joins: &Joins<'_>) {
    page.raw("<section class=\"table\" id=\"t");
    page.number(at);
    page.raw("\">\n");
    page.element("<h2>", &table.name, "</h2>\n");
    if let Some(label) = &table.label {
        page.element("<p>", label, "</p>\n");
    }
    if let Some(description) = &table.description {
        page.element("<p class=\"muted\">", description, "</p>\n");
    }
    table_facts(page, table);
    fields_table(page, table);
    if !table.indexes.is_empty() {
        indexes_table(page, &table.indexes);
    }
    joins_list(page, at, table, joins);
    page.raw("</section>\n");
}

fn joins_list(page: &mut Page, at: usize, table: &TableView, joins: &Joins<'_>) {
    let Some(list) = joins.of.get(&at).filter(|list| !list.is_empty()) else {
        return;
    };
    page.raw("<h3>Joins</h3>\n<ul class=\"plain\">\n");
    for relation in list.iter().take(JOINS_SHOWN_MAX) {
        let relation = &joins.relations[*relation];
        let child = relation.child.eq_ignore_ascii_case(&table.name);
        let other = if child {
            &relation.parent
        } else {
            &relation.child
        };
        page.raw("<li>");
        page.raw(if child { "Joins to " } else { "Joined from " });
        match joins.anchors.get(&other.to_ascii_lowercase()) {
            Some(place) => page.link("t", *place, &joins.tables[*place].name),
            None => page.text(other),
        }
        page.element(" on ", &relation.fields.join(", "), "</li>\n");
    }
    page.raw("</ul>\n");
    if list.len() > JOINS_SHOWN_MAX {
        page.raw("<p class=\"muted\">And ");
        page.number(list.len() - JOINS_SHOWN_MAX);
        page.raw(" more.</p>\n");
    }
}

fn table_facts(page: &mut Page, table: &TableView) {
    let mut facts: Vec<String> = Vec::new();
    if let Some(area) = &table.area {
        facts.push(format!("Area {area}"));
    }
    if let Some(dump) = &table.dump_name {
        facts.push(format!("Dump name {dump}"));
    }
    if table.frozen {
        facts.push("Frozen".to_string());
    }
    if table.hidden {
        facts.push("Hidden".to_string());
    }
    if !facts.is_empty() {
        page.element("<p class=\"muted\">", &facts.join(" · "), "</p>\n");
    }
}

fn type_text(field: &FieldView) -> String {
    match field.extent.filter(|extent| *extent > 0) {
        Some(extent) => format!("{}[{extent}]", field.data_type),
        None => field.data_type.clone(),
    }
}

fn fields_table(page: &mut Page, table: &TableView) {
    page.raw("<h3>Fields</h3>\n<table>\n<thead><tr>");
    for head in [
        "Name",
        "Type",
        "Required",
        "Format",
        "Label",
        "Description",
        "Indexes",
    ] {
        page.element("<th>", head, "</th>");
    }
    page.raw("</tr></thead>\n<tbody>\n");
    for field in &table.fields {
        page.raw("<tr>");
        page.cell(&field.name);
        page.cell(&type_text(field));
        page.cell(if field.mandatory { "yes" } else { "" });
        page.cell_optional(field.format.as_deref());
        page.cell_optional(field.label.as_deref());
        page.cell_optional(field.description.as_deref());
        page.cell(&field.indexes.join(", "));
        page.raw("</tr>\n");
    }
    page.raw("</tbody>\n</table>\n");
}

fn index_kind(index: &IndexView) -> String {
    let mut kinds: Vec<&str> = Vec::new();
    if index.primary {
        kinds.push("primary");
    }
    if index.unique {
        kinds.push("unique");
    }
    if index.word {
        kinds.push("word");
    }
    if index.inactive {
        kinds.push("inactive");
    }
    kinds.join(", ")
}

fn indexes_table(page: &mut Page, indexes: &[IndexView]) {
    page.raw("<h3>Indexes</h3>\n<table>\n<thead><tr><th>Name</th><th>Kind</th><th>Fields</th></tr></thead>\n<tbody>\n");
    for index in indexes {
        let parts: Vec<String> = index
            .fields
            .iter()
            .map(|part| {
                if part.ascending {
                    part.name.clone()
                } else {
                    format!("{} descending", part.name)
                }
            })
            .collect();
        page.raw("<tr>");
        page.cell(&index.name);
        page.cell(&index_kind(index));
        page.cell(&parts.join(", "));
        page.raw("</tr>\n");
    }
    page.raw("</tbody>\n</table>\n");
}

impl SchemaSide {
    pub fn export_report(&mut self, version: &VersionRef, path: &str, findings: bool) -> Answer {
        let image = self.resolve(version)?;
        let wanted: Vec<_> = image.objects().cloned().collect();
        let count = wanted.iter().filter(|o| o.key().is_table()).count();
        if count > REPORT_TABLES_MAX {
            return Err(Failure::new(
                FailureKind::Invalid,
                format!(
                    "The schema has {count} tables. A report holds at most {REPORT_TABLES_MAX}."
                ),
            )
            .into());
        }
        self.caches.catalog.prepare(wanted.iter());
        let mut tables = Vec::with_capacity(count);
        let mut sequences = Vec::new();
        for object in &wanted {
            match (object.key(), self.caches.catalog.get(object).as_deref()) {
                (ObjectKey::Table(_), Some(Parsed::Table(table))) => {
                    tables.push(views::table_view(table, ""));
                }
                (ObjectKey::Sequence(_), Some(Parsed::Sequence(sequence))) => {
                    sequences.push(views::sequence_view(sequence, None));
                }
                _ => {}
            }
        }
        let relations = self.reading(&image).relations();
        let found = if !findings {
            None
        } else if *version == VersionRef::Draft {
            Some(self.findings()?.to_vec())
        } else {
            Some(self.reading(&image).findings(None, &[]))
        };
        let title = self.report_title();
        let report = Report {
            title: &title,
            version: &version_words(version),
            tables: &tables,
            sequences: &sequences,
            relations: &relations,
            findings: found.as_deref(),
        };
        let html = report
            .html()
            .ok_or_else(|| Failure::new(FailureKind::Invalid, "The report is too large."))?;
        self.shared
            .world()
            .write(std::path::Path::new(path), html.as_bytes())
            .map_err(|message| Failure::new(FailureKind::Storage, message))?;
        Ok(Reply::Done)
    }

    fn report_title(&self) -> String {
        let name = self
            .work
            .as_ref()
            .and_then(|work| work.path.file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("Schema of {name}")
    }
}

fn version_words(version: &VersionRef) -> String {
    match version {
        VersionRef::Draft => "The working copy".to_string(),
        VersionRef::Head => "The newest version".to_string(),
        VersionRef::Version(id) => format!("Version {}", id.0),
        VersionRef::Tag(tag) => format!("The version tagged {tag}"),
        VersionRef::Empty => "Nothing".to_string(),
        VersionRef::Database => "The connected database".to_string(),
        VersionRef::File(_) => "A .df file".to_string(),
    }
}
