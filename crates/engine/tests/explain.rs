//! The explanation layer: candidates, reasons, summary, opponent read.

use chess_core::{Move, Position, to_san};
use engine::explain::{format_pawns, move_label};
use engine::{AlphaBeta, Engine, Limits, Thought};

fn think(engine: &mut AlphaBeta, fen: &str, depth: u8) -> (Position, Thought) {
    let pos = Position::from_fen(fen).unwrap();
    let t = engine.think(&pos, Limits::depth(depth), &mut |_| {});
    (pos, t)
}

/// The "after X" move label in a reason, if any.
fn after_label(reason: &str) -> Option<&str> {
    let rest = &reason[reason.find("after ")? + 6..];
    Some(rest.split([',', ' ', ';', ')']).next().unwrap_or(rest))
}

/// Structural properties every final thought must have.
fn check_structure(pos: &Position, t: &Thought) {
    assert!(!t.summary.is_empty());
    assert!(!t.candidates.is_empty(), "{t:?}");
    let mut p = *pos;
    for &mv in &t.principal_variation {
        assert!(p.is_legal(mv), "illegal PV move {mv} in {t:?}");
        p.make_move(mv);
    }
    assert_eq!(t.principal_variation.first(), Some(&t.best_move));

    let best = &t.candidates[0];
    assert_eq!(best.mv, t.best_move);
    assert_eq!(best.score_cp, t.score_cp);
    assert!(
        t.candidates
            .windows(2)
            .all(|w| w[0].score_cp >= w[1].score_cp),
        "{:?}",
        t.candidates
    );
    let best_san = to_san(pos, best.mv);
    assert!(
        best.reason.starts_with(&format!("{best_san} (best)")),
        "{}",
        best.reason
    );
    if let Some(&reply) = t.principal_variation.get(1) {
        let label = move_label(&pos.with_move(best.mv), reply);
        assert!(
            best.reason.contains(&label),
            "{} lacks {label}",
            best.reason
        );
    }

    for c in &t.candidates[1..] {
        assert!(pos.is_legal(c.mv));
        assert!(!c.reason.is_empty());
        let san = to_san(pos, c.mv);
        assert!(c.reason.starts_with(&san), "{} vs {san}", c.reason);
        // The quoted reply is a legal reply to the candidate.
        if let Some(label) = after_label(&c.reason) {
            let after = pos.with_move(c.mv);
            let replies: Vec<String> = after
                .legal_moves()
                .iter()
                .map(|&m| move_label(&after, m))
                .collect();
            // Material-loss reasons may quote a later capture of the line.
            if !c.reason.contains(" loses ") {
                assert!(replies.iter().any(|r| r == label), "{} : {label}", c.reason);
            }
        }
        // The number in parentheses is the score difference to the best;
        // differences that round to 0.0 pawns are stated in centipawns.
        let mates = t.mate_in.is_some() || c.reason.contains("mate in");
        let cp = c.score_cp - best.score_cp;
        if cp != 0 && cp.abs() < 5 && !mates {
            let text = format!("(practically equal): {} cp below", cp.abs());
            assert!(c.reason.contains(&text), "{} vs {text}", c.reason);
        } else if !mates {
            let diff = format_pawns(c.score_cp - best.score_cp);
            assert!(
                c.reason.ends_with(&format!("({diff})")),
                "{} vs {diff}",
                c.reason
            );
        }
    }
    if let Some(n) = t.mate_in {
        assert!(
            t.summary.contains(&format!("mates in {}", n.abs())),
            "{}",
            t.summary
        );
    }
}

#[test]
fn hand_picked_positions_have_consistent_explanations() {
    for (fen, depth) in [
        // Hanging knight.
        ("4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1", 4),
        // Mate threat (back rank) and mate in 2.
        ("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", 3),
        ("kbK5/pp6/1P6/8/8/8/8/R7 w - - 0 1", 4),
        // Knight fork.
        ("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", 4),
        // Quiet opening.
        (
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            4,
        ),
        (
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
            4,
        ),
        // Endgame with a passed pawn.
        ("8/5k2/8/3P4/8/8/5K2/8 w - - 0 1", 6),
        // Middlegame (Kiwipete).
        (
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            4,
        ),
    ] {
        let (pos, t) = think(&mut AlphaBeta::new(), fen, depth);
        check_structure(&pos, &t);
        assert_eq!(t.candidates.len(), 4.min(pos.legal_moves().len()), "{fen}");
    }
}

#[test]
fn chosen_move_facts() {
    // Nc7+ forks king and rook.
    let (_, t) = think(&mut AlphaBeta::new(), "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", 4);
    let reason = &t.candidates[0].reason;
    assert!(reason.starts_with("Nc7+ (best)"), "{reason}");
    assert!(reason.contains("gives check"), "{reason}");
    assert!(reason.contains("threatens the rook on a8"), "{reason}");

    // Qxd5 captures the hanging knight.
    let (_, t) = think(&mut AlphaBeta::new(), "4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1", 4);
    assert!(
        t.candidates[0]
            .reason
            .starts_with("Qxd5 (best): captures a knight")
    );
    assert!(t.summary.starts_with("White is winning"), "{}", t.summary);
    assert!(t.summary.contains("plans Qxd5"), "{}", t.summary);
}

#[test]
fn mate_wording() {
    let (_, t) = think(
        &mut AlphaBeta::new(),
        "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1",
        3,
    );
    assert!(t.candidates[0].reason.contains("checkmates"));
    assert!(t.summary.starts_with("White mates in 1"), "{}", t.summary);
    assert!(
        t.candidates[1..]
            .iter()
            .all(|c| c.reason.contains("misses mate in 1")),
        "{:?}",
        t.candidates
    );

    // The mated side's summary and candidates.
    let (_, t) = think(&mut AlphaBeta::new(), "kbK5/pp6/RP6/8/8/8/8/8 b - - 0 1", 4);
    assert!(t.summary.starts_with("White mates in 1"), "{}", t.summary);
    let mut e = AlphaBeta::new().with_candidate_count(10);
    let (pos, t) = think(&mut e, "6k1/5ppp/8/8/8/8/5PPP/3R2K1 b - - 0 1", 4);
    check_structure(&pos, &t);
    // Some black moves allow the back-rank mate.
    assert!(
        t.candidates
            .iter()
            .any(|c| c.reason.contains("allows mate in")),
        "{:?}",
        t.candidates
    );
}

#[test]
fn blunder_is_explained_as_material_loss() {
    // The knight on d4 is attacked by the e5 pawn; king moves lose it.
    let mut e = AlphaBeta::new().with_candidate_count(64);
    let (pos, t) = think(&mut e, "7k/8/8/4p3/3N4/8/6PP/7K w - - 0 1", 4);
    check_structure(&pos, &t);
    assert_eq!(t.candidates.len(), pos.legal_moves().len());
    let kg1 = t
        .candidates
        .iter()
        .find(|c| to_san(&pos, c.mv) == "Kg1")
        .unwrap();
    assert!(
        kg1.reason.starts_with("Kg1 rejected: loses a knight") && kg1.reason.contains("...exd4"),
        "{}",
        kg1.reason
    );
}

#[test]
fn candidates_configurable_and_streaming_thoughts_are_cheap() {
    let pos = Position::startpos();
    let mut updates = Vec::new();
    let t = AlphaBeta::new()
        .with_candidate_count(2)
        .think(&pos, Limits::depth(3), &mut |u| updates.push(u.clone()));
    assert_eq!(t.candidates.len(), 2);
    assert_eq!(updates.len(), 3);
    for u in &updates {
        assert!(u.candidates.is_empty());
        assert!(!u.summary.is_empty());
        assert!(!u.principal_variation.is_empty());
        assert_eq!(u.eval_breakdown.len(), t.eval_breakdown.len());
    }
    let t = AlphaBeta::new()
        .with_candidate_count(0)
        .think(&pos, Limits::depth(2), &mut |_| {});
    assert!(t.candidates.is_empty());
}

#[test]
fn opponent_read_detects_capture_and_expectation() {
    // Whatever White plays, ...Rxa-pawn stays available.
    let fen = "4k3/r7/8/8/8/8/P7/1R2K3 w - - 0 1";
    let pos = Position::from_fen(fen).unwrap();
    let mut e = AlphaBeta::new();
    let first = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert_eq!(first.opponent_read, None);
    let after = pos.with_move(first.best_move);
    let expected = first.principal_variation[1];

    // A capture different from the expected reply (or the expected capture).
    let capture = after
        .legal_moves()
        .iter()
        .copied()
        .find(|m| m.is_capture())
        .unwrap();
    let mut e2 = AlphaBeta::new();
    e2.think(&pos, Limits::depth(4), &mut |_| {});
    let t = e2.think(&after.with_move(capture), Limits::depth(3), &mut |_| {});
    let read = t.opponent_read.unwrap();
    let label = move_label(&after, capture);
    assert!(
        read.starts_with(&format!("Black played {label} (captured our pawn")),
        "{read}"
    );
    if capture == expected {
        assert!(read.contains("; as expected"), "{read}");
    } else {
        let exp = move_label(&after, expected);
        assert!(
            read.contains(&format!("unexpected; we expected {exp}")),
            "{read}"
        );
    }
    assert!(read.contains("our score"), "{read}");

    // The expected reply is recognised as such.
    let t = e.think(&after.with_move(expected), Limits::depth(3), &mut |_| {});
    assert!(t.opponent_read.unwrap().contains("; as expected"));

    // An unrelated position (or a new game) gives no read.
    let t = e.think(&Position::startpos(), Limits::depth(2), &mut |_| {});
    assert_eq!(t.opponent_read, None);
    e.think(&pos, Limits::depth(2), &mut |_| {});
    e.new_game();
    let t = e.think(&after.with_move(expected), Limits::depth(2), &mut |_| {});
    assert_eq!(t.opponent_read, None);
}

#[test]
fn unexpected_reply_is_flagged() {
    let pos = Position::startpos();
    let mut e = AlphaBeta::new();
    let first = e.think(&pos, Limits::depth(4), &mut |_| {});
    let after = pos.with_move(first.best_move);
    let expected = first.principal_variation[1];
    let other: Move = after
        .legal_moves()
        .iter()
        .copied()
        .find(|&m| m != expected)
        .unwrap();
    let t = e.think(&after.with_move(other), Limits::depth(3), &mut |_| {});
    let read = t.opponent_read.unwrap();
    let exp = move_label(&after, expected);
    assert!(read.starts_with(&format!("Black played {}", move_label(&after, other))));
    assert!(
        read.contains(&format!("unexpected; we expected {exp}")),
        "{read}"
    );
}

#[test]
fn every_level_produces_full_explanations() {
    let fen = "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R b KQkq - 3 3";
    let pos = Position::from_fen(fen).unwrap();
    for level in 1..=4 {
        let t = AlphaBeta::new().think(&pos, Limits::for_level(level), &mut |_| {});
        check_structure(&pos, &t);
    }
}
