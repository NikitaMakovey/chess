//! Elo/LOS math, score attribution, opening scheduling, PGN output and
//! repetition handling in real games.

use arena::elo::{Wdl, elo_from_score};
use arena::openings::{self, Opening};
use arena::pgn_out::{self, OrderedWriter};
use arena::runner::{GameRecord, MatchConfig, Termination, play_game, run_match, summary, tally};
use chess_core::{Game, GameResult, OutcomeReason, parse_pgn_multi};
use engine::{EngineSpec, Limits};

fn wdl(wins: u32, draws: u32, losses: u32) -> Wdl {
    Wdl {
        wins,
        draws,
        losses,
    }
}

/// Independent reference: cutechess-cli `Elo` class.
fn reference(w: u32, d: u32, l: u32) -> (f64, f64, Option<f64>) {
    let (w, d, l) = (f64::from(w), f64::from(d), f64::from(l));
    let n = w + d + l;
    let s = (w + d / 2.0) / n;
    let elo = |p: f64| -400.0 * (1.0 / p - 1.0).log10();
    let wp = w / n;
    let dp = d / n;
    let lp = l / n;
    let dev = wp * (1.0 - s).powi(2) + dp * (0.5 - s).powi(2) + lp * (0.0 - s).powi(2);
    let stdev = (dev / n).sqrt();
    let lo = s - 1.959964 * stdev;
    let hi = s + 1.959964 * stdev;
    let margin = (elo(hi) - elo(lo)) / 2.0;
    // LOS via a high-precision erf (series), independent of A&S 7.1.26.
    let los = (w + l > 0.0).then(|| 0.5 * (1.0 + erf_series((w - l) / (2.0 * (w + l)).sqrt())));
    (elo(s), margin, los)
}

fn erf_series(x: f64) -> f64 {
    if x.abs() > 5.0 {
        return x.signum();
    }
    // Maclaurin series: 2/sqrt(pi) * sum (-1)^n x^(2n+1) / (n! (2n+1)).
    let mut sum = 0.0;
    let mut term = x;
    for n in 0..200 {
        sum += term / f64::from(2 * n + 1);
        term *= -x * x / f64::from(n + 1);
    }
    2.0 / std::f64::consts::PI.sqrt() * sum
}

#[test]
fn elo_margin_los_match_independent_reference() {
    for (w, d, l) in [
        (10, 5, 5),
        (3, 4, 3),
        (60, 30, 10),
        (7, 1, 12),
        (1, 1, 1),
        (25, 50, 25),
        (40, 20, 40),
        (1, 18, 1),
        (6, 11, 3),
    ] {
        let (diff, margin, los) = reference(w, d, l);
        let e = wdl(w, d, l).elo().unwrap();
        assert!((e.diff - diff).abs() < 1e-9, "{w}/{d}/{l}: {e:?} vs {diff}");
        if margin.is_finite() {
            assert!(
                (e.margin - margin).abs() < 1e-9,
                "{w}/{d}/{l}: {e:?} vs {margin}"
            );
        } else {
            assert!(!e.margin.is_finite());
        }
        let got = wdl(w, d, l).los();
        match (got, los) {
            (Some(a), Some(b)) => assert!((a - b).abs() < 3e-7, "{w}/{d}/{l}: {a} vs {b}"),
            (a, b) => assert_eq!(a.is_some(), b.is_some()),
        }
    }
}

#[test]
fn elo_edge_cases() {
    assert_eq!(wdl(0, 0, 0).elo(), None);
    assert_eq!(wdl(0, 0, 0).score(), None);
    // One game.
    assert_eq!(wdl(1, 0, 0).elo().unwrap().to_string(), "+inf +/- inf");
    assert_eq!(wdl(0, 0, 1).elo().unwrap().to_string(), "-inf +/- inf");
    assert_eq!(wdl(0, 1, 0).elo().unwrap().to_string(), "0.0 +/- 0.0");
    assert_eq!(wdl(0, 1, 0).los(), None);
    assert_eq!(wdl(1, 0, 0).los().map(|v| v > 0.84 && v < 0.85), Some(true));
    // All draws over many games.
    assert_eq!(wdl(0, 20, 0).elo().unwrap().to_string(), "0.0 +/- 0.0");
    // Symmetry.
    let a = wdl(12, 5, 3).elo().unwrap();
    let b = wdl(3, 5, 12).elo().unwrap();
    assert!((a.diff + b.diff).abs() < 1e-9 && (a.margin - b.margin).abs() < 1e-9);
    assert!((elo_from_score(0.75) - 190.848_501_887_865).abs() < 1e-9);
}

fn record(number: u32, a_is_white: bool, result: GameResult) -> GameRecord {
    let (white, black) = if a_is_white {
        (EngineSpec::ALPHABETA, EngineSpec::Random)
    } else {
        (EngineSpec::Random, EngineSpec::ALPHABETA)
    };
    GameRecord {
        number,
        a_is_white,
        white,
        black,
        white_limits: Limits::depth(1),
        black_limits: Limits::depth(1),
        opening: "x".to_owned(),
        game: Game::new(),
        result,
        termination: Termination::MaxPlies,
    }
}

fn config(games: u32, openings: Vec<Opening>) -> MatchConfig {
    MatchConfig {
        engine_a: EngineSpec::ALPHABETA,
        engine_b: EngineSpec::Random,
        limits_a: Limits::depth(2),
        limits_b: Limits::depth(1),
        games,
        concurrency: 2,
        seed: 3,
        openings,
        max_plies: 400,
    }
}

#[test]
fn score_attribution_when_a_is_black_and_color_breakdown() {
    let records = [
        record(1, true, GameResult::WhiteWins),  // A wins as White
        record(2, false, GameResult::BlackWins), // A wins as Black
        record(3, true, GameResult::BlackWins),  // A loses as White
        record(4, false, GameResult::WhiteWins), // A loses as Black
        record(5, false, GameResult::BlackWins), // A wins as Black
        record(6, false, GameResult::Draw),
    ];
    assert_eq!(tally(&records), wdl(3, 1, 2));
    let s = summary(&config(6, openings::builtin()), &records);
    let mut lines = s.lines();
    assert_eq!(
        lines.next(),
        Some("Score of alphabeta vs random: 3 - 2 - 1  [0.583] 6")
    );
    assert_eq!(
        lines.next(),
        Some("Results by color: White wins 2, Black wins 3, Draws 1")
    );
}

#[test]
fn pairs_share_openings_round_robin() {
    let c = config(40, openings::builtin());
    for n in 1..=40u32 {
        let o = c.opening_for(n).unwrap();
        assert_eq!(o, &c.openings[((n as usize - 1) / 2) % 16]);
    }
}

fn fen_opening(fen: &str) -> Opening {
    Opening {
        name: "fen".to_owned(),
        fen: Some(fen.to_owned()),
        moves: Vec::new(),
    }
}

#[test]
fn mate_comments_use_movers_pov() {
    // White mates in 1 (Ra8#).
    let mut c = config(2, vec![fen_opening("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1")]);
    c.engine_b = EngineSpec::ALPHABETA;
    c.limits_b = Limits::depth(2);
    let g1 = play_game(&c, 1).unwrap();
    assert_eq!(g1.result, GameResult::WhiteWins);
    assert!(
        g1.game.comment(0).unwrap().starts_with("+M1/"),
        "{:?}",
        g1.game.comment(0)
    );
    assert_eq!(g1.wdl_for_a(), wdl(1, 0, 0));
    let g2 = play_game(&c, 2).unwrap();
    assert_eq!(g2.result, GameResult::WhiteWins);
    assert_eq!(g2.wdl_for_a(), wdl(0, 0, 1));

    // Black to move is mated next move whatever it does: "-M1".
    let c = MatchConfig {
        openings: vec![fen_opening("k7/8/1K6/8/8/8/8/7R b - - 0 1")],
        ..c
    };
    let g = play_game(&c, 2).unwrap(); // A (alphabeta) is Black
    assert!(
        g.game.comment(0).unwrap().starts_with("-M1/"),
        "{:?}",
        g.game.comment(0)
    );
    assert!(
        g.game.comment(1).unwrap().starts_with("+M1/"),
        "{:?}",
        g.game.comment(1)
    );
    assert_eq!(g.result, GameResult::WhiteWins);
    assert_eq!(g.wdl_for_a(), wdl(0, 0, 1));
    let text = pgn_out::render(&g, "2026.12.07");
    let parsed = parse_pgn_multi(&text).remove(0).unwrap();
    assert_eq!(parsed.tag("Result"), Some("1-0"));
    assert_eq!(parsed.tag("PlyCount"), Some("2"));
    assert!(
        text.contains("[FEN \"k7/8/1K6/8/8/8/8/7R b - - 0 1\"]"),
        "{text}"
    );
}

fn comment_head_ok(c: &str) -> bool {
    let head = c.split(';').next().unwrap();
    let (score, rest) = head.split_once('/').unwrap();
    let (depth, time) = rest.split_once(' ').unwrap();
    let score_ok = if let Some(m) = score.strip_prefix("+M").or(score.strip_prefix("-M")) {
        m.parse::<u32>().is_ok_and(|m| m >= 1)
    } else {
        (score.starts_with('+') || score.starts_with('-'))
            && score[1..].split_once('.').is_some_and(|(i, f)| {
                i.parse::<u32>().is_ok() && f.len() == 2 && f.parse::<u32>().is_ok()
            })
    };
    score_ok
        && depth.parse::<u32>().is_ok()
        && time
            .strip_suffix('s')
            .is_some_and(|t| t.parse::<f64>().is_ok())
}

#[test]
fn pgn_tags_comments_and_order() {
    let mut c = config(6, openings::builtin());
    c.concurrency = 3;
    c.max_plies = 60;
    let records = run_match(&c, |_| {}).unwrap();
    let mut w = OrderedWriter::new(Vec::new());
    for i in [5usize, 2, 0, 4, 1, 3] {
        w.push(
            records[i].number,
            pgn_out::render(&records[i], "2026.12.07"),
        )
        .unwrap();
    }
    let text = String::from_utf8(w.into_inner()).unwrap();
    let games = parse_pgn_multi(&text);
    assert_eq!(games.len(), 6);
    for (r, parsed) in records.iter().zip(games) {
        let p = parsed.unwrap();
        assert_eq!(p.tag("Round"), Some(r.number.to_string().as_str()));
        assert_eq!(p.tag("White"), Some(r.white.to_string().as_str()));
        assert_eq!(p.tag("Black"), Some(r.black.to_string().as_str()));
        assert_eq!(p.tag("Result"), Some(r.result.as_pgn()));
        assert_eq!(p.result_token(), r.result.as_pgn());
        assert_eq!(
            p.tag("PlyCount"),
            Some(r.game.ply_count().to_string().as_str())
        );
        assert_eq!(p.tag("Termination"), Some(r.termination.pgn_tag()));
        match r.termination {
            Termination::Rules(_) => {
                let o = r.game.outcome().unwrap();
                assert_eq!(o.result, r.result);
            }
            Termination::MaxPlies => {
                assert_eq!(r.result, GameResult::Draw);
                assert_eq!(r.game.ply_count(), 60);
                assert!(r.game.outcome().is_none());
                // cutechess-cli style: the note ends the last move's comment.
                assert_eq!(p.game_comment(), None);
                let last = p.comment(p.ply_count() - 1).unwrap();
                assert!(
                    last.ends_with(", Draw by adjudication after 60 plies"),
                    "{last}"
                );
            }
            Termination::IllegalMove => panic!("illegal move"),
        }
        let book = openings::builtin()
            .into_iter()
            .find(|o| o.name == r.opening)
            .unwrap()
            .moves
            .len();
        for ply in 0..p.ply_count() {
            let comment = p.comment(ply);
            if ply < book {
                assert_eq!(comment, None, "book ply {ply}");
            } else {
                let c = comment.unwrap_or_else(|| panic!("no comment at ply {ply}"));
                assert!(comment_head_ok(c), "bad comment {c:?}");
            }
        }
    }
}

#[test]
fn threefold_repetition_is_reported_as_rules_draw() {
    // Bare kings + rooks shuffle; deterministic depth-1 engines repeat.
    let mut c = config(2, vec![fen_opening("r3k3/8/8/8/8/8/8/R3K3 w - - 0 1")]);
    c.engine_b = EngineSpec::ALPHABETA;
    c.limits_a = Limits::depth(1);
    c.limits_b = Limits::depth(1);
    let records = run_match(&c, |_| {}).unwrap();
    for r in &records {
        eprintln!("{} {:?} {}", r.number, r.termination, r.game.ply_count());
        if r.termination == Termination::Rules(OutcomeReason::ThreefoldRepetition) {
            assert_eq!(r.result, GameResult::Draw);
            assert_eq!(r.termination.pgn_tag(), "normal");
            let text = pgn_out::render(r, "2026.12.07");
            assert!(text.trim_end().ends_with("1/2-1/2"), "{text}");
        }
    }
}

#[test]
fn winning_side_avoids_repetition_with_history() {
    // K+Q vs K: with game history the winning engine must not walk into a
    // threefold repetition.
    let mut c = config(2, vec![fen_opening("8/8/8/4k3/8/8/8/3QK3 w - - 0 1")]);
    c.engine_b = EngineSpec::ALPHABETA;
    c.limits_a = Limits::depth(3);
    c.limits_b = Limits::depth(3);
    c.max_plies = 200;
    let records = run_match(&c, |_| {}).unwrap();
    for r in &records {
        eprintln!("{} {:?} {}", r.number, r.termination, r.game.ply_count());
        assert_ne!(
            r.termination,
            Termination::Rules(OutcomeReason::ThreefoldRepetition),
            "game {}",
            r.number
        );
    }
}

/// Same position and history as move 8 of the game above, given to a fresh
/// engine (empty transposition table): it avoids 8.Kf2, which allows
/// 8...Kc6 threefold. Together with the test above this checks both that
/// the arena passes the game history and that a persistent engine's table
/// does not hide the repetition (graph history interaction).
#[test]
fn fresh_engine_with_same_history_avoids_the_repetition() {
    use engine::{AlphaBeta, Engine};
    let mut g = Game::from_fen("8/8/8/4k3/8/8/8/3QK3 w - - 0 1").unwrap();
    for m in "Qd3 Ke6 Qe4+ Kd6 Kf2 Kc5 Qe5+ Kc6 Ke3 Kd7 Kf2 Kc6 Ke3 Kd7".split_whitespace() {
        g.push_san(m).unwrap();
    }
    let mut e = AlphaBeta::new();
    let (_, before) = g.hash_history().split_last().unwrap();
    e.set_history(before);
    let t = e.think(g.position(), Limits::depth(3), &mut |_| {});
    let san = chess_core::to_san(g.position(), t.best_move);
    assert_ne!(san, "Kf2");
    assert!(t.score_cp > 500, "{san} {}", t.score_cp);
}
