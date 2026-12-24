use std::collections::BTreeMap;
use std::path::Path;

use oxabl_schema_advise::RULES;
use oxabl_schema_api::FindingLevel;
use oxabl_schema_docs::page;

type Row = Vec<String>;

/// The rows of the tables of the page, by the heading above each table.
fn tables() -> Result<BTreeMap<String, Vec<Row>>, String> {
    let mut found: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    let mut heading = String::new();
    for line in page("codes").ok_or("no page codes")?.body.lines() {
        if let Some(text) = line
            .strip_prefix("## ")
            .or_else(|| line.strip_prefix("### "))
        {
            heading = text.to_owned();
        } else if line.starts_with("| `") {
            let cells = line
                .trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_owned());
            found
                .entry(heading.clone())
                .or_default()
                .push(cells.collect());
        }
    }
    Ok(found)
}

fn level_name(level: FindingLevel) -> &'static str {
    match level {
        FindingLevel::Hint => "Hint",
        FindingLevel::Warning => "Warning",
        FindingLevel::Problem => "Problem",
    }
}

#[test]
fn every_finding_rule_is_in_the_reference_as_the_code_says_it() {
    let tables = tables().unwrap();
    let mut listed = 0;
    for (heading, measured) in [("From the schema", false), ("From measurements", true)] {
        let rows = &tables[heading];
        for rule in RULES.iter().filter(|rule| rule.measured == measured) {
            let code = format!("`{}`", rule.code);
            let row = rows
                .iter()
                .find(|row| row[0] == code)
                .unwrap_or_else(|| panic!("{} is not under {heading}", rule.code));
            let said = [&code, level_name(rule.level), rule.title, rule.advice];
            assert_eq!(
                row.iter().map(String::as_str).collect::<Vec<_>>(),
                said,
                "{}",
                rule.code
            );
            listed += 1;
        }
        assert_eq!(
            rows.len(),
            RULES
                .iter()
                .filter(|rule| rule.measured == measured)
                .count()
        );
    }
    assert_eq!(listed, RULES.len());
}

/// The risk codes of the migrate crate, with their level, online and recompile.
fn risks_in_code() -> Result<BTreeMap<String, [String; 3]>, String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../migrate/src/risk.rs");
    let text = std::fs::read_to_string(source).map_err(|error| error.to_string())?;
    let mut found = BTreeMap::new();
    for line in text.lines().filter(|line| line.contains("(\"MG")) {
        let (_, tuple) = line.split_once('(').ok_or("no tuple")?;
        let (tuple, _) = tuple.rsplit_once(')').ok_or("no tuple end")?;
        let parts: Vec<&str> = tuple
            .split(',')
            .map(|part| part.trim().trim_matches('"'))
            .collect();
        let level = match parts[1] {
            "Safe" => "Safe",
            "Caution" => "Caution",
            "DataLoss" => "Data loss",
            other => return Err(format!("level {other}")),
        };
        let yes = |word: &str| if word == "true" { "Yes" } else { "No" };
        found.insert(
            parts[0].to_owned(),
            [
                level.to_owned(),
                yes(parts[2]).to_owned(),
                yes(parts[3]).to_owned(),
            ],
        );
    }
    Ok(found)
}

#[test]
fn every_risk_code_is_in_the_reference_with_its_facts() {
    let code = risks_in_code().unwrap();
    assert!(
        code.len() > 20,
        "the risk table of the migrate crate was not found"
    );
    let rows = &tables().unwrap()["Risk codes"];
    assert_eq!(rows.len(), code.len());
    for row in rows {
        let name = row[0].trim_matches('`');
        let facts = code
            .get(name)
            .unwrap_or_else(|| panic!("{name} is not in the code"));
        assert_eq!(&row[1..4], facts, "{name}");
        assert!(row[4].ends_with('.'), "{name}");
    }
}
