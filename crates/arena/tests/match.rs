//! End to end: a tiny match through the library API.

use arena::openings;
use arena::pgn_out::{self, OrderedWriter};
use arena::runner::{MatchConfig, Termination, run_match, summary, tally};
use chess_core::parse_pgn_multi;
use engine::{EngineSpec, Limits};

fn config() -> MatchConfig {
    MatchConfig {
        engine_a: EngineSpec::ALPHABETA,
        engine_b: EngineSpec::Random,
        limits_a: Limits::depth(2),
        limits_b: Limits::depth(1),
        games: 4,
        concurrency: 2,
        seed: 7,
        openings: openings::builtin(),
        max_plies: 300,
    }
}

#[test]
fn alphabeta_beats_random_and_pgn_round_trips() {
    let config = config();
    let mut seen = Vec::new();
    let records = run_match(&config, |r| seen.push(r.number)).unwrap();

    seen.sort_unstable();
    assert_eq!(seen, [1, 2, 3, 4]);
    let numbers: Vec<u32> = records.iter().map(|r| r.number).collect();
    assert_eq!(numbers, [1, 2, 3, 4]);
    for r in &records {
        assert_eq!(r.a_is_white, r.number % 2 == 1);
        assert_ne!(r.termination, Termination::IllegalMove);
    }
    assert_eq!(records[0].opening, records[1].opening);
    assert_ne!(records[1].opening, records[2].opening);

    let wdl = tally(&records);
    assert_eq!(wdl.games(), 4);
    assert!(wdl.points() >= 3.0, "{wdl:?}");

    // Written out of order, read back in order.
    let mut writer = OrderedWriter::new(Vec::new());
    for r in records.iter().rev() {
        writer
            .push(r.number, pgn_out::render(r, "2026.12.07"))
            .unwrap();
    }
    let text = String::from_utf8(writer.into_inner()).unwrap();
    let games = parse_pgn_multi(&text);
    assert_eq!(games.len(), 4);
    for (r, parsed) in records.iter().zip(games) {
        let parsed = parsed.unwrap();
        assert_eq!(parsed.tag("Round"), Some(r.number.to_string().as_str()));
        assert_eq!(parsed.tag("Event"), Some("Arena match"));
        assert_eq!(parsed.tag("Date"), Some("2026.12.07"));
        assert_eq!(parsed.tag("Opening"), Some(r.opening.as_str()));
        assert_eq!(parsed.tag("Result"), Some(r.result.as_pgn()));
        assert_eq!(parsed.tag("White"), Some(r.white.to_string().as_str()));
        assert_eq!(
            parsed.tag("WhiteLimits"),
            Some(if r.a_is_white { "depth=2" } else { "depth=1" })
        );
        assert_eq!(
            parsed.tag("PlyCount"),
            Some(r.game.ply_count().to_string().as_str())
        );
        assert_eq!(parsed.moves(), r.game.moves());
        // Book moves have no comment; every engine move has one.
        let book = openings::builtin()
            .into_iter()
            .find(|o| o.name == r.opening)
            .unwrap()
            .moves
            .len();
        let moves = parsed.moves();
        assert!(moves[..book].iter().all(|m| m.comment.is_none()));
        assert!(moves[book..].iter().all(|m| m.comment.is_some()));
        assert!(
            moves[book..]
                .iter()
                .any(|m| m.comment.as_deref().is_some_and(|c| c.contains("/2 ")))
        );
    }

    let report = summary(&config, &records);
    assert!(
        report.starts_with("Score of alphabeta vs random: "),
        "{report}"
    );
    assert!(report.contains("Elo difference: "), "{report}");
    assert!(report.contains("LOS: "), "{report}");
    assert!(report.contains("Draw ratio: "), "{report}");
}

#[test]
fn match_is_reproducible_with_fixed_seed_and_depth() {
    let mut c = config();
    c.engine_a = EngineSpec::Random;
    c.max_plies = 60;
    c.concurrency = 3;
    let a = run_match(&c, |_| {}).unwrap();
    let b = run_match(&c, |_| {}).unwrap();
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.game.moves().len(), y.game.moves().len());
        let mx: Vec<_> = x.game.moves().iter().map(|m| m.mv).collect();
        let my: Vec<_> = y.game.moves().iter().map(|m| m.mv).collect();
        assert_eq!(mx, my);
    }
}

#[test]
fn bad_openings_fail_before_playing() {
    let mut c = config();
    c.openings = Vec::new();
    assert!(run_match(&c, |_| {}).is_err());
    c.openings = vec![openings::Opening {
        name: "bad".into(),
        fen: None,
        moves: vec!["e5".into()],
    }];
    let err = run_match(&c, |_| panic!("no game should be played")).unwrap_err();
    assert!(err.to_string().contains("bad"), "{err}");
}
