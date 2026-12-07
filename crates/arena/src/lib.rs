//! # arena
//!
//! Native engine-vs-engine matches: plays games on several threads, writes
//! them as PGN with per-move engine comments and reports the score with an
//! Elo difference estimate, the way cutechess-cli does.
//!
//! * [`cli`]: command-line options (clap).
//! * [`openings`]: built-in opening lines and openings files.
//! * [`runner`]: the match itself ([`runner::run_match`]).
//! * [`pgn_out`]: PGN tags, cutechess-style move comments, ordered output.
//! * [`elo`]: score, Elo difference with 95 % margin, LOS, draw ratio.
//!
//! [`run`] is the whole program; `main` only parses arguments.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod cli;
pub mod elo;
pub mod openings;
pub mod pgn_out;
pub mod runner;

use std::fs::File;
use std::io::{BufWriter, Write};

use cli::Cli;
use elo::Wdl;
use pgn_out::OrderedWriter;
use runner::{game_line, limits_label, run_match, score_line, summary};

/// Prints a line to stdout. Write errors (e.g. a closed pipe) are ignored
/// so the match still finishes and the PGN file is complete.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// Runs the match described by `cli`, printing progress (unless `--quiet`)
/// and the final summary to stdout. Returns a message on failure.
pub fn run(cli: &Cli) -> Result<(), String> {
    let config = cli.to_config().map_err(|e| e.to_string())?;
    let path = cli.pgn.display().to_string();
    let file =
        File::create(&cli.pgn).map_err(|e| format!("cannot create PGN file '{path}': {e}"))?;
    let mut pgn = OrderedWriter::new(BufWriter::new(file));
    let date = pgn_out::today();

    if !cli.quiet {
        say(&format!(
            "Match: {} ({}) vs {} ({}), {} games, concurrency {}, {} openings",
            config.engine_a,
            limits_label(&config.limits_a),
            config.engine_b,
            limits_label(&config.limits_b),
            config.games,
            config.concurrency.min(config.games as usize),
            config.openings.len(),
        ));
    }

    let mut running = Wdl::default();
    let mut write_error = None;
    let records = run_match(&config, |record| {
        if write_error.is_none() {
            if let Err(e) = pgn.push(record.number, pgn_out::render(record, &date)) {
                write_error = Some(e);
            }
        }
        if !cli.quiet {
            running = running + record.wdl_for_a();
            say(&game_line(record, config.games));
            say(&score_line(&config.engine_a, &config.engine_b, &running));
        }
    })
    .map_err(|e| e.to_string())?;

    if !cli.quiet {
        say("");
    }
    say(&summary(&config, &records));
    match write_error {
        Some(e) => Err(format!("cannot write PGN file '{path}': {e}")),
        None => {
            if !cli.quiet {
                say(&format!("PGN written to {path}"));
            }
            Ok(())
        }
    }
}
