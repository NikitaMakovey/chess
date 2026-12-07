//! Every sentence the engine generates (candidate reasons, summary,
//! opponent read) must state only facts that hold on the board and in the
//! search data.

use chess_core::{Color, Move, PieceKind, Position, to_san};
use engine::explain::{format_pawns, format_score, move_label, piece_name, side_name, term_phrase};
use engine::{AlphaBeta, Engine, EvalTerm, Limits, Thought, Weights, breakdown};

/// Opening, tactics, hanging pieces, mates, endgames; both sides to move.
const FENS: &[&str] = &[
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R b KQkq - 3 3",
    "4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1",
    "3qk3/8/8/3N4/8/8/8/4K3 b - - 0 1",
    "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
    "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 4 4",
    "6k1/5ppp/8/8/8/8/5PPP/3R2K1 b - - 0 1",
    "r1b2k1r/ppp1bppp/8/1B1Q4/5q2/2P5/PPP2PPP/R3R1K1 w - - 1 1",
    "8/5k2/8/3P4/8/8/5K2/8 w - - 0 1",
    "8/8/4k3/8/8/3K4/3P4/8 b - - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
    "r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2PP1N2/PP3PPP/RNBQ1RK1 w - - 0 7",
    "7k/8/8/4p3/3N4/8/6PP/7K w - - 0 1",
    "2r3k1/5ppp/8/8/8/8/5PPP/1R4K1 w - - 0 1",
];

fn think(fen: &str, depth: u8, candidates: usize) -> (Position, Thought) {
    let pos = Position::from_fen(fen).unwrap();
    let t = AlphaBeta::new().with_candidate_count(candidates).think(
        &pos,
        Limits::depth(depth),
        &mut |_| {},
    );
    (pos, t)
}

fn net(t: &EvalTerm, c: Color) -> i32 {
    match c {
        Color::White => t.white - t.black,
        Color::Black => t.black - t.white,
    }
}

fn leaf(pos: &Position, moves: &[Move]) -> Position {
    let mut p = *pos;
    for &m in moves {
        p.make_move(m);
    }
    p
}

fn kind_named(name: &str) -> PieceKind {
    PieceKind::ALL
        .into_iter()
        .find(|&k| piece_name(k) == name)
        .unwrap()
}

/// The chosen move's reason: board facts and term changes are true.
fn check_chosen(pos: &Position, t: &Thought, w: &Weights) {
    let us = pos.side_to_move();
    let reason = &t.candidates[0].reason;
    let after = pos.with_move(t.best_move);

    // "captures a X": the captured piece really is an X.
    if let Some(i) = reason.find("captures a ") {
        let name = reason[i + 11..].split([',', ';']).next().unwrap();
        let captured = if t.best_move.is_en_passant() {
            Some(PieceKind::Pawn)
        } else {
            pos.piece_at(t.best_move.to()).map(|p| p.kind)
        };
        assert_eq!(captured, Some(kind_named(name)), "{reason}");
    }
    assert_eq!(
        reason.contains("checkmates"),
        after.is_checkmate(),
        "{reason}"
    );
    assert_eq!(
        reason.contains("gives check"),
        after.is_check() && !after.is_checkmate(),
        "{reason}"
    );
    // "threatens the X on sq": an enemy X stands there and we attack it.
    for part in reason.split("threatens the ").skip(1) {
        let mut it = part.split(' ');
        let kind = kind_named(it.next().unwrap());
        assert_eq!(it.next(), Some("on"));
        let sq_name: String = it.next().unwrap().chars().take(2).collect();
        let sq = chess_core::Square::all()
            .find(|s| s.to_string() == sq_name)
            .unwrap();
        let piece = after.piece_at(sq).unwrap();
        assert_eq!((piece.color, piece.kind), (!us, kind), "{reason}");
        assert!(after.is_square_attacked(sq, us), "{reason}");
    }
    // Mate claims agree with mate_in.
    match t.mate_in {
        Some(n) if n > 1 => assert!(reason.contains(&format!("mates in {n}")), "{reason}"),
        _ => assert!(!reason.contains("mates in"), "{reason}"),
    }
    // Named term changes are the two largest gains from the root to the
    // end of the principal variation, with the measured values.
    if t.mate_in.is_none() {
        let end = breakdown(&leaf(pos, &t.principal_variation), w);
        let mut gains: Vec<(&str, i32)> = t
            .eval_breakdown
            .iter()
            .zip(&end)
            .map(|(b, a)| (a.name.as_str(), net(a, us) - net(b, us)))
            .filter(|&(_, d)| d >= 5)
            .collect();
        gains.sort_by_key(|&(_, d)| std::cmp::Reverse(d));
        let text: Vec<String> = gains
            .iter()
            .take(2)
            .map(|&(n, d)| format!("{} {}", term_phrase(n), format_pawns(d)))
            .collect();
        if !text.is_empty() {
            assert!(reason.contains(&text.join(", ")), "{reason} vs {text:?}");
        }
    }
}

/// Rejected candidates: the stated difference is non-zero and negative.
fn check_rejected(t: &Thought) {
    let best = t.candidates[0].score_cp;
    for c in &t.candidates[1..] {
        if c.reason.contains(" rejected") && t.mate_in.is_none() && !c.reason.contains("mate") {
            let diff = c.score_cp - best;
            assert!(diff < 0, "{}", c.reason);
            assert!(
                !c.reason.ends_with("(0.0)"),
                "rejected move shown with a 0.0 difference (actual {diff} cp): {}",
                c.reason
            );
        }
    }
}

/// Summary: score bucket and sign, plan moves, key term.
fn check_summary(pos: &Position, t: &Thought) {
    let us = pos.side_to_move();
    let s = &t.summary;
    match t.mate_in {
        Some(n) if n > 0 => assert!(s.starts_with(&format!("{} mates in {n}", side_name(us)))),
        Some(n) => assert!(s.starts_with(&format!("{} mates in {}", side_name(!us), -n))),
        None if t.score_cp.abs() <= 25 => assert!(s.starts_with("Equal position"), "{s}"),
        None => {
            let side = if t.score_cp > 0 { us } else { !us };
            assert!(s.starts_with(side_name(side)), "{s}");
            assert!(
                s.contains(&format!("({})", format_pawns(t.score_cp.abs()))),
                "{s}"
            );
        }
    }
    // The plan consists of the side to move's moves along the PV.
    let mut p = *pos;
    for (i, &m) in t.principal_variation.iter().enumerate().take(5) {
        if i % 2 == 0 {
            assert!(s.contains(&move_label(&p, m)), "{s}");
        }
        p.make_move(m);
    }
    // Perspective: "plans ..." must belong to the side that is named. When
    // the summary names the opponent ("White is winning: plans ...g5"), the
    // plan reads as the opponent's.
    let named_other = s.starts_with(side_name(!us));
    if named_other {
        assert!(
            !s.contains(": plans ") && !s.contains("; plans "),
            "plan of {} attributed to {}: {s}",
            side_name(us),
            side_name(!us)
        );
    }
}

#[test]
fn explanations_are_true_on_diverse_positions() {
    let w = Weights::default();
    let mut failures = Vec::new();
    for fen in FENS {
        let (pos, t) = think(fen, 4, 6);
        let run = std::panic::catch_unwind(|| {
            check_chosen(&pos, &t, &w);
        });
        if run.is_err() {
            failures.push(format!("{fen}: {:?}", t.candidates));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn rejected_moves_never_show_zero_difference() {
    // E.g. Kf8 scores 4 cp below g5 at depth 5 but is shown as
    // "Kf8 rejected: ... (0.0)"; at depth 4 Nc3/d4/Nf3 from the start
    // position are 2 cp below e4 and shown as "rejected ... (0.0)".
    let (_, t) = think("6k1/5ppp/8/8/8/8/5PPP/3R2K1 b - - 0 1", 5, 4);
    check_rejected(&t);
    for fen in FENS {
        let (_, t) = think(fen, 4, 6);
        check_rejected(&t);
    }
}

#[test]
fn summary_plan_is_attributed_to_the_side_to_move() {
    for fen in FENS {
        let (pos, t) = think(fen, 4, 0);
        check_summary(&pos, &t);
    }
}

#[test]
fn promotion_is_not_reported_as_losing_a_pawn() {
    // Rb5 lets ...a1=Q+ through: Black's pawn becomes a queen. The reason
    // says White "loses material for a pawn", i.e. that White got a pawn.
    let (pos, t) = think("7k/8/8/8/8/8/p7/1R5K w - - 0 1", 4, 64);
    for c in &t.candidates[1..] {
        let after = pos.with_move(c.mv);
        let promotes = after.legal_moves().iter().any(|m| m.promotion().is_some());
        if promotes && c.reason.contains("a1=Q") {
            assert!(!c.reason.contains("for a pawn"), "{}", c.reason);
        }
    }
}

#[test]
fn opponent_reads_are_true_in_engine_games() {
    let w = Weights::default();
    for fen in [FENS[0], FENS[1], FENS[10], FENS[12], FENS[8]] {
        let mut pos = Position::from_fen(fen).unwrap();
        let mut engines = [AlphaBeta::new(), AlphaBeta::new()];
        // Per engine: (position after its move, its score, expected reply).
        let mut memory: [Option<(Position, i32, Option<Move>)>; 2] = [None, None];
        let mut history = Vec::new();
        for _ in 0..8 {
            let i = pos.side_to_move().index();
            engines[i].set_history(&history);
            let t = engines[i].think(&pos, Limits::depth(3), &mut |_| {});
            if t.best_move.is_null() {
                break;
            }
            match (&memory[i], &t.opponent_read) {
                (None, read) => assert_eq!(read, &None),
                (Some((before, prev, expected)), read) => {
                    let read = read.as_ref().unwrap();
                    let them = before.side_to_move();
                    let mv = before
                        .legal_moves()
                        .iter()
                        .copied()
                        .find(|&m| before.with_move(m).hash() == pos.hash())
                        .unwrap();
                    let head = format!("{} played {}", side_name(them), move_label(before, mv));
                    assert!(read.starts_with(&head), "{read} vs {head}");
                    if let Some(captured) = before.piece_at(mv.to()).filter(|_| mv.is_capture()) {
                        let text =
                            format!("captured our {} on {}", piece_name(captured.kind), mv.to());
                        assert!(read.contains(&text), "{read}");
                    }
                    assert_eq!(read.contains("gave check"), pos.is_check(), "{read}");
                    match expected {
                        Some(e) if *e == mv => assert!(read.contains("; as expected"), "{read}"),
                        Some(e) => assert!(
                            read.contains(&format!("we expected {}", move_label(before, *e))),
                            "{read}"
                        ),
                        None => {}
                    }
                    let tail = format!(
                        "our score {} -> {}",
                        format_score(*prev),
                        format_score(t.score_cp)
                    );
                    assert!(read.ends_with(&tail), "{read} vs {tail}");
                    // The largest term change of the opponent's move.
                    let b0 = breakdown(before, &w);
                    let b1 = breakdown(&pos, &w);
                    let best = b0
                        .iter()
                        .zip(&b1)
                        .map(|(a, b)| (b.name.as_str(), net(b, them) - net(a, them)))
                        .filter(|&(_, d)| d.abs() >= 5)
                        .max_by_key(|&(_, d)| d.abs());
                    if let Some((name, d)) = best {
                        let text = format!(
                            "{} {} for {}",
                            term_phrase(name),
                            format_pawns(d),
                            side_name(them)
                        );
                        assert!(read.contains(&text), "{read} vs {text}");
                    }
                }
            }
            memory[i] = Some((
                pos.with_move(t.best_move),
                t.score_cp,
                t.principal_variation.get(1).copied(),
            ));
            history.push(pos.hash());
            // Sanity for SAN of the chosen move in this position.
            assert!(!to_san(&pos, t.best_move).is_empty());
            pos.make_move(t.best_move);
        }
    }
}
