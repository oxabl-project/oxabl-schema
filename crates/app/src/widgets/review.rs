//! The changes between two schemas as Markdown, to paste into a review.

use oxabl_schema_api::{ChangeKind, ObjectChange, ObjectKind, SchemaChanges};

/// The most characters of one value in the text. A longer one is cut.
const VALUE_CHARS_MAX: usize = 120;

fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Sequence => "sequence",
        ObjectKind::Table => "table",
        ObjectKind::Field => "field",
        ObjectKind::Index => "index",
    }
}

fn change_word(kind: Option<ChangeKind>) -> &'static str {
    match kind {
        Some(ChangeKind::Added) => "added",
        Some(ChangeKind::Removed) => "removed",
        Some(ChangeKind::Renamed) => "renamed",
        Some(ChangeKind::Changed) | None => "changed",
    }
}

/// A value as code, or _none_.
fn value(text: Option<&str>) -> String {
    let Some(text) = text else {
        return "_none_".to_string();
    };
    let inner = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(|| text.to_string(), |inner| inner.replace("\"\"", "\""));
    let mut shown: String = inner.chars().take(VALUE_CHARS_MAX).collect();
    if inner.chars().count() > VALUE_CHARS_MAX {
        shown.push('…');
    }
    let shown = shown.replace('\n', " ");
    if shown.contains('`') {
        format!("`` {shown} ``")
    } else {
        format!("`{shown}`")
    }
}

fn name(change: &ObjectChange) -> String {
    match &change.old_name {
        Some(old) => format!("{old} → {}", change.object.name),
        None => change.object.name.clone(),
    }
}

fn object_lines(change: &ObjectChange, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    out.push_str(&format!(
        "{pad}- **{}** {} ({})\n",
        name(change),
        kind_word(change.object.kind),
        change_word(change.kind)
    ));
    for attribute in &change.attributes {
        let storage = if attribute.physical { " (storage)" } else { "" };
        out.push_str(&format!(
            "{pad}  - {}{storage}: {} → {}\n",
            attribute.keyword,
            value(attribute.old.as_deref()),
            value(attribute.new.as_deref())
        ));
    }
    for member in &change.members {
        object_lines(member, depth + 1, out);
    }
}

/// How many objects were added, changed, renamed and removed.
fn counts(changes: &SchemaChanges) -> String {
    let count = |kind: ChangeKind| {
        (changes.objects.iter())
            .filter(|o| o.kind.unwrap_or(ChangeKind::Changed) == kind)
            .count()
    };
    format!(
        "{} added, {} changed, {} renamed, {} removed.",
        count(ChangeKind::Added),
        count(ChangeKind::Changed),
        count(ChangeKind::Renamed),
        count(ChangeKind::Removed)
    )
}

/// The changes as Markdown, with a title that names both sides.
#[must_use]
pub fn markdown(changes: &SchemaChanges, from: &str, to: &str) -> String {
    let mut out = format!("## Schema changes: {from} → {to}\n\n");
    if changes.objects.is_empty() {
        out.push_str("No changes.\n");
        return out;
    }
    out.push_str(&counts(changes));
    out.push_str("\n\n");
    for object in &changes.objects {
        object_lines(object, 0, &mut out);
    }
    out
}

/// Characters that HTML text and attributes must not hold as they are.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// A value as HTML: plain text without the quotes of the `.df` file, or a
/// quiet _none_.
fn html_value(text: Option<&str>) -> String {
    match text {
        None => "<span class=\"none\">none</span>".to_string(),
        Some(text) => {
            let shown = value(Some(text));
            let inner = shown.trim_matches('`').trim();
            format!("<code>{}</code>", escape(inner))
        }
    }
}

const STYLE: &str = "\
:root{--bg:#fcfcfd;--fg:#1b1b1f;--muted:#55555f;--line:#e3e3e8;--surface:#f5f5f7;\
--added:#116b34;--changed:#855000;--removed:#b42323;--renamed:#4f46e5}\
@media (prefers-color-scheme:dark){:root{--bg:#111113;--fg:#ececef;--muted:#a6a6b0;\
--line:#2a2a30;--surface:#18181b;--added:#4ade80;--changed:#fbbf24;--removed:#f87171;--renamed:#8b8cf8}}\
body{background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,sans-serif;margin:2rem auto;max-width:60rem;padding:0 1rem}\
h1{font-size:1.4rem}p.counts{color:var(--muted)}\
section{border:1px solid var(--line);border-radius:8px;margin:1rem 0;padding:.5rem 1rem;background:var(--surface)}\
h2,h3{font-size:1rem;margin:.5rem 0;display:flex;gap:.5rem;align-items:center}\
h3{margin-left:1.5rem}\
.mark{display:inline-block;width:1.2rem;height:1.2rem;border:1px solid;border-radius:4px;\
text-align:center;font:bold .75rem/1.2rem system-ui,sans-serif}\
.added{color:var(--added)}.changed{color:var(--changed)}.removed{color:var(--removed)}.renamed{color:var(--renamed)}\
table{border-collapse:collapse;margin:0 0 .5rem 1.5rem}td,th{text-align:left;padding:.2rem .75rem .2rem 0;vertical-align:top}\
th{color:var(--muted);font-weight:500}code{font:13px ui-monospace,monospace}.none{color:var(--muted);font-style:italic}";

fn mark(kind: Option<ChangeKind>) -> String {
    let (letter, class) = match kind {
        Some(ChangeKind::Added) => ("A", "added"),
        Some(ChangeKind::Removed) => ("D", "removed"),
        Some(ChangeKind::Renamed) => ("R", "renamed"),
        Some(ChangeKind::Changed) | None => ("M", "changed"),
    };
    format!("<span class=\"mark {class}\" title=\"{class}\">{letter}</span>")
}

fn html_object(change: &ObjectChange, top: bool, out: &mut String) {
    let heading = if top { "h2" } else { "h3" };
    out.push_str(&format!(
        "<{heading}>{} {} <span class=\"{}\">{}</span> ({})</{heading}>\n",
        mark(change.kind),
        escape(&name(change)),
        change_word(change.kind),
        kind_word(change.object.kind),
        change_word(change.kind)
    ));
    if !change.attributes.is_empty() {
        out.push_str("<table><tr><th>Attribute</th><th>Before</th><th>After</th></tr>\n");
        for attribute in &change.attributes {
            let storage = if attribute.physical { " (storage)" } else { "" };
            out.push_str(&format!(
                "<tr><td>{}{storage}</td><td>{}</td><td>{}</td></tr>\n",
                escape(&attribute.keyword),
                html_value(attribute.old.as_deref()),
                html_value(attribute.new.as_deref())
            ));
        }
        out.push_str("</table>\n");
    }
    for member in &change.members {
        html_object(member, false, out);
    }
}

/// The changes as one HTML page with no script and no outside link. It
/// follows the light or dark choice of the reader's system.
#[must_use]
pub fn html(changes: &SchemaChanges, from: &str, to: &str) -> String {
    let title = format!("Schema changes: {} → {}", escape(from), escape(to));
    let mut out = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n<title>{title}</title>\n\
         <style>{STYLE}</style>\n</head>\n<body>\n<h1>{title}</h1>\n"
    );
    if changes.objects.is_empty() {
        out.push_str("<p>No changes.</p>\n");
    } else {
        out.push_str(&format!("<p class=\"counts\">{}</p>\n", counts(changes)));
    }
    for object in &changes.objects {
        out.push_str("<section>\n");
        html_object(object, true, &mut out);
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}
