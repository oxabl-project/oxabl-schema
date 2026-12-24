use std::collections::BTreeMap;

use oxabl_schema_advise::RULES;
use oxabl_schema_api::{FindingLevel, RiskLevel};
use oxabl_schema_docs::page;
use oxabl_schema_migrate::RISKS;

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

fn risk_level_name(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Safe => "Safe",
        RiskLevel::Caution => "Caution",
        RiskLevel::DataLoss => "Data loss",
    }
}

#[test]
fn every_risk_code_is_in_the_reference_as_the_code_says_it() {
    let rows = &tables().unwrap()["Risk codes"];
    let yes = |flag: bool| if flag { "Yes" } else { "No" };
    for rule in RISKS {
        let code = format!("`{}`", rule.code);
        let row = rows
            .iter()
            .find(|row| row[0] == code)
            .unwrap_or_else(|| panic!("{} is not under Risk codes", rule.code));
        let said = [
            code.as_str(),
            risk_level_name(rule.level),
            yes(rule.online),
            yes(rule.recompile),
            rule.title,
        ];
        assert_eq!(
            row.iter().map(String::as_str).collect::<Vec<_>>(),
            said,
            "{}",
            rule.code
        );
    }
    assert_eq!(rows.len(), RISKS.len());
}
