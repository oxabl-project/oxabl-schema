//! A desktop app for OpenEdge database schemas.

mod cli;

use std::ffi::OsString;
use std::process::ExitCode;
use std::time::Instant;

use oxabl_schema_app::{Options, run};
use oxabl_schema_engine::{Client, Parts, RealWorld};
use oxabl_schema_link::AblDialer;
use oxabl_schema_store::{FileShelf, Limits};

fn main() -> ExitCode {
    let started = Instant::now();
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let file = match cli::run(&arguments) {
        cli::Outcome::Window(file) => file,
        cli::Outcome::Exit(code) => return ExitCode::from(code),
    };
    let client = Client::start(Parts {
        world: Box::new(RealWorld::new()),
        shelf: Box::new(FileShelf {
            limits: Limits::default(),
        }),
        dialer: Box::new(AblDialer::new()),
    });
    let options = Options {
        file,
        settings: oxabl_schema_app::settings::default_path(),
        started,
        trace: std::env::var_os("OXABL_SCHEMA_TRACE").is_some_and(|v| v == "1"),
    };
    run(options, client);
    ExitCode::SUCCESS
}
