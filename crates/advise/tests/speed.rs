//! Times of a large schema. Run with `cargo test --release -- --ignored --nocapture`.

use std::time::{Duration, Instant};

use oxabl_schema_advise::{Evidence, Reading, findings, relations};
use oxabl_schema_image::Image;

const TABLES: usize = 2_000;
const FIELDS: usize = 40;
const REFERENCES: usize = 3;
const RUNS: u32 = 5;

fn big_image() -> Image {
    let mut text = String::new();
    for table in 0..TABLES {
        text.push_str(&format!(
            "ADD TABLE \"Tbl{table}\"\n  AREA \"Data\"\n  DUMP-NAME \"t{table}\"\n\n"
        ));
        let generic = FIELDS - 1 - REFERENCES;
        let mut names: Vec<String> = (0..generic).map(|n| format!("Fld{n}")).collect();
        names.push(format!("Key{table}"));
        for step in 1..=REFERENCES {
            names.push(format!("Key{}", (table + step * 97) % TABLES));
        }
        for (at, name) in names.iter().enumerate() {
            text.push_str(&format!(
                "ADD FIELD \"{name}\" OF \"Tbl{table}\" AS character \n  FORMAT \"x(20)\"\n  INITIAL \"\"\n  LABEL \"{name}\"\n  POSITION {}\n  MAX-WIDTH 40\n  ORDER {}\n\n",
                at + 2,
                at * 10
            ));
        }
        text.push_str(&format!(
            "ADD INDEX \"Pk\" ON \"Tbl{table}\" \n  AREA \"Idx\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"Key{table}\" ASCENDING \n\n"
        ));
        text.push_str(&format!(
            "ADD INDEX \"ByFld\" ON \"Tbl{table}\" \n  AREA \"Idx\"\n  INDEX-FIELD \"Fld0\" ASCENDING \n\n"
        ));
    }
    let Ok(loaded) = Image::from_df(&text) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded.image
}

fn best_of(mut work: impl FnMut()) -> Duration {
    (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

#[test]
#[ignore = "a measurement"]
fn advice_on_two_thousand_tables() {
    let image = big_image();
    let evidence = Evidence {
        image: &image,
        facts: None,
        history: &[],
    };
    let reading = best_of(|| drop(Reading::new(&image)));
    let findings_alone = best_of(|| drop(findings(evidence)));
    let relations_alone = best_of(|| drop(relations(&image)));
    let read = Reading::new(&image);
    let findings_read = best_of(|| drop(read.findings(None, &[])));
    let relations_read = best_of(|| drop(read.relations()));
    println!("reading         {reading:?}");
    println!("findings        {findings_alone:?} (read again)");
    println!("relations       {relations_alone:?} (read again)");
    println!("findings        {findings_read:?} (read once)");
    println!("relations       {relations_read:?} (read once)");
    println!(
        "findings {}, relations {}",
        read.findings(None, &[]).len(),
        read.relations().len()
    );
}
