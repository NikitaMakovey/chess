//! `arena`: engine-vs-engine matches from the command line. See the
//! library crate docs and `arena --help`.

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = arena::cli::Cli::parse();
    match arena::run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
