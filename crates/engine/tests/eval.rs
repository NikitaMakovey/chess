//! Evaluation: color symmetry, breakdown identity, weights.

use chess_core::{Color, Position};
use engine::eval::{TERM_NAMES, game_phase};
use engine::{Engine, RandomEngine, Weights, breakdown, evaluate};

const FENS: &[&str] = &[
    chess_core::STARTPOS_FEN,
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "rnbqkbnr/ppp1pppp/8/3pP3/8/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 3",
    "4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1",
    "6k1/5ppp/8/8/8/8/5PPP/3R2K1 b - - 3 40",
];

/// The same position with colors swapped: ranks mirrored, piece colors,
/// side to move, castling rights and en-passant square swapped.
fn mirror_fen(fen: &str) -> String {
    let f: Vec<&str> = fen.split_whitespace().collect();
    let swap = |c: char| {
        if c.is_ascii_uppercase() {
            c.to_ascii_lowercase()
        } else {
            c.to_ascii_uppercase()
        }
    };
    let board: Vec<String> = f[0]
        .split('/')
        .rev()
        .map(|rank| rank.chars().map(swap).collect())
        .collect();
    let side = if f[1] == "w" { "b" } else { "w" };
    let castling = if f[2] == "-" {
        "-".to_string()
    } else {
        let s: String = f[2].chars().map(swap).collect();
        let mut v: Vec<char> = s.chars().collect();
        // Canonical order: KQkq.
        v.sort_by_key(|c| "KQkq".find(*c));
        v.into_iter().collect()
    };
    let ep = if f[3] == "-" {
        "-".to_string()
    } else {
        let b = f[3].as_bytes();
        let rank = if b[1] == b'3' { '6' } else { '3' };
        format!("{}{}", b[0] as char, rank)
    };
    format!(
        "{} {side} {castling} {ep} {} {}",
        board.join("/"),
        f[4],
        f[5]
    )
}

/// Positions from the fixed list plus random playouts from them.
fn positions() -> Vec<Position> {
    let mut out = Vec::new();
    let mut rng = RandomEngine::new(7);
    for fen in FENS {
        let mut pos = Position::from_fen(fen).unwrap();
        out.push(pos);
        for _ in 0..40 {
            let t = rng.think(&pos, Default::default(), &mut |_| {});
            if t.best_move.is_null() {
                break;
            }
            pos = pos.with_move(t.best_move);
            out.push(pos);
        }
    }
    out
}

fn white_pov(pos: &Position, w: &Weights) -> i32 {
    let e = evaluate(pos, w);
    if pos.side_to_move() == Color::White {
        e
    } else {
        -e
    }
}

#[test]
fn mirror_fen_helper() {
    assert_eq!(
        mirror_fen("rnbqkbnr/ppp1pppp/8/3pP3/8/8/PPPP1PPP/RNBQKBNR w Kq d6 0 3"),
        "rnbqkbnr/pppp1ppp/8/8/3Pp3/8/PPP1PPPP/RNBQKBNR b Qk d3 0 3"
    );
}

#[test]
fn evaluation_is_color_symmetric() {
    let weights = Weights::default();
    let all = positions();
    assert!(all.len() > 300);
    for pos in &all {
        let fen = pos.to_fen();
        let mirrored = Position::from_fen(&mirror_fen(&fen)).unwrap();
        assert_eq!(
            evaluate(pos, &weights),
            evaluate(&mirrored, &weights),
            "side-to-move eval differs: {fen}"
        );
        // Term by term, White's and Black's contributions swap.
        let a = breakdown(pos, &weights);
        let b = breakdown(&mirrored, &weights);
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(
                (x.white, x.black),
                (y.black, y.white),
                "{} in {fen}",
                x.name
            );
        }
    }
}

#[test]
fn breakdown_sums_to_evaluation() {
    let weights = [
        Weights::default(),
        Weights {
            material: 80,
            mobility: 250,
            king_safety: 0,
            pawn_structure: 130,
            ..Weights::default()
        },
    ];
    for w in &weights {
        for pos in positions() {
            let terms = breakdown(&pos, w);
            assert_eq!(terms.len(), TERM_NAMES.len());
            let names: Vec<&str> = terms.iter().map(|t| t.name.as_str()).collect();
            assert_eq!(names, TERM_NAMES);
            let sum: i32 = terms.iter().map(|t| t.white - t.black).sum();
            assert_eq!(sum, white_pov(&pos, w), "{}", pos.to_fen());
        }
    }
}

#[test]
fn startpos_is_balanced_and_material_counts() {
    let w = Weights::default();
    let start = Position::startpos();
    assert_eq!(evaluate(&start, &w), 0);
    assert_eq!(game_phase(&start), 24);
    let terms = breakdown(&start, &w);
    assert_eq!(terms[0].name, "Material");
    assert!(terms[0].white > 3900);

    // A queen up is clearly winning for that side, whoever moves.
    let up =
        Position::from_fen("rnb1kbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1").unwrap();
    assert!(evaluate(&up, &w) < -700);
}

#[test]
fn zero_weight_switches_a_term_off() {
    let pos = Position::from_fen(FENS[1]).unwrap();
    let w = Weights {
        mobility: 0,
        ..Weights::default()
    };
    let terms = breakdown(&pos, &w);
    let mobility = terms.iter().find(|t| t.name == "Mobility").unwrap();
    assert_eq!((mobility.white, mobility.black), (0, 0));
    let default = breakdown(&pos, &Weights::default());
    assert_ne!(terms, default);
}

#[test]
fn weights_serde_defaults_missing_fields() {
    let w: Weights = serde_json::from_str(r#"{"mobility": 150}"#).unwrap();
    assert_eq!(
        w,
        Weights {
            mobility: 150,
            ..Weights::default()
        }
    );
    let json = serde_json::to_string(&Weights::default()).unwrap();
    assert_eq!(
        serde_json::from_str::<Weights>(&json).unwrap(),
        Weights::default()
    );
}
