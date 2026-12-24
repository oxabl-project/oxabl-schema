//! The names that OpenEdge refuses, read from a real runtime. It runs only
//! when asked, with
//! `cargo test -p oxabl_schema_advise --test refused -- --ignored`, and needs
//! `OXS_OPENEDGE_EXEC` (a JSON array of words that run a command where
//! OpenEdge is, with `DLC` set), `OXS_OPENEDGE_SCRATCH` (a folder there that
//! the test may fill and empty) and `OXS_OPENEDGE_DLC`.
//!
//! It loads every keyword of `oxabl_lexer` as a table, a field, an index and
//! a sequence, and compares the names that the Data Dictionary refuses with
//! `src/refused.txt`. With `OXS_WRITE_REFUSED=1` it writes that file instead.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const KINDS: [&str; 4] = ["table", "field", "index", "sequence"];

fn read(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// Runs `script` where OpenEdge is, with `input` on its standard input.
fn shell(script: &str, input: &str) -> String {
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC"))
        .unwrap_or_else(|e| panic!("OXS_OPENEDGE_EXEC is not a JSON array of words: {e}"));
    let mut child = Command::new(&exec[0])
        .args(&exec[1..])
        .args(["sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{script}: {e}"));
    if let Some(mut stdin) = child.stdin.take() {
        let written = stdin.write_all(input.as_bytes());
        assert!(written.is_ok(), "{script}: {written:?}");
    }
    let Ok(output) = child.wait_with_output() else {
        panic!("{script} did not end");
    };
    assert!(output.status.success(), "{script}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn candidates() -> Vec<&'static str> {
    let words: BTreeSet<&str> = (oxabl_lexer::RESERVED_KEYWORDS.iter())
        .chain(oxabl_lexer::BUILTIN_FUNCTIONS)
        .copied()
        .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic()) && w.len() <= 32)
        .filter(|w| (w.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_#$%&".contains(&b)))
        .collect();
    words.into_iter().collect()
}

/// One `.df` text that adds each word as an object of `kind`, and ends with
/// an error so that nothing stays.
fn delta(kind: &str, words: &[&str]) -> String {
    let mut text = match kind {
        "field" => "ADD TABLE \"zt\"\n  AREA \"Schema Area\"\n\n".to_string(),
        "index" => "ADD TABLE \"zt\"\n  AREA \"Schema Area\"\n\nADD FIELD \"zf\" OF \"zt\" AS character\n  FORMAT \"x(8)\"\n  ORDER 10\n\n".to_string(),
        _ => String::new(),
    };
    for (at, word) in words.iter().enumerate() {
        text.push_str(&match kind {
            "table" => format!("ADD TABLE \"{word}\"\n  AREA \"Schema Area\"\n\n"),
            "field" => format!("ADD FIELD \"{word}\" OF \"zt\" AS character\n  FORMAT \"x(8)\"\n  ORDER {}\n\n", 20 + at * 10),
            "index" => format!("ADD INDEX \"{word}\" ON \"zt\"\n  AREA \"Schema Area\"\n  INDEX-FIELD \"zf\" ASCENDING\n\n"),
            _ => format!("ADD SEQUENCE \"{word}\"\n  INITIAL 0\n  INCREMENT 1\n\n"),
        });
    }
    text.push_str("ADD FIELD \"x\" OF \"no-such-table\" AS character\n  FORMAT \"x(8)\"\n\n");
    text
}

/// The names of the errors that say a keyword cannot be a name.
fn refused_in(errors: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut name = None;
    for line in errors.lines() {
        if let Some(rest) = line.strip_prefix("** Error during ADD ") {
            name = rest.split_whitespace().nth(1).map(str::to_lowercase);
        } else if line.contains("keywords can not be object names") {
            found.extend(name.take());
        }
    }
    found
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn the_refused_names_are_the_ones_that_openedge_refuses() {
    let (scratch, dlc) = (read("OXS_OPENEDGE_SCRATCH"), read("OXS_OPENEDGE_DLC"));
    let folder = format!("{scratch}/refused");
    let words = candidates();
    shell(
        &format!(
            "rm -rf {folder} && mkdir -p {folder} && cd {folder} && {dlc}/bin/prodb db empty >/dev/null"
        ),
        "",
    );
    let mut program = String::from("CREATE ALIAS DICTDB FOR DATABASE db.\n");
    for kind in KINDS {
        shell(&format!("cat > {folder}/{kind}.df"), &delta(kind, &words));
        program.push_str(&format!(
            "RUN prodict/load_df.p (\"{kind}.df\").\nOS-RENAME db.e {kind}.e.\n"
        ));
    }
    shell(&format!("cat > {folder}/load.p"), &program);
    shell(
        &format!("cd {folder} && {dlc}/bin/_progres -b -db db -1 -p load.p >/dev/null"),
        "",
    );
    let mut lists = Vec::new();
    for kind in KINDS {
        let found = refused_in(&shell(&format!("cat {folder}/{kind}.e"), ""));
        println!("{kind}: {} of {} words refused", found.len(), words.len());
        lists.push(found);
    }
    shell(&format!("rm -rf {folder}"), "");
    assert!(
        lists.windows(2).all(|pair| pair[0] == pair[1]),
        "the kinds refuse other words"
    );
    let text: String = lists[0].iter().map(|word| format!("{word}\n")).collect();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/refused.txt");
    if std::env::var("OXS_WRITE_REFUSED").is_ok_and(|value| value == "1") {
        std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}
