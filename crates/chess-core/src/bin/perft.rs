//! Perft debugging tool.
//!
//! ```text
//! cargo run --release -p chess-core --bin perft -- [--fen "<FEN>" | --pos NAME] [--depth N] [--divide]
//! ```
//!
//! Without `--divide`, prints the node count for every depth from 1 to N with
//! timing. With `--divide`, prints `move: count` lines for depth N followed by
//! the total, in the same format as Stockfish's `go perft N`, so the outputs
//! can be diffed directly.

use std::process::ExitCode;
use std::time::Instant;

use chess_core::{Position, STARTPOS_FEN, perft, perft_divide};

const NAMED: &[(&str, &str)] = &[
    ("startpos", STARTPOS_FEN),
    (
        "kiwipete",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    ),
    ("pos3", "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1"),
    (
        "pos4",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    ),
    (
        "pos5",
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    ),
    (
        "pos6",
        "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    ),
];

const USAGE: &str = "usage: perft [--fen \"<FEN>\" | --pos startpos|kiwipete|pos3|pos4|pos5|pos6] [--depth N] [--divide]";

struct Args {
    fen: String,
    depth: u32,
    divide: bool,
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut fen = STARTPOS_FEN.to_string();
    let mut depth = 5;
    let mut divide = false;
    // `std::env::args` would panic on non-UTF-8 input; report it instead.
    let args = std::env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("argument is not valid UTF-8: {a:?}"))
        })
        .collect::<Result<Vec<String>, String>>()?;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fen" => fen = args.next().ok_or("--fen needs a value")?,
            "--pos" => {
                let name = args.next().ok_or("--pos needs a value")?;
                fen = NAMED
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, f)| (*f).to_string())
                    .ok_or_else(|| format!("unknown position {name:?}"))?;
            }
            "--depth" => {
                let v = args.next().ok_or("--depth needs a value")?;
                depth = v
                    .parse()
                    .ok()
                    .filter(|d| (1..=20).contains(d))
                    .ok_or_else(|| format!("invalid depth {v:?} (expected 1..=20)"))?;
            }
            "--divide" => divide = true,
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(Some(Args { fen, depth, divide }))
}

fn mnps(nodes: u64, secs: f64) -> f64 {
    if secs > 0.0 {
        nodes as f64 / secs / 1e6
    } else {
        0.0
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(Some(a)) => a,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let pos = match Position::from_fen(&args.fen) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: invalid FEN: {e}");
            return ExitCode::from(1);
        }
    };
    chess_core::attacks::init();

    if args.divide {
        let start = Instant::now();
        let div = perft_divide(&pos, args.depth);
        let secs = start.elapsed().as_secs_f64();
        let total: u64 = div.iter().map(|(_, n)| n).sum();
        for (m, n) in &div {
            println!("{m}: {n}");
        }
        println!();
        println!("Nodes searched: {total}");
        eprintln!("time {secs:.3}s, {:.1} Mnps", mnps(total, secs));
    } else {
        println!("{}", args.fen);
        for depth in 1..=args.depth {
            let start = Instant::now();
            let nodes = perft(&pos, depth);
            let secs = start.elapsed().as_secs_f64();
            println!(
                "depth {depth:>2}  nodes {nodes:>14}  time {secs:>9.3}s  {:>8.1} Mnps",
                mnps(nodes, secs)
            );
        }
    }
    ExitCode::SUCCESS
}
