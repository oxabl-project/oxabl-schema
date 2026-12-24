//! The whole advice for fixed schemas and measurements, against files a person reviewed:
//! `tests/golden/*.txt`. `OXS_BLESS=1` writes them again after a change that is meant.

use std::fmt::Write as _;
use std::path::Path;

use oxabl_schema_advise::{Evidence, findings, forecasts, relations};
use oxabl_schema_api::{DatabaseFacts, Finding, Forecast, ObjectName};

use crate::common::load;
use crate::measured::{busy_end, busy_start, calm, growing};
use crate::schema::dirty;

const SPORTS: &str = include_str!("../../../image/tests/fixtures/sp2k.df");

fn object(object: Option<&ObjectName>) -> String {
    object.map_or_else(String::new, |object| match &object.table {
        Some(table) => format!("{table}.{}", object.name),
        None => object.name.clone(),
    })
}

fn finding_lines(text: &mut String, found: &[Finding]) {
    for finding in found {
        let at = object(finding.object.as_ref());
        writeln!(
            text,
            "{} {:?} {at}: {}",
            finding.code, finding.level, finding.title
        )
        .ok();
        writeln!(text, "    {}", finding.advice).ok();
        for edit in &finding.fix {
            writeln!(text, "    fix: {edit:?}").ok();
        }
    }
}

fn forecast_lines(text: &mut String, found: &[Forecast]) {
    for forecast in found {
        let points: Vec<String> = forecast
            .measured
            .iter()
            .map(|point| format!("{}={}", point.at_ms, point.value))
            .collect();
        writeln!(
            text,
            "{} {}: limit {:?} at {:?}; {}",
            forecast.title,
            object(forecast.object.as_ref()),
            forecast.limit,
            forecast.limit_at_ms,
            points.join(" ")
        )
        .ok();
    }
}

fn check(name: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.txt"));
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).ok();
        std::fs::write(&path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        return;
    }
    let wanted = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}; run with OXS_BLESS=1", path.display()));
    assert!(
        text == wanted,
        "{name} differs from {}:\n{text}",
        path.display()
    );
}

#[test]
fn the_advice_for_a_schema_is_what_a_person_read() {
    let mut text = String::from("# dirty schema\n");
    finding_lines(
        &mut text,
        &findings(Evidence {
            image: &dirty(),
            facts: None,
            history: &[],
        }),
    );
    let sports = load(SPORTS);
    text.push_str("# sports schema\n");
    finding_lines(
        &mut text,
        &findings(Evidence {
            image: &sports,
            facts: None,
            history: &[],
        }),
    );
    text.push_str("# sports relations\n");
    for relation in relations(&sports) {
        let fields = relation.fields.join(", ");
        let (parent, child, confidence) = (&relation.parent, &relation.child, relation.confidence);
        writeln!(text, "{parent} -> {child} by {fields}: {confidence}").ok();
    }
    check("schema", &text);
}

#[test]
fn the_advice_for_measurements_is_what_a_person_read() {
    let facts = DatabaseFacts {
        table_range: Some(5),
        index_range: Some(5),
        ..DatabaseFacts::default()
    };
    let history = [busy_start(), busy_end()];
    let image = dirty();
    let mut text = String::from("# busy database\n");
    let evidence = Evidence {
        image: &image,
        facts: Some(&facts),
        history: &history,
    };
    let measured: Vec<Finding> = findings(evidence)
        .into_iter()
        .filter(|f| f.measured)
        .collect();
    finding_lines(&mut text, &measured);
    let calm_history: Vec<_> = (0..10).map(|day| calm(day, day + 1)).collect();
    text.push_str("# calm database forecasts\n");
    let evidence = Evidence {
        image: &image,
        facts: Some(&facts),
        history: &calm_history,
    };
    forecast_lines(&mut text, &forecasts(evidence));
    text.push_str("# growing database forecasts\n");
    let grown = growing(30, 1_000, 100_000);
    let evidence = Evidence {
        image: &image,
        facts: Some(&facts),
        history: &grown,
    };
    forecast_lines(&mut text, &forecasts(evidence));
    check("measured", &text);
}
