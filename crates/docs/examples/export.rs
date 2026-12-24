//! Writes the guide as MDX pages: `cargo run -p oxabl_schema_docs --example export -- DIRECTORY`.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(directory) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("Usage: export DIRECTORY");
        return ExitCode::FAILURE;
    };
    match oxabl_schema_docs::export(&directory) {
        Ok(files) => {
            println!("Wrote {} pages to {}.", files.len(), directory.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Could not export the guide: {error}");
            ExitCode::FAILURE
        }
    }
}
