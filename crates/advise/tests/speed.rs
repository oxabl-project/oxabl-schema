//! The cost of the advice on a large schema. It has a test binary of its own so that no other test competes for the cores.

use std::time::{Duration, Instant};

use oxabl_schema_advise::{Evidence, RELATIONS_MAX, findings, relations};
use oxabl_schema_image::Image;

const TABLES: usize = 2_000;
const FIELDS: usize = 40;
const REFERENCES: usize = 3;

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

fn best_of(runs: u32, mut work: impl FnMut()) -> Duration {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

#[test]
fn two_thousand_tables_take_under_fifty_milliseconds_in_release() {
    let image = big_image();
    let evidence = Evidence {
        image: &image,
        facts: None,
        history: &[],
    };
    let mut count = 0;
    let findings_time = best_of(5, || count = findings(evidence).len());
    let relations_time = best_of(5, || assert!(relations(&image).len() <= RELATIONS_MAX));
    println!("findings {findings_time:?} ({count}), relations {relations_time:?}");
    let found = relations(&image);
    assert!(found.len() >= TABLES * REFERENCES / 2, "{}", found.len());
    if !cfg!(debug_assertions) {
        assert!(
            findings_time < Duration::from_millis(50),
            "{findings_time:?}"
        );
        assert!(
            relations_time < Duration::from_millis(100),
            "{relations_time:?}"
        );
    }
}
