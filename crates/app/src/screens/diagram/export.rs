//! The diagram as an SVG picture, and the tables as DBML text.

use std::fmt::Write as _;

use oxabl_schema_api::{Relation, TableView};

use super::layout::{Layout, NODE_H, NODE_W};

const MARGIN: f32 = 20.0;

fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The layout as SVG, in the colors of the light theme.
#[must_use]
pub fn svg(layout: &Layout) -> String {
    let mut out = String::with_capacity(256 + layout.nodes.len() * 320 + layout.edges.len() * 120);
    let width = layout.width + MARGIN * 2.0;
    let height = layout.height + MARGIN * 2.0;
    writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}" font-family="sans-serif">"#
    ).ok();
    out.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#fcfcfd\"/>\n");
    out.push_str("<g fill=\"none\" stroke=\"#8b8b96\" stroke-width=\"1\">\n");
    for edge in &layout.edges {
        let (Some(a), Some(b)) = (layout.nodes.get(edge.parent), layout.nodes.get(edge.child))
        else {
            continue;
        };
        let (x1, y1) = (a.x + NODE_W + MARGIN, a.y + NODE_H / 2.0 + MARGIN);
        let (x2, y2) = (b.x + MARGIN, b.y + NODE_H / 2.0 + MARGIN);
        let bend = ((x2 - x1).abs() / 2.0).max(40.0);
        writeln!(
            out,
            r#"<path d="M{x1:.1},{y1:.1} C{:.1},{y1:.1} {:.1},{y2:.1} {x2:.1},{y2:.1}"><title>{}</title></path>"#,
            x1 + bend,
            x2 - bend,
            xml(&edge.fields.join(", "))
        ).ok();
    }
    out.push_str("</g>\n");
    for node in &layout.nodes {
        let (x, y) = (node.x + MARGIN, node.y + MARGIN);
        writeln!(
            out,
            r##"<g><rect x="{x:.1}" y="{y:.1}" width="{NODE_W}" height="{NODE_H}" rx="6" fill="#ffffff" stroke="#cbcbd3"/><text x="{:.1}" y="{:.1}" font-size="13" font-weight="600" fill="#1b1b1f">{}</text><text x="{:.1}" y="{:.1}" font-size="11" fill="#55555f">{} fields</text></g>"##,
            x + 10.0,
            y + 18.0,
            xml(&node.name),
            x + 10.0,
            y + 34.0,
            node.fields
        ).ok();
    }
    out.push_str("</svg>\n");
    out
}

fn dbml_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\\\""))
}

fn dbml_table(out: &mut String, table: &TableView) {
    writeln!(out, "Table {} {{", dbml_name(&table.name)).ok();
    for field in &table.fields {
        let mut notes = Vec::new();
        if field.mandatory {
            notes.push("not null".to_string());
        }
        if let Some(label) = &field.label {
            notes.push(format!(
                "note: '{}'",
                label.trim_matches('"').replace('\'', "\\'")
            ));
        }
        let extent = field
            .extent
            .filter(|e| *e > 0)
            .map(|e| format!("[{e}]"))
            .unwrap_or_default();
        let notes = if notes.is_empty() {
            String::new()
        } else {
            format!(" [{}]", notes.join(", "))
        };
        writeln!(
            out,
            "  {} \"{}{extent}\"{notes}",
            dbml_name(&field.name),
            field.data_type
        )
        .ok();
    }
    let indexes: Vec<_> = table
        .indexes
        .iter()
        .filter(|i| !i.fields.is_empty())
        .collect();
    if !indexes.is_empty() {
        out.push_str("\n  indexes {\n");
        for index in indexes {
            let fields: Vec<String> = index.fields.iter().map(|f| dbml_name(&f.name)).collect();
            let mut flags = vec![format!("name: '{}'", index.name.replace('\'', "\\'"))];
            if index.primary {
                flags.push("pk".to_string());
            }
            if index.unique {
                flags.push("unique".to_string());
            }
            writeln!(out, "    ({}) [{}]", fields.join(", "), flags.join(", ")).ok();
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n\n");
}

/// The tables and the relations that the app found, as DBML.
#[must_use]
pub fn dbml(tables: &[TableView], relations: &[Relation]) -> String {
    let mut out = String::with_capacity(tables.len() * 512 + relations.len() * 80);
    for table in tables {
        dbml_table(&mut out, table);
    }
    for relation in relations {
        let fields: Vec<String> = relation.fields.iter().map(|f| dbml_name(f)).collect();
        let fields = if fields.len() == 1 {
            fields.join("")
        } else {
            format!("({})", fields.join(", "))
        };
        writeln!(
            out,
            "Ref: {}.{fields} > {}.{fields}",
            dbml_name(&relation.child),
            dbml_name(&relation.parent)
        )
        .ok();
    }
    out
}
