//! The command line of oxabl-schema, as a console program. On Windows the window program
//! `oxabl-schema` has no console, so its commands run here.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

use oxabl_schema_cli::{EXIT_ERROR, Outcome, USAGE, run};

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match run(&arguments) {
        Outcome::Exit(code) => ExitCode::from(code),
        Outcome::Window(None) => {
            writeln!(std::io::stdout(), "{USAGE}").ok();
            ExitCode::from(EXIT_ERROR)
        }
        Outcome::Window(Some(file)) => {
            eprintln!(
                "oxabl-schema-cli has no window. Open {} with oxabl-schema.",
                file.display()
            );
            ExitCode::from(EXIT_ERROR)
        }
    }
}
