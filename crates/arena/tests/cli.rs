//! Black-box tests: run the `arena` binary and check exit codes,
//! error messages, streaming output and the PGN file.

use std::path::PathBuf;
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("arena-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn arena(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_arena"))
        .args(args)
        .output()
        .unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Runs a quick random-vs-random match with extra arguments.
fn quick(extra: &[&str], pgn: &str) -> Output {
    let pgn = scratch(pgn);
    let pgn = if extra.contains(&"--pgn") {
        ""
    } else {
        pgn.to_str().unwrap()
    };
    let mut args = vec!["--white", "random", "--black", "random"];
    if !pgn.is_empty() {
        args.extend_from_slice(&["--pgn", pgn]);
    }
    args.extend_from_slice(extra);
    if !extra.contains(&"--max-plies") {
        args.extend_from_slice(&["--max-plies", "20"]);
    }
    arena(&args)
}

fn assert_fails(o: &Output, code: i32, needle: &str) {
    let err = stderr(o);
    assert_eq!(o.status.code(), Some(code), "stderr: {err}");
    assert!(err.contains(needle), "expected '{needle}' in: {err}");
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn bad_arguments_exit_2_with_clear_messages() {
    let cases: &[(&[&str], &str)] = &[
        (&["--white", "foo"], "unknown engine 'foo'"),
        (
            &["--white", "alphabeta:reckless"],
            "unknown personality 'reckless' (available: balanced, aggressive, positional, materialist)",
        ),
        (&["--white", "random:x"], "takes no personality"),
        (&["--time", "abc"], "invalid duration 'abc'"),
        (&["--time=-5ms"], "must be at least 1ms"),
        (&["--time", "0"], "must be at least 1ms"),
        (&["--level", "3", "--depth", "2"], "cannot be used with"),
        (&["--level", "11"], "not in 1..=10"),
        (&["--white-level", "0"], "not in 1..=10"),
        (&["--games", "0"], "not in 1.."),
        (&["--concurrency", "0"], "not in 1.."),
        (&["--max-plies", "0"], "not in 1.."),
        (&["--depth", "65"], "not in 1..=64"),
    ];
    for (extra, needle) in cases {
        // Later --white overrides are rejected by clap; put them first.
        let mut args: Vec<&str> = Vec::new();
        if extra.first() == Some(&"--white") {
            args.extend_from_slice(&["--white", extra[1], "--black", "random"]);
            args.extend_from_slice(&extra[2..]);
        } else {
            args.extend_from_slice(&["--white", "random", "--black", "random"]);
            args.extend_from_slice(extra);
        }
        args.extend_from_slice(&["--pgn", "/nonexistent-dir/never.pgn"]);
        assert_fails(&arena(&args), 2, needle);
    }
}

#[test]
fn runtime_errors_exit_1_without_panic() {
    assert_fails(
        &quick(&["--pgn", "/nonexistent-dir/x.pgn"], "unused.pgn"),
        1,
        "cannot create PGN file",
    );
    assert_fails(
        &quick(&["--openings", "/nonexistent-dir/book.txt"], "unused.pgn"),
        1,
        "cannot read file",
    );

    let cases = [
        (
            "illegal.txt",
            "e4 e5\ne4 e5 Kxe8\n",
            "illegal.txt:2: move 'Kxe8'",
        ),
        (
            "badfen.txt",
            "8/8/8 w - - 0 1\n",
            "badfen.txt:1: invalid FEN",
        ),
        ("empty.txt", "# nothing\n\n", "no openings in file"),
        (
            "mate.txt",
            "e4 e5 Qh5 Nc6 Bc4 Nf6 Qxf7#\n",
            "mate.txt:1: the game is already over",
        ),
        // PGN comments are not supported; the token is reported as is.
        (
            "comment.txt",
            "1. e4 e5 {Open game} 2. Nf3\n",
            "comment.txt:1: move '{Open'",
        ),
    ];
    for (name, text, needle) in cases {
        let path = scratch(name);
        std::fs::write(&path, text).unwrap();
        let o = quick(&["--openings", path.to_str().unwrap()], "unused.pgn");
        assert_fails(&o, 1, needle);
    }
}

#[test]
fn streams_every_game_and_writes_ordered_pgn() {
    let o = quick(&["--games", "7", "--concurrency", "4"], "stream.pgn");
    assert!(o.status.success(), "{}", stderr(&o));
    let out = stdout(&o);
    let games = out.lines().filter(|l| l.starts_with("Game ")).count();
    assert_eq!(games, 7, "{out}");
    let scores = out.lines().filter(|l| l.starts_with("Score of ")).count();
    // One running score per game plus the final summary line.
    assert_eq!(scores, 8, "{out}");
    assert!(out.contains("Draw ratio: "), "{out}");
    assert!(out.contains("PGN written to"), "{out}");

    let pgn = std::fs::read_to_string(scratch("stream.pgn")).unwrap();
    let rounds: Vec<String> = pgn
        .lines()
        .filter_map(|l| l.strip_prefix("[Round \""))
        .map(|l| l.trim_end_matches("\"]").to_owned())
        .collect();
    let expected: Vec<String> = (1..=7).map(|n| n.to_string()).collect();
    assert_eq!(rounds, expected);
    let parsed = chess_core::pgn::parse_pgn_multi(&pgn);
    assert!(parsed.iter().all(Result::is_ok));
    assert_eq!(parsed.len(), 7);
}

#[test]
fn quiet_prints_only_summary_and_odd_games_work() {
    let o = quick(&["--games", "3", "-q"], "quiet.pgn");
    assert!(o.status.success(), "{}", stderr(&o));
    let out = stdout(&o);
    assert!(!out.contains("Game "), "{out}");
    assert_eq!(out.lines().count(), 5, "{out}");
    assert!(out.contains("[0.500] 3"), "{out}");
}

#[test]
fn max_plies_below_opening_length_adjudicates_immediately() {
    let o = quick(&["--games", "2", "--max-plies", "1", "-q"], "tiny.pgn");
    assert!(o.status.success(), "{}", stderr(&o));
    let pgn = std::fs::read_to_string(scratch("tiny.pgn")).unwrap();
    assert_eq!(pgn.matches("[Termination \"adjudication\"]").count(), 2);
    // The built-in opening (6 plies) is played in full, then adjudicated.
    assert!(pgn.contains("[PlyCount \"6\"]"), "{pgn}");
    // No engine moved, so the note is the (book) last move's only comment.
    assert!(
        pgn.contains("Bc5 {Draw by adjudication after 6 plies} 1/2-1/2"),
        "{pgn}"
    );
}

#[test]
fn mcts_and_personality_specs_play_and_are_named_in_the_pgn() {
    let pgn = scratch("mcts.pgn");
    let o = arena(&[
        "--white",
        "mcts:aggressive",
        "--black",
        "alphabeta:materialist",
        "--games",
        "2",
        "--nodes",
        "200",
        "--max-plies",
        "30",
        "-q",
        "--pgn",
        pgn.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Score of mcts:aggressive vs alphabeta:materialist"),
        "{}",
        stdout(&o)
    );
    let pgn = std::fs::read_to_string(pgn).unwrap();
    assert!(pgn.contains("[White \"mcts:aggressive\"]"), "{pgn}");
    assert!(pgn.contains("[Black \"mcts:aggressive\"]"), "{pgn}");
    assert!(pgn.contains("MCTS prefers"), "{pgn}");
}
