//! API-fitness tests: exercise the public API the way the upcoming
//! engine (alpha-beta, MCTS) and the web UI would, and probe a few
//! robustness edges of the "library never panics" promise.

use chess_core::attacks::{bishop_attacks, knight_attacks, pawn_attacks, rook_attacks};
use chess_core::{
    Bitboard, Color, Game, GenType, Move, MoveList, Piece, PieceKind, Position, Square, Undo, pgn,
};

/// Piece values for a toy evaluation / SEE.
fn value(kind: PieceKind) -> i32 {
    match kind {
        PieceKind::Pawn => 100,
        PieceKind::Knight | PieceKind::Bishop => 300,
        PieceKind::Rook => 500,
        PieceKind::Queen => 900,
        PieceKind::King => 20_000,
    }
}

fn evaluate(pos: &Position) -> i32 {
    let mut score = 0;
    for kind in PieceKind::ALL {
        let diff = pos.pieces(Color::White, kind).count() as i32
            - pos.pieces(Color::Black, kind).count() as i32;
        score += diff * value(kind);
    }
    if pos.side_to_move() == Color::White {
        score
    } else {
        -score
    }
}

/// Swap-list static exchange evaluation built only on public primitives
/// (`attackers_to` with an explicit occupancy, piece bitboards, sliders).
fn see(pos: &Position, m: Move) -> i32 {
    let to = m.to();
    let mut occ = pos.occupied();
    let mut gain = [0i32; 32];
    let mut depth = 0;
    let Some(mover) = pos.piece_at(m.from()) else {
        return 0;
    };
    gain[0] = if m.is_en_passant() {
        value(PieceKind::Pawn)
    } else {
        pos.piece_at(to).map_or(0, |p| value(p.kind))
    };
    let mut attacker_kind = mover.kind;
    let mut side = !mover.color;
    occ ^= Bitboard::from_square(m.from());
    loop {
        depth += 1;
        if depth >= gain.len() {
            break;
        }
        gain[depth] = value(attacker_kind) - gain[depth - 1];
        let attackers = pos.attackers_to(to, occ) & occ & pos.occupied_by(side);
        let Some((kind, sq)) = PieceKind::ALL
            .iter()
            .find_map(|&k| (attackers & pos.pieces(side, k)).lsb().map(|sq| (k, sq)))
        else {
            break;
        };
        occ ^= Bitboard::from_square(sq);
        attacker_kind = kind;
        side = !side;
    }
    while depth > 1 {
        depth -= 1;
        gain[depth - 1] = -(-gain[depth - 1]).max(gain[depth]);
    }
    gain[0]
}

fn quiesce(pos: &mut Position, mut alpha: i32, beta: i32) -> i32 {
    let stand_pat = evaluate(pos);
    if stand_pat >= beta {
        return beta;
    }
    alpha = alpha.max(stand_pat);
    let mut caps = MoveList::new();
    pos.generate_moves(GenType::Captures, &mut caps);
    caps.sort_by_key(|&m| -see(pos, m));
    for &m in &caps {
        let undo: Undo = pos.make_move(m);
        let score = -quiesce(pos, -beta, -alpha);
        pos.unmake_move(m, undo);
        if score >= beta {
            return beta;
        }
        alpha = alpha.max(score);
    }
    alpha
}

fn alpha_beta(pos: &mut Position, depth: u32, mut alpha: i32, beta: i32, tt: &mut Vec<u64>) -> i32 {
    tt.push(pos.hash());
    if depth == 0 {
        return quiesce(pos, alpha, beta);
    }
    let moves = pos.legal_moves();
    if moves.is_empty() {
        return if pos.is_check() { -30_000 } else { 0 };
    }
    // Null-move pruning.
    if depth >= 3 && !pos.is_check() {
        let undo = pos.make_null_move();
        let score = -alpha_beta(pos, depth - 3, -beta, -beta + 1, tt);
        pos.unmake_null_move(undo);
        if score >= beta {
            return beta;
        }
    }
    for &m in &moves {
        let undo = pos.make_move(m);
        let score = -alpha_beta(pos, depth - 1, -beta, -alpha, tt);
        pos.unmake_move(m, undo);
        if score >= beta {
            return beta;
        }
        alpha = alpha.max(score);
    }
    alpha
}

#[test]
fn engine_style_usage() {
    chess_core::attacks::init();
    let mut pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    let before = pos;
    let mut keys = Vec::new();
    let score = alpha_beta(&mut pos, 3, -50_000, 50_000, &mut keys);
    assert_eq!(pos, before, "search must leave the position untouched");
    assert!(score.abs() < 30_000);
    assert!(!keys.is_empty());

    // Attack-table primitives the evaluator would use.
    let e4 = Square::E4;
    assert_eq!(knight_attacks(e4).count(), 8);
    assert!(pawn_attacks(Color::White, e4).contains(Square::D5));
    assert!(rook_attacks(e4, Bitboard::EMPTY).contains(Square::E8));
    assert!(bishop_attacks(e4, pos.occupied()).any());
    assert_eq!(pos.king_square(Color::White), Square::E1);
    assert!(!pos.checkers().any());
}

#[test]
fn see_on_public_primitives() {
    // Rook takes a pawn defended by a pawn: losing exchange.
    let pos = Position::from_fen("4k3/8/2p5/3p4/8/8/8/3RK3 w - - 0 1").unwrap();
    let m = pos.parse_uci("d1d5").unwrap();
    assert_eq!(see(&pos, m), 100 - 500);
    // Undefended pawn: clean win.
    let pos = Position::from_fen("4k3/8/8/3p4/8/8/8/3RK3 w - - 0 1").unwrap();
    let m = pos.parse_uci("d1d5").unwrap();
    assert_eq!(see(&pos, m), 100);
}

#[test]
fn mcts_style_cheap_copy() {
    // Positions are `Copy` and small enough to clone per node.
    assert!(core::mem::size_of::<Position>() <= 512);
    fn assert_send_sync<T: Send + Sync + Copy>() {}
    assert_send_sync::<Position>();
    assert_send_sync::<Move>();

    // Deterministic playout with `with_move` only.
    let mut pos = Position::startpos();
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..200 {
        let moves = pos.legal_moves();
        if moves.is_empty() || pos.is_insufficient_material() {
            break;
        }
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let m = moves[(seed % moves.len() as u64) as usize];
        pos = pos.with_move(m);
        assert!(pos.is_consistent());
    }
}

#[test]
fn ui_style_usage() {
    let mut game = Game::new();
    // Legal destinations from a clicked square.
    let from = Square::G1;
    let targets: Bitboard = game
        .position()
        .legal_moves()
        .iter()
        .filter(|m| m.from() == from)
        .map(|m| m.to())
        .collect();
    assert_eq!(targets.count(), 2);
    assert_eq!(game.position().legal_targets(from), targets);
    assert_eq!(game.position().legal_moves_from(from).len(), 2);
    assert!(game.position().legal_moves_from(Square::G8).is_empty());
    assert!(game.position().legal_moves_from(Square::E4).is_empty());
    assert!(targets.contains(Square::F3));

    let m = game.position().find_move(from, Square::F3, None).unwrap();
    let san = game.position().to_san(m);
    assert_eq!(san, "Nf3");
    game.push(m).unwrap();
    game.set_comment(0, Some("Develops a knight.".to_owned()))
        .unwrap();
    game.push_san("d5").unwrap();
    assert_eq!(
        game.position().piece_at(Square::D5),
        Some(Piece::new(Color::Black, PieceKind::Pawn))
    );
    let fen = game.position().to_fen();
    assert_eq!(Position::from_fen(&fen).unwrap(), *game.position());

    let text = pgn::export(&game);
    assert!(text.contains("1. Nf3 {Develops a knight.} 1... d5 *"));
    let back = Game::from_pgn(&text).unwrap();
    assert_eq!(back.comment(0), Some("Develops a knight."));
    assert_eq!(back.to_pgn(), text);

    // Takeback.
    assert_eq!(game.pop().map(|gm| gm.mv.to_uci()), Some("d7d5".to_owned()));
    assert_eq!(game.ply_count(), 1);
}

#[cfg(feature = "serde")]
#[test]
fn serde_bounds_for_ui_types() {
    fn ser_de<T: serde::Serialize + for<'de> serde::Deserialize<'de>>() {}
    ser_de::<Move>();
    ser_de::<Square>();
    ser_de::<Piece>();
    ser_de::<PieceKind>();
    ser_de::<Color>();
    ser_de::<Position>();
    ser_de::<chess_core::GameMove>();
    ser_de::<chess_core::Outcome>();
}

/// `Square::offset` is a public, documented "never panics" helper, but
/// adding a large delta overflows `i8` (a panic in debug/test builds).
#[test]
fn square_offset_extreme_deltas_return_none() {
    assert_eq!(Square::H1.offset(i8::MAX, 0), None);
    assert_eq!(Square::A8.offset(0, i8::MAX), None);
    assert_eq!(Square::A1.offset(i8::MIN, i8::MIN), None);
}

/// Feeding arbitrary raw moves (e.g. deserialized from an untrusted UI
/// message) into `make_move` must never panic, and every query afterwards
/// must not panic either.
#[test]
fn arbitrary_raw_moves_never_panic() {
    let mut seed = 0xDEAD_BEEF_CAFE_F00Du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..200 {
        let mut pos = Position::startpos();
        for _ in 0..40 {
            let Some(m) = Move::from_raw((next() & 0xFFFF) as u16) else {
                continue;
            };
            let _ = pos.is_legal(m);
            let _ = pos.to_san(m);
            let undo = pos.make_move(m);
            let _ = undo.captured();
            let _ = pos.legal_moves();
            let _ = pos.legal_captures();
            let _ = pos.to_fen();
            let _ = pos.is_checkmate();
            let _ = pos.is_insufficient_material();
            let _ = pos.compute_hash();
            let _ = pos.is_consistent();
            let _ = format!("{pos}");
            if next() % 4 == 0 {
                pos.unmake_move(m, undo);
            }
        }
    }
}

/// `is_legal` (per-square generation) agrees with full generation for
/// arbitrary raw moves along random games, so TT/killer moves can be
/// validated cheaply.
#[test]
fn is_legal_matches_full_generation() {
    let mut seed = 0x0123_4567_89AB_CDEFu64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for fen in [
        chess_core::STARTPOS_FEN,
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    ] {
        let mut pos = Position::from_fen(fen).unwrap();
        for _ in 0..60 {
            let legal = pos.legal_moves();
            if legal.is_empty() {
                break;
            }
            for &m in &legal {
                assert!(pos.is_legal(m), "{m} in {}", pos.to_fen());
            }
            for _ in 0..200 {
                if let Some(m) = Move::from_raw((next() & 0xFFFF) as u16) {
                    assert_eq!(
                        pos.is_legal(m),
                        legal.contains(&m),
                        "{m} in {}",
                        pos.to_fen()
                    );
                }
            }
            let m = legal[(next() % legal.len() as u64) as usize];
            pos.make_move(m);
        }
    }
}

/// `GenType::Tactical` includes quiet promotions (which `Captures` omits),
/// and `Quiets` + `Captures` partition all legal moves.
#[test]
fn tactical_and_quiet_generation() {
    let pos = Position::from_fen("8/4P3/8/8/8/8/k7/4K3 w - - 0 1").unwrap();
    assert!(pos.legal_captures().is_empty());
    let mut tactical = MoveList::new();
    pos.generate_moves(GenType::Tactical, &mut tactical);
    assert_eq!(tactical.len(), 4);
    assert!(tactical.iter().all(|m| m.promotion().is_some()));
    assert_eq!(
        pos.legal_quiets().len() + pos.legal_captures().len(),
        pos.legal_moves().len()
    );
}
