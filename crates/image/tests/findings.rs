//! Every input that the fuzzers once broke still holds the rules of `fuzz/src/checks.rs`. The inputs
//! are in `fuzz/findings/<target>`. `OXS_FINDING=<target>:<file>` checks one more file, such as a
//! new crash of the fuzzer.

#[path = "../../../fuzz/src/checks.rs"]
mod checks;

use oxabl_schema_image::Image;
use std::path::{Path, PathBuf};

const FINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/findings");
const SPORTS: &str = include_str!("fixtures/sp2k.df");
const FINDING_COUNT_MAX: usize = 1_000;

fn files(target: &str) -> Vec<PathBuf> {
    let directory = Path::new(FINDINGS).join(target);
    let entries = std::fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let mut files: Vec<PathBuf> = entries
        .take(FINDING_COUNT_MAX)
        .map(|entry| entry.unwrap_or_else(|error| panic!("{error}")).path())
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{} holds findings", directory.display());
    files
}

fn replay(target: &str, path: &Path) {
    let data = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    match target {
        "df" => checks::df(&data),
        "edit" => {
            let Ok(base) = Image::from_df(SPORTS) else {
                panic!("the sample schema loads");
            };
            checks::edit(&base.image, &data);
        }
        _ => panic!("no fuzz target {target}"),
    }
}

#[test]
fn every_df_finding_holds() {
    for path in files("df") {
        replay("df", &path);
    }
}

#[test]
fn every_edit_finding_holds() {
    for path in files("edit") {
        replay("edit", &path);
    }
}

#[test]
fn one_file_from_the_environment() {
    if let Some(finding) = std::env::var_os("OXS_FINDING") {
        let finding = finding.to_string_lossy().into_owned();
        let Some((target, path)) = finding.split_once(':') else {
            panic!("OXS_FINDING is <target>:<file>");
        };
        replay(target, Path::new(path));
    }
}
