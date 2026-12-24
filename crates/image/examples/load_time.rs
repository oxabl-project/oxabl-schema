//! Times a load of a synthetic schema: `cargo run --release -p oxabl_schema_image --example load_time`.

use oxabl_schema_image::Image;
use std::fmt::Write as _;
use std::time::Instant;

const TABLES: usize = 2_000;
const FIELDS: usize = 40;
const RUNS: usize = 5;

fn schema() -> String {
    let mut text = String::new();
    for table in 0..TABLES {
        let name = format!("Table{table}");
        writeln!(
            text,
            "ADD TABLE \"{name}\"\n  AREA \"Data\"\n  DUMP-NAME \"t{table}\"\n"
        )
        .ok();
        for field in 0..FIELDS {
            writeln!(
                text,
                "ADD FIELD \"Field{field}\" OF \"{name}\" AS character\n  FORMAT \"x(20)\"\n  INITIAL \"\"\n  LABEL \"Field {field}\"\n  POSITION {}\n  MAX-WIDTH 40\n  ORDER {}\n",
                field + 2,
                field * 10
            )
            .ok();
        }
        writeln!(
            text,
            "ADD INDEX \"Main\" ON \"{name}\"\n  AREA \"Index\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"Field0\" ASCENDING\n"
        )
        .ok();
    }
    text.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    text
}

fn main() {
    let text = schema();
    let mut best = f64::MAX;
    for _ in 0..RUNS {
        let started = Instant::now();
        let Ok(loaded) = Image::from_df(&text) else {
            eprintln!("the schema does not load");
            return;
        };
        best = best.min(started.elapsed().as_secs_f64());
        assert_eq!(loaded.image.len(), TABLES);
    }
    println!(
        "{TABLES} tables x {FIELDS} fields: best of {RUNS} loads {:.1} ms",
        best * 1000.0
    );
}
