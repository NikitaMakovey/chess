//! Command-line options.

use std::path::PathBuf;

use clap::Parser;
use engine::{EngineSpec, Limits};

use crate::openings::{self, OpeningError};
use crate::runner::MatchConfig;

/// Default `--seed`.
pub const DEFAULT_SEED: u64 = 1;
/// Level used when no limit option is given.
pub const DEFAULT_LEVEL: u8 = 5;

/// Play engine-vs-engine matches, write the games as PGN and report the
/// score with an Elo difference estimate.
///
/// Games are played in pairs from the same opening with colors swapped:
/// the --white engine (A) plays White in odd-numbered games and Black in
/// even-numbered ones. All results are reported from engine A's view.
#[derive(Debug, Parser)]
#[command(name = "arena", version)]
pub struct Cli {
    /// Engine A: random, alphabeta[:<personality>] or mcts[:<personality>]
    /// (personalities: balanced, aggressive, positional, materialist).
    /// Plays White in odd-numbered games.
    #[arg(long, value_name = "SPEC")]
    pub white: EngineSpec,

    /// Engine B (same syntax). Plays Black in odd-numbered games.
    #[arg(long, value_name = "SPEC")]
    pub black: EngineSpec,

    /// Number of games (an even number keeps every opening pair complete).
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..))]
    pub games: u32,

    /// Time per move: 200ms, 1s, 1.5s, or a plain number of milliseconds.
    #[arg(long, value_name = "DURATION", value_parser = parse_time_ms)]
    pub time: Option<u64>,

    /// Depth limit per move (plies).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=64))]
    pub depth: Option<u8>,

    /// Node limit per move.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    pub nodes: Option<u64>,

    /// Skill level 1..10 (level n = depth n or 200*n ms per move). Default 5
    /// when no --time, --depth or --nodes is given.
    #[arg(long, conflicts_with_all = ["time", "depth", "nodes"],
          value_parser = clap::value_parser!(u8).range(1..=10))]
    pub level: Option<u8>,

    /// Level for engine A only, overriding the shared limits.
    #[arg(long, value_name = "LEVEL", value_parser = clap::value_parser!(u8).range(1..=10))]
    pub white_level: Option<u8>,

    /// Level for engine B only, overriding the shared limits.
    #[arg(long, value_name = "LEVEL", value_parser = clap::value_parser!(u8).range(1..=10))]
    pub black_level: Option<u8>,

    /// Games played at the same time [default: number of CPUs].
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub concurrency: Option<u32>,

    /// PGN output file (overwritten).
    #[arg(long, value_name = "PATH", default_value = "arena.pgn")]
    pub pgn: PathBuf,

    /// Seed for engines that use randomness (each game derives its own).
    #[arg(long, default_value_t = DEFAULT_SEED)]
    pub seed: u64,

    /// Openings file: one FEN or SAN move sequence per line, '#' comments.
    /// Default: 16 built-in opening lines.
    #[arg(long, value_name = "PATH")]
    pub openings: Option<PathBuf>,

    /// Adjudicate a draw after this many plies (opening moves included).
    #[arg(long, default_value_t = 400, value_parser = clap::value_parser!(u32).range(1..))]
    pub max_plies: u32,

    /// Print only the final summary.
    #[arg(long, short)]
    pub quiet: bool,
}

impl Cli {
    /// The shared per-move limits.
    pub fn limits(&self) -> Limits {
        if let Some(level) = self.level {
            return Limits::for_level(level);
        }
        let limits = Limits {
            max_depth: self.depth,
            max_time_ms: self.time,
            max_nodes: self.nodes,
        };
        if limits.is_unlimited() {
            Limits::for_level(DEFAULT_LEVEL)
        } else {
            limits
        }
    }

    /// Builds the match configuration (reading the openings file if any).
    pub fn to_config(&self) -> Result<MatchConfig, OpeningError> {
        let openings = match &self.openings {
            Some(path) => openings::load(&path.to_string_lossy())?,
            None => openings::builtin(),
        };
        let shared = self.limits();
        let concurrency = match self.concurrency {
            Some(n) => n as usize,
            None => std::thread::available_parallelism().map_or(1, usize::from),
        };
        Ok(MatchConfig {
            engine_a: self.white,
            engine_b: self.black,
            limits_a: self.white_level.map_or(shared, Limits::for_level),
            limits_b: self.black_level.map_or(shared, Limits::for_level),
            games: self.games,
            concurrency,
            seed: self.seed,
            openings,
            max_plies: self.max_plies as usize,
        })
    }
}

/// Parses a move time into milliseconds: `"200ms"`, `"1s"`, `"1.5s"` or a
/// plain number of milliseconds. Must be at least 1 ms.
pub fn parse_time_ms(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (number, scale) = if let Some(n) = s.strip_suffix("ms") {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix('s') {
        (n, 1000.0)
    } else {
        (s, 1.0)
    };
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("invalid duration '{s}' (examples: 200ms, 1s, 1.5s, 250)"))?;
    let ms = (value * scale).round();
    if !ms.is_finite() || ms < 1.0 {
        return Err(format!("duration '{s}' must be at least 1ms"));
    }
    if ms > u64::MAX as f64 {
        return Err(format!("duration '{s}' is too long"));
    }
    Ok(ms as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("arena").chain(args.iter().copied()))
    }

    #[test]
    fn time_parsing() {
        assert_eq!(parse_time_ms("200ms"), Ok(200));
        assert_eq!(parse_time_ms("1s"), Ok(1000));
        assert_eq!(parse_time_ms("1.5s"), Ok(1500));
        assert_eq!(parse_time_ms("250"), Ok(250));
        assert_eq!(parse_time_ms(" 0.25s "), Ok(250));
        for bad in ["", "abc", "0", "0ms", "-5", "1m", "s", "nan", "inf"] {
            assert!(parse_time_ms(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn command_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn defaults_and_limits() {
        let cli = parse(&["--white", "alphabeta", "--black", "random"]).unwrap();
        assert_eq!(cli.games, 2);
        assert_eq!(cli.max_plies, 400);
        assert_eq!(cli.pgn, PathBuf::from("arena.pgn"));
        assert_eq!(cli.limits(), Limits::for_level(5));
        let config = cli.to_config().unwrap();
        assert_eq!(config.openings.len(), 16);
        assert!(config.concurrency >= 1);

        let cli = parse(&[
            "--white", "random", "--black", "random", "--time", "200ms", "--depth", "4",
        ])
        .unwrap();
        assert_eq!(
            cli.limits(),
            Limits {
                max_depth: Some(4),
                max_time_ms: Some(200),
                max_nodes: None
            }
        );
    }

    #[test]
    fn per_side_levels_override_shared_limits() {
        let cli = parse(&[
            "--white",
            "alphabeta",
            "--black",
            "alphabeta",
            "--depth",
            "3",
            "--black-level",
            "5",
        ])
        .unwrap();
        let config = cli.to_config().unwrap();
        assert_eq!(config.limits_a, Limits::depth(3));
        assert_eq!(config.limits_b, Limits::for_level(5));
    }

    #[test]
    fn rejects_bad_arguments() {
        let base = ["--white", "alphabeta", "--black", "random"];
        let with = |extra: &[&str]| {
            let mut v = base.to_vec();
            v.extend_from_slice(extra);
            parse(&v)
        };
        assert!(with(&["--level", "3", "--time", "1s"]).is_err());
        assert!(with(&["--level", "11"]).is_err());
        assert!(with(&["--games", "0"]).is_err());
        assert!(with(&["--concurrency", "0"]).is_err());
        assert!(with(&["--time", "fast"]).is_err());
        assert!(parse(&["--white", "alphabeta"]).is_err());
        let err = parse(&["--white", "alphabeta:reckless", "--black", "random"]).unwrap_err();
        assert!(
            err.to_string().contains(
                "unknown personality 'reckless' (available: balanced, aggressive, positional, materialist)"
            ),
            "{err}"
        );
        let cli = with(&["--openings", "/nonexistent/book.txt"]).unwrap();
        assert!(cli.to_config().is_err());
    }
}
