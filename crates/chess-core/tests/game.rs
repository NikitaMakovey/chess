//! Game record tests: push/pop, comments, replay, and the game-ending rules
//! (checkmate, stalemate, repetition, fifty-move rule, insufficient material).

use chess_core::{Game, GameError, GameResult, Move, Outcome, OutcomeReason, Position};

fn play(game: &mut Game, sans: &[&str]) {
    for s in sans {
        game.push_san(s)
            .unwrap_or_else(|e| panic!("{s}: {e} in {:?}", game.position()));
    }
}

fn draw(reason: OutcomeReason) -> Option<Outcome> {
    Some(Outcome {
        result: GameResult::Draw,
        reason,
    })
}

#[test]
fn push_pop_and_replay() {
    let mut g = Game::new();
    assert_eq!(g.ply_count(), 0);
    assert!(g.pop().is_none());
    let e4 = g.push_uci("e2e4").unwrap();
    g.push_san("e5").unwrap();
    g.push_san("Nf3").unwrap();
    assert_eq!(g.ply_count(), 3);
    assert_eq!(g.moves()[0].mv, e4);
    assert_eq!(g.hash_history().len(), 4);
    assert_eq!(g.hash_history()[3], g.position().hash());

    g.set_comment(1, Some("symmetrical".into())).unwrap();
    assert_eq!(g.comment(1), Some("symmetrical"));
    assert_eq!(g.set_comment(3, None), Err(GameError::NoSuchPly(3)));

    let after2 = g.position_at(2).unwrap();
    assert_eq!(
        after2.to_fen(),
        "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq e6 0 2"
    );
    assert_eq!(g.position_at(0).unwrap(), Position::startpos());
    assert_eq!(g.position_at(3).unwrap(), *g.position());
    assert!(g.position_at(4).is_none());

    let popped = g.pop().unwrap();
    assert_eq!(popped.mv.to_uci(), "g1f3");
    assert_eq!(*g.position(), after2);
    assert_eq!(g.hash_history().len(), 3);
    let popped = g.pop().unwrap();
    assert_eq!(popped.comment.as_deref(), Some("symmetrical"));
    g.pop().unwrap();
    assert_eq!(*g.position(), Position::startpos());
    assert_eq!(g.hash_history(), &[Position::startpos().hash()]);
}

#[test]
fn illegal_pushes_are_rejected() {
    let mut g = Game::new();
    assert!(matches!(g.push_san("e5"), Err(GameError::San(_))));
    assert!(matches!(g.push_uci("e2e5"), Err(GameError::Uci(_))));
    assert!(matches!(g.push_uci("garbage"), Err(GameError::Uci(_))));
    let other = Position::from_fen("4k3/8/8/8/8/8/8/R3K3 w - - 0 1").unwrap();
    let ra8 = other.parse_uci("a1a8").unwrap();
    assert_eq!(g.push(ra8), Err(GameError::IllegalMove(ra8)));
    assert_eq!(*g.position(), Position::startpos());
    assert_eq!(g.ply_count(), 0);
}

#[test]
fn fools_mate() {
    let mut g = Game::new();
    play(&mut g, &["f3", "e5", "g4"]);
    assert_eq!(g.outcome(), None);
    play(&mut g, &["Qh4#"]);
    assert_eq!(
        g.outcome(),
        Some(Outcome {
            result: GameResult::BlackWins,
            reason: OutcomeReason::Checkmate
        })
    );
    assert!(g.position().is_checkmate());
    assert_eq!(g.result_token(), "0-1");
    // No moves after the end.
    assert!(g.push_san("Kf2").is_err());
}

#[test]
fn back_rank_mate() {
    let mut g = Game::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1").unwrap();
    play(&mut g, &["Ra8#"]);
    assert_eq!(g.outcome().unwrap().result, GameResult::WhiteWins);
    assert_eq!(g.outcome().unwrap().reason, OutcomeReason::Checkmate);
}

#[test]
fn stalemate() {
    let mut g = Game::from_fen("7k/8/4Q3/6K1/8/8/8/8 w - - 0 1").unwrap();
    assert_eq!(g.outcome(), None);
    play(&mut g, &["Qf7"]);
    assert_eq!(g.outcome(), draw(OutcomeReason::Stalemate));
    assert!(g.position().is_stalemate());
    // Nothing can be played; push reports the outcome before legality.
    assert!(matches!(g.push(Move::NULL), Err(GameError::GameOver(_))));
    assert!(g.push_san("Kh7").is_err());
}

#[test]
fn threefold_by_knight_shuffle() {
    let mut g = Game::new();
    let shuffle = ["Nf3", "Nf6", "Ng1", "Ng8"];
    play(&mut g, &shuffle);
    assert_eq!(g.repetition_count(), 2);
    assert!(g.is_repetition(2));
    assert!(!g.is_repetition(3));
    play(&mut g, &shuffle[..3]);
    assert_eq!(g.outcome(), None);
    play(&mut g, &shuffle[3..]);
    assert_eq!(g.repetition_count(), 3);
    assert!(g.is_repetition(3));
    assert_eq!(g.outcome(), draw(OutcomeReason::ThreefoldRepetition));
    assert_eq!(g.result_token(), "1/2-1/2");
    // The game ended automatically.
    assert!(matches!(
        g.push_san("e4"),
        Err(GameError::GameOver(Outcome {
            reason: OutcomeReason::ThreefoldRepetition,
            ..
        }))
    ));
    // Undoing the last move resumes the game.
    g.pop();
    assert_eq!(g.outcome(), None);
}

#[test]
fn repetition_respects_irreversible_moves() {
    // The same piece placement before and after a pawn move never counts.
    let mut g = Game::new();
    play(&mut g, &["Nf3", "Nf6", "Ng1", "Ng8", "e4", "e5"]);
    play(&mut g, &["Nf3", "Nf6", "Ng1", "Ng8"]);
    assert_eq!(g.repetition_count(), 2);
    // Castling rights lost by a king walk make positions differ.
    let mut g = Game::from_fen("4k3/8/8/8/8/8/8/R3K3 w Q - 0 1").unwrap();
    play(&mut g, &["Kd1", "Kd8", "Ke1", "Ke8"]);
    assert_eq!(g.repetition_count(), 1);
    play(&mut g, &["Kd1", "Kd8", "Ke1", "Ke8"]);
    assert_eq!(g.repetition_count(), 2);
}

#[test]
fn en_passant_affects_repetition() {
    // After e2-e4 Black's d4 pawn can take en passant, so that position
    // differs from the later ones with the same placement.
    let fen = "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1";
    let mut g = Game::from_fen(fen).unwrap();
    play(&mut g, &["e4"]);
    let cycle = ["Ke7", "Kf2", "Ke8", "Ke1"];
    play(&mut g, &cycle);
    assert_eq!(g.repetition_count(), 1);
    play(&mut g, &cycle);
    // Third occurrence of the placement, but the first one had en passant.
    assert_eq!(g.repetition_count(), 2);
    assert_eq!(g.outcome(), None);

    // Without a capturing pawn the en-passant square is irrelevant and the
    // first position already counts.
    let fen = "4k3/8/8/8/p7/8/4P3/4K3 w - - 0 1";
    let mut g = Game::from_fen(fen).unwrap();
    play(&mut g, &["e4"]);
    play(&mut g, &cycle);
    assert_eq!(g.repetition_count(), 2);
    play(&mut g, &cycle);
    assert_eq!(g.repetition_count(), 3);
    assert_eq!(g.outcome(), draw(OutcomeReason::ThreefoldRepetition));
}

#[test]
fn fifty_move_rule() {
    // 99 half-moves played; a quiet move makes it 100.
    let fen = "6k1/5ppp/8/8/8/8/8/R5K1 w - - 99 80";
    let mut g = Game::from_fen(fen).unwrap();
    assert_eq!(g.outcome(), None);
    play(&mut g, &["Ra7"]);
    assert_eq!(g.outcome(), draw(OutcomeReason::FiftyMoveRule));
    assert!(g.push_san("h6").is_err());

    // Checkmate on the 100th half-move takes priority.
    let mut g = Game::from_fen(fen).unwrap();
    play(&mut g, &["Ra8#"]);
    assert_eq!(g.position().halfmove_clock(), 100);
    assert_eq!(
        g.outcome(),
        Some(Outcome {
            result: GameResult::WhiteWins,
            reason: OutcomeReason::Checkmate
        })
    );

    // A pawn move resets the clock.
    let mut g = Game::from_fen("6k1/5ppp/8/8/8/8/7P/R5K1 w - - 99 80").unwrap();
    play(&mut g, &["h3"]);
    assert_eq!(g.outcome(), None);

    // A position already past 150 half-moves.
    let g = Game::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 150 120").unwrap();
    assert_eq!(g.outcome(), draw(OutcomeReason::SeventyFiveMoveRule));
}

#[test]
fn insufficient_material() {
    let g = Game::from_fen("4k3/8/8/8/8/8/8/4KN2 w - - 0 1").unwrap();
    assert_eq!(g.outcome(), draw(OutcomeReason::InsufficientMaterial));
    // Capturing the last pawn ends the game.
    let mut g = Game::from_fen("4k3/8/8/8/8/8/3p4/4K3 w - - 0 1").unwrap();
    assert_eq!(g.outcome(), None);
    play(&mut g, &["Kxd2"]);
    assert_eq!(g.outcome(), draw(OutcomeReason::InsufficientMaterial));
}

#[test]
fn tags() {
    let mut g = Game::new();
    let names: Vec<&str> = g.tags().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["Event", "Site", "Date", "Round", "White", "Black", "Result"]
    );
    assert_eq!(g.tag("Date"), Some("????.??.??"));
    g.set_tag("White", "Engine A").unwrap();
    g.set_tag("Annotator", "Explainer").unwrap();
    assert_eq!(g.tag("White"), Some("Engine A"));
    assert_eq!(g.tags()[4].1, "Engine A");
    assert_eq!(g.tags().last().unwrap().0, "Annotator");
    assert!(g.set_tag("bad name", "x").is_err());
    assert!(g.set_tag("", "x").is_err());
    assert_eq!(g.remove_tag("Annotator").as_deref(), Some("Explainer"));
    assert_eq!(g.tag("Annotator"), None);
    // A resignation recorded in the Result tag is reported when the rules
    // have not decided the game.
    g.set_tag("Result", "1-0").unwrap();
    assert_eq!(g.result_token(), "1-0");
    g.set_tag("Result", "junk").unwrap();
    assert_eq!(g.result_token(), "*");
}
