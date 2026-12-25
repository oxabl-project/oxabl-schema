//! What OpenEdge does with the storage of a schema and a `.df` does not: an
//! index build and an area move, with `proutil` beside the database.

use oxabl_common::FileId;
use oxabl_schema::{Schema, SchemaLoader};

/// The most blocks of a dump that the fake edits.
const BLOCKS_MAX: usize = 1_000_000;

/// A dump with the attribute `keyword` of the block that starts with
/// `header` set to `value`, or removed with `None`.
pub fn edit_block(text: &str, header: &str, keyword: &str, value: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    for (at, block) in text.split_inclusive("\n\n").enumerate() {
        let first = block.lines().next().unwrap_or_default();
        if at >= BLOCKS_MAX || !first.trim_end().eq_ignore_ascii_case(header) {
            out.push_str(block);
            continue;
        }
        let mut lines: Vec<String> = block.lines().map(str::to_string).collect();
        let trailing = block.len() - block.trim_end_matches('\n').len();
        let found = lines.iter().position(|line| {
            let word = line.split_whitespace().next().unwrap_or_default();
            word.eq_ignore_ascii_case(keyword)
        });
        let line = value.map(|value| format!("  {keyword} {value}").trim_end().to_string());
        match (found, line) {
            (Some(at), Some(line)) => lines[at] = line,
            (Some(at), None) => {
                lines.remove(at);
            }
            (None, Some(line)) => lines.insert(1, line),
            (None, None) => {}
        }
        out.push_str(&lines.join("\n"));
        out.push_str(&"\n".repeat(trailing));
    }
    out
}

pub fn schema_of(text: &str) -> Schema {
    SchemaLoader::load_file_after(text, FileId::new(1), Schema::empty()).folded
}

pub fn table_header(table: &str) -> String {
    format!("ADD TABLE \"{table}\"")
}

pub fn index_header(table: &str, index: &str) -> String {
    format!("ADD INDEX \"{index}\" ON \"{table}\"")
}

/// The area of each table and index of `schema`, by its header in a dump.
pub fn areas(schema: &Schema) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for (_, table) in schema.tables().filter(|(id, _)| !id.is_builtin()) {
        out.push((table_header(&table.display_name), table.area.clone()));
        for index in &table.indexes {
            let header = index_header(&table.display_name, &index.display_name);
            out.push((header, index.area.clone()));
        }
    }
    out
}

/// The word of the `.df` for an area.
pub fn area_word(area: &str) -> String {
    format!("\"{}\"", area.trim_matches('"'))
}
