//! Adversarial check of move generation, attack tables, make/unmake and
//! Zobrist hashing against a deliberately naive, independent reference
//! implementation (mailbox ray scans; no magics, no pin logic).

use std::collections::BTreeSet;

use chess_core::attacks::{bishop_attacks, rook_attacks};
use chess_core::{Bitboard, Game, GenType, Move, MoveList, Position, Square};

// ---------------------------------------------------------------------------
// Naive reference board
// ---------------------------------------------------------------------------

/// Mailbox board: FEN piece chars (uppercase = white), 0 = empty.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Naive {
    b: [u8; 64],
    white: bool,
    /// Bits: 1 = K, 2 = Q, 4 = k, 8 = q.
    castle: u8,
    ep: Option<usize>,
}

/// Comparable move description:
/// (from, to, promotion char or 0, capture, en passant, castle, double push).
type Key = (usize, usize, u8, bool, bool, bool, bool);

#[derive(Clone, Copy)]
struct NMove {
    from: usize,
    to: usize,
    promo: Option<u8>,
    cap: bool,
    ep: bool,
    castle: bool,
    dbl: bool,
}

impl NMove {
    fn key(&self) -> Key {
        (
            self.from,
            self.to,
            self.promo.unwrap_or(0),
            self.cap,
            self.ep,
            self.castle,
            self.dbl,
        )
    }
}

fn key_of(m: Move) -> Key {
    (
        m.from().index(),
        m.to().index(),
        m.promotion().map_or(0, |k| k.to_char() as u8),
        m.is_capture(),
        m.is_en_passant(),
        m.is_castle(),
        m.is_double_push(),
    )
}

fn is_white(p: u8) -> bool {
    p.is_ascii_uppercase()
}

fn off(s: usize, df: i32, dr: i32) -> Option<usize> {
    let f = (s % 8) as i32 + df;
    let r = (s / 8) as i32 + dr;
    if (0..8).contains(&f) && (0..8).contains(&r) {
        Some((r * 8 + f) as usize)
    } else {
        None
    }
}

const KNIGHT: [(i32, i32); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];
const KING: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];
const ROOK_D: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const BISHOP_D: [(i32, i32); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

impl Naive {
    fn from_pos(pos: &Position) -> Naive {
        let mut b = [0u8; 64];
        for sq in Square::all() {
            if let Some(p) = pos.piece_at(sq) {
                b[sq.index()] = p.to_char() as u8;
            }
        }
        Naive {
            b,
            white: pos.side_to_move() == chess_core::Color::White,
            castle: pos.castling_rights().bits(),
            ep: pos.ep_square().map(|s| s.index()),
        }
    }

    fn own(&self, p: u8) -> u8 {
        if self.white {
            p.to_ascii_uppercase()
        } else {
            p
        }
    }

    /// Is `s` attacked by the side `by_white`?
    fn attacked(&self, s: usize, by_white: bool) -> bool {
        let pc = |c: u8| {
            if by_white { c.to_ascii_uppercase() } else { c }
        };
        let pawn_dr = if by_white { -1 } else { 1 };
        for df in [-1, 1] {
            if let Some(t) = off(s, df, pawn_dr) {
                if self.b[t] == pc(b'p') {
                    return true;
                }
            }
        }
        for &(df, dr) in &KNIGHT {
            if let Some(t) = off(s, df, dr) {
                if self.b[t] == pc(b'n') {
                    return true;
                }
            }
        }
        for &(df, dr) in &KING {
            if let Some(t) = off(s, df, dr) {
                if self.b[t] == pc(b'k') {
                    return true;
                }
            }
        }
        for (dirs, slider) in [(&ROOK_D, b'r'), (&BISHOP_D, b'b')] {
            for &(df, dr) in dirs {
                let mut cur = s;
                while let Some(t) = off(cur, df, dr) {
                    let p = self.b[t];
                    if p != 0 {
                        if p == pc(slider) || p == pc(b'q') {
                            return true;
                        }
                        break;
                    }
                    cur = t;
                }
            }
        }
        false
    }

    fn king_sq(&self, white: bool) -> usize {
        let k = if white { b'K' } else { b'k' };
        self.b.iter().position(|&p| p == k).unwrap()
    }

    fn pseudo(&self) -> Vec<NMove> {
        let mut out = Vec::new();
        let mine = |p: u8| p != 0 && is_white(p) == self.white;
        let theirs = |p: u8| p != 0 && is_white(p) != self.white;
        let mk = |from, to, cap| NMove {
            from,
            to,
            promo: None,
            cap,
            ep: false,
            castle: false,
            dbl: false,
        };
        for s in 0..64 {
            let p = self.b[s];
            if !mine(p) {
                continue;
            }
            match p.to_ascii_lowercase() {
                b'p' => {
                    let dr = if self.white { 1 } else { -1 };
                    let start = if self.white { 1 } else { 6 };
                    let last = if self.white { 7 } else { 0 };
                    let push = |out: &mut Vec<NMove>, to: usize, cap: bool| {
                        if to / 8 == last {
                            for pr in *b"nbrq" {
                                out.push(NMove {
                                    promo: Some(pr),
                                    ..mk(s, to, cap)
                                });
                            }
                        } else {
                            out.push(mk(s, to, cap));
                        }
                    };
                    if let Some(one) = off(s, 0, dr) {
                        if self.b[one] == 0 {
                            push(&mut out, one, false);
                            if s / 8 == start {
                                if let Some(two) = off(one, 0, dr) {
                                    if self.b[two] == 0 {
                                        out.push(NMove {
                                            dbl: true,
                                            ..mk(s, two, false)
                                        });
                                    }
                                }
                            }
                        }
                    }
                    for df in [-1, 1] {
                        if let Some(t) = off(s, df, dr) {
                            if theirs(self.b[t]) {
                                push(&mut out, t, true);
                            } else if Some(t) == self.ep {
                                out.push(NMove {
                                    ep: true,
                                    ..mk(s, t, true)
                                });
                            }
                        }
                    }
                }
                b'n' | b'k' => {
                    let deltas = if p.eq_ignore_ascii_case(&b'n') {
                        &KNIGHT
                    } else {
                        &KING
                    };
                    for &(df, dr) in deltas {
                        if let Some(t) = off(s, df, dr) {
                            if !mine(self.b[t]) {
                                out.push(mk(s, t, theirs(self.b[t])));
                            }
                        }
                    }
                }
                kind => {
                    let mut dirs: Vec<(i32, i32)> = Vec::new();
                    if kind == b'r' || kind == b'q' {
                        dirs.extend_from_slice(&ROOK_D);
                    }
                    if kind == b'b' || kind == b'q' {
                        dirs.extend_from_slice(&BISHOP_D);
                    }
                    for (df, dr) in dirs {
                        let mut cur = s;
                        while let Some(t) = off(cur, df, dr) {
                            if mine(self.b[t]) {
                                break;
                            }
                            out.push(mk(s, t, theirs(self.b[t])));
                            if self.b[t] != 0 {
                                break;
                            }
                            cur = t;
                        }
                    }
                }
            }
        }
        // Castling.
        let base = if self.white { 0 } else { 56 };
        let (kbit, qbit) = if self.white { (1, 2) } else { (4, 8) };
        let them = !self.white;
        if self.b[base + 4] == self.own(b'k') && !self.attacked(base + 4, them) {
            if self.castle & kbit != 0
                && self.b[base + 7] == self.own(b'r')
                && self.b[base + 5] == 0
                && self.b[base + 6] == 0
                && !self.attacked(base + 5, them)
                && !self.attacked(base + 6, them)
            {
                out.push(NMove {
                    castle: true,
                    ..mk(base + 4, base + 6, false)
                });
            }
            if self.castle & qbit != 0
                && self.b[base] == self.own(b'r')
                && self.b[base + 1] == 0
                && self.b[base + 2] == 0
                && self.b[base + 3] == 0
                && !self.attacked(base + 3, them)
                && !self.attacked(base + 2, them)
            {
                out.push(NMove {
                    castle: true,
                    ..mk(base + 4, base + 2, false)
                });
            }
        }
        out
    }

    fn make(&self, m: &NMove) -> Naive {
        let mut n = self.clone();
        let piece = n.b[m.from];
        n.b[m.from] = 0;
        if m.ep {
            let cap = if self.white { m.to - 8 } else { m.to + 8 };
            n.b[cap] = 0;
        }
        n.b[m.to] = match m.promo {
            Some(pr) => self.own(pr),
            None => piece,
        };
        if m.castle {
            let base = m.from - 4;
            let (rf, rt) = if m.to > m.from {
                (base + 7, base + 5)
            } else {
                (base, base + 3)
            };
            n.b[rt] = n.b[rf];
            n.b[rf] = 0;
        }
        for s in [m.from, m.to] {
            n.castle &= match s {
                0 => !2,
                4 => !3,
                7 => !1,
                56 => !8,
                60 => !12,
                63 => !4,
                _ => !0,
            };
        }
        n.ep = if m.dbl {
            Some((m.from + m.to) / 2)
        } else {
            None
        };
        n.white = !self.white;
        n
    }

    fn legal(&self) -> Vec<(NMove, Naive)> {
        self.pseudo()
            .into_iter()
            .filter_map(|m| {
                let n = self.make(&m);
                let k = n.king_sq(self.white);
                (!n.attacked(k, n.white)).then_some((m, n))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Tree walk comparing the crate against the reference at every node
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Stats {
    nodes: u64,
    ep_moves: u64,
    castles: u64,
    promos: u64,
}

fn check_node(pos: &Position, depth: u32, stats: &mut Stats) {
    stats.nodes += 1;
    let fen = pos.to_fen();
    assert!(pos.is_consistent(), "inconsistent: {fen}");
    assert_eq!(pos.hash(), pos.compute_hash(), "hash drift: {fen}");

    let naive = Naive::from_pos(pos);
    let reference = naive.legal();
    let want: BTreeSet<Key> = reference.iter().map(|(m, _)| m.key()).collect();
    let moves = pos.legal_moves();
    let got: BTreeSet<Key> = moves.iter().map(|&m| key_of(m)).collect();
    assert_eq!(got.len(), moves.len(), "duplicate moves in {fen}");
    assert_eq!(
        got,
        want,
        "move set mismatch in {fen}\n  extra: {:?}\n  missing: {:?}",
        got.difference(&want).collect::<Vec<_>>(),
        want.difference(&got).collect::<Vec<_>>()
    );
    assert_eq!(pos.has_legal_moves(), !moves.is_empty());

    // Captures-only generator == legal moves filtered to captures
    // (non-capturing promotions are excluded by design).
    let caps: BTreeSet<Key> = pos.legal_captures().iter().map(|&m| key_of(m)).collect();
    let filtered: BTreeSet<Key> = got.iter().filter(|k| k.3).copied().collect();
    assert_eq!(caps, filtered, "captures mismatch in {fen}");

    // Quiets are exactly the non-captures; Tactical adds quiet promotions.
    let mut quiets = MoveList::new();
    pos.generate_moves(GenType::Quiets, &mut quiets);
    let quiets: BTreeSet<Key> = quiets.iter().map(|&m| key_of(m)).collect();
    let non_caps: BTreeSet<Key> = got.iter().filter(|k| !k.3).copied().collect();
    assert_eq!(quiets, non_caps, "quiets mismatch in {fen}");
    let mut tactical = MoveList::new();
    pos.generate_moves(GenType::Tactical, &mut tactical);
    let tactical: BTreeSet<Key> = tactical.iter().map(|&m| key_of(m)).collect();
    let want_tactical: BTreeSet<Key> = moves
        .iter()
        .filter(|m| m.is_capture() || m.promotion().is_some())
        .map(|&m| key_of(m))
        .collect();
    assert_eq!(tactical, want_tactical, "tactical mismatch in {fen}");

    // Per-square generation partitions the full list.
    let mut per_square = 0;
    for sq in pos.occupied() {
        let from_sq = pos.legal_moves_from(sq);
        assert!(from_sq.iter().all(|m| m.from() == sq && moves.contains(m)));
        per_square += from_sq.len();
    }
    assert_eq!(per_square, moves.len(), "legal_moves_from in {fen}");

    // The ep file is hashed exactly when an ep capture is legal.
    if pos.ep_square().is_some() {
        let mut fields: Vec<&str> = fen.split(' ').collect();
        fields[3] = "-";
        let without_ep = Position::from_fen(&fields.join(" ")).unwrap();
        let has_ep = moves.iter().any(|m| m.is_en_passant());
        assert_eq!(pos.hash() != without_ep.hash(), has_ep, "ep hash in {fen}");
    }

    // Null move: make/unmake restores everything and the hash stays exact.
    if !pos.is_check() {
        let mut p = *pos;
        let undo = p.make_null_move();
        assert_eq!(p.hash(), p.compute_hash(), "null-move hash: {fen}");
        assert!(p.ep_square().is_none());
        assert_ne!(p.side_to_move(), pos.side_to_move());
        p.unmake_null_move(undo);
        assert_eq!(p, *pos, "null unmake: {fen}");
    }

    for &m in &moves {
        if m.is_en_passant() {
            stats.ep_moves += 1;
        }
        if m.is_castle() {
            stats.castles += 1;
        }
        if m.promotion().is_some() {
            stats.promos += 1;
        }
        // Make/unmake round trip.
        let mut p = *pos;
        let undo = p.make_move(m);
        let child = p;
        p.unmake_move(m, undo);
        assert_eq!(p, *pos, "unmake {m} in {fen}");
        assert_eq!(p.hash(), pos.hash());

        // Child state matches the reference make.
        let (_, ref_child) = reference
            .iter()
            .find(|(nm, _)| nm.key() == key_of(m))
            .unwrap();
        assert_eq!(
            Naive::from_pos(&child),
            *ref_child,
            "make {m} in {fen} -> {}",
            child.to_fen()
        );

        if depth > 0 {
            check_node(&child, depth - 1, stats);
        }
    }
}

fn walk(fen: &str, depth: u32) -> Stats {
    let pos = Position::from_fen(fen).unwrap();
    let mut stats = Stats::default();
    check_node(&pos, depth, &mut stats);
    stats
}

const PERFT_POSITIONS: [&str; 6] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
];

#[test]
fn reference_matches_standard_perft_positions_depth3() {
    let mut total = Stats::default();
    for fen in PERFT_POSITIONS {
        // every node down to perft depth 3 (and its moves) is checked.
        let s = walk(fen, 3);
        total.nodes += s.nodes;
        total.ep_moves += s.ep_moves;
        total.castles += s.castles;
        total.promos += s.promos;
    }
    assert!(total.nodes > 200_000);
    assert!(total.ep_moves > 0 && total.castles > 0 && total.promos > 0);
}

const TRICKY: [&str; 20] = [
    // En passant would expose the king horizontally (illegal).
    "8/8/8/KPp4r/8/8/8/7k w - c6 0 2",
    "8/8/8/8/k2Pp2Q/8/8/3K4 b - d3 0 1",
    // En passant capturing the checking pawn.
    "8/8/8/3pP3/4K3/8/8/k7 w - d6 0 1",
    "8/8/8/2k5/3Pp3/8/8/4K3 b - d3 0 1",
    // En passant with diagonal pin / diagonal discovered check.
    "8/8/1k6/2b5/2pP4/8/5K2/8 b - d3 0 1",
    "8/8/8/8/1k1Pp3/8/8/4K2B b - d3 0 1",
    // Double check: only king moves.
    "4r1k1/8/8/8/8/3n4/8/3QK3 w - - 0 1",
    // Castling through an attacked square (f1) / past an attacked b1.
    "r3k2r/8/b7/8/8/8/8/R3K2R w KQkq - 0 1",
    "1r2k2r/8/8/8/8/8/8/R3K2R w KQk - 0 1",
    // Rook can be captured on its home square.
    "r3k2r/8/8/8/8/8/6b1/R3K2R b KQkq - 0 1",
    "r3k2r/6B1/8/8/8/8/8/R3K2R w KQkq - 0 1",
    // Promotion captures with check.
    "r3k3/1P6/8/8/8/8/8/4K3 w - - 0 1",
    "1n2k3/P1P5/8/8/8/8/8/4K3 w - - 0 1",
    "8/PPPk4/8/8/8/8/4Kppp/8 w - - 0 1",
    // FEN with ep square (both colors).
    "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
    "rnbqkbnr/pppp1ppp/8/8/3Pp3/8/PPP1PPPP/RNBQKBNR b KQkq d3 0 3",
    // Pins of every kind, king walking along a slider ray.
    "4k3/8/8/8/1b6/8/3N4/r3K2q w - - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "3k4/3p4/8/K1P4r/8/8/8/8 b - - 0 1",
    "r3k2r/1b4bq/8/8/8/8/7B/R3K2R w KQkq - 0 1",
];

#[test]
fn reference_matches_tricky_positions() {
    for fen in TRICKY {
        walk(fen, 3);
    }
}

#[test]
fn tricky_fens_keep_their_ep_square() {
    for fen in TRICKY {
        let field = fen.split(' ').nth(3).unwrap();
        let pos = Position::from_fen(fen).unwrap();
        let got = pos.ep_square().map(|s| s.to_string());
        if field == "-" {
            assert_eq!(got, None, "{fen}");
        } else {
            assert_eq!(got.as_deref(), Some(field), "{fen}");
        }
    }
}

#[test]
fn specific_rule_expectations() {
    let has = |fen: &str, uci: &str| {
        Position::from_fen(fen)
            .unwrap()
            .legal_moves()
            .iter()
            .any(|m| m.to_uci() == uci)
    };
    assert!(!has("8/8/8/KPp4r/8/8/8/7k w - c6 0 2", "b5c6"));
    assert!(has("8/8/8/3pP3/4K3/8/8/k7 w - d6 0 1", "e5d6"));
    assert!(has("8/8/8/2k5/3Pp3/8/8/4K3 b - d3 0 1", "e4d3"));
    assert!(!has("r3k2r/8/b7/8/8/8/8/R3K2R w KQkq - 0 1", "e1g1"));
    assert!(has("r3k2r/8/b7/8/8/8/8/R3K2R w KQkq - 0 1", "e1c1"));
    assert!(has("1r2k2r/8/8/8/8/8/8/R3K2R w KQk - 0 1", "e1c1"));
    let dbl = Position::from_fen("4r1k1/8/8/8/8/3n4/8/3QK3 w - - 0 1").unwrap();
    assert_eq!(dbl.checkers().count(), 2);
    assert!(
        dbl.legal_moves()
            .iter()
            .all(|m| m.from() == dbl.king_square(dbl.side_to_move()))
    );
    // Capturing the h1 rook on its home square removes white's K right.
    let p = Position::from_fen("r3k2r/8/8/8/8/8/6b1/R3K2R b KQkq - 0 1").unwrap();
    let q = p.with_move(p.parse_uci("g2h1").unwrap());
    assert_eq!(q.to_fen(), "r3k2r/8/8/8/8/8/8/R3K2b w Qkq - 0 2");
}

#[test]
fn captures_generator_and_promotions() {
    // Non-capturing promotions are NOT part of legal_captures (documented);
    // capture-promotions are, with all four pieces.
    let pos = Position::from_fen("r3k3/1P6/8/8/8/8/8/4K3 w - - 0 1").unwrap();
    let caps: BTreeSet<String> = pos.legal_captures().iter().map(|m| m.to_uci()).collect();
    let want: BTreeSet<String> = ["b7a8n", "b7a8b", "b7a8r", "b7a8q"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(caps, want);
    assert!(pos.legal_moves().iter().any(|m| m.to_uci() == "b7b8q"));
    // En passant is a capture.
    let ep = Position::from_fen("8/8/8/3pP3/4K3/8/8/k7 w - d6 0 1").unwrap();
    assert!(ep.legal_captures().iter().any(|m| m.is_en_passant()));
}

// ---------------------------------------------------------------------------
// Slider attack tables vs naive ray scan
// ---------------------------------------------------------------------------

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

fn ray_scan(s: usize, occ: u64, dirs: &[(i32, i32); 4]) -> u64 {
    let mut a = 0;
    for &(df, dr) in dirs {
        let mut cur = s;
        while let Some(t) = off(cur, df, dr) {
            a |= 1u64 << t;
            if occ & (1u64 << t) != 0 {
                break;
            }
            cur = t;
        }
    }
    a
}

#[test]
fn slider_tables_match_ray_scan() {
    let mut st = 0x1234_5678_9ABC_DEF1u64;
    for sq in Square::all() {
        for i in 0..3000 {
            let occ = match i % 4 {
                0 => xorshift(&mut st),
                1 => xorshift(&mut st) & xorshift(&mut st),
                2 => xorshift(&mut st) & xorshift(&mut st) & xorshift(&mut st),
                _ => xorshift(&mut st) | xorshift(&mut st),
            };
            let s = sq.index();
            assert_eq!(
                rook_attacks(sq, Bitboard(occ)).0,
                ray_scan(s, occ, &ROOK_D),
                "rook {sq} occ {occ:#x}"
            );
            assert_eq!(
                bishop_attacks(sq, Bitboard(occ)).0,
                ray_scan(s, occ, &BISHOP_D),
                "bishop {sq} occ {occ:#x}"
            );
        }
        // Edge cases: empty and full boards.
        for occ in [0, !0] {
            assert_eq!(
                rook_attacks(sq, Bitboard(occ)).0,
                ray_scan(sq.index(), occ, &ROOK_D)
            );
            assert_eq!(
                bishop_attacks(sq, Bitboard(occ)).0,
                ray_scan(sq.index(), occ, &BISHOP_D)
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Zobrist
// ---------------------------------------------------------------------------

fn play(fen: &str, moves: &[&str]) -> Position {
    let mut pos = Position::from_fen(fen).unwrap();
    for u in moves {
        let m = pos.parse_uci(u).unwrap();
        pos.make_move(m);
        assert_eq!(pos.hash(), pos.compute_hash());
    }
    pos
}

const START: &str = chess_core::STARTPOS_FEN;

#[test]
fn transpositions_hash_equal() {
    let a = play(START, &["g1f3", "g8f6", "b1c3", "b8c6"]);
    let b = play(START, &["b1c3", "b8c6", "g1f3", "g8f6"]);
    assert_eq!(a, b);
    assert_eq!(a.hash(), b.hash());

    // Different move orders through a double push: 1.e4 e5 2.d4 vs 1.d4 e5 2.e4.
    // The ep square differs (d3 vs e3) but black's e5 pawn can capture
    // neither, so the hashes must agree.
    let a = play(START, &["e2e4", "e7e5", "d2d4"]);
    let b = play(START, &["d2d4", "e7e5", "e2e4"]);
    assert_ne!(a.ep_square(), b.ep_square());
    assert_eq!(a.hash(), b.hash());

    // Castling rights lost by rook shuffle == FEN without those rights.
    let a = play(START, &["g1f3", "g8f6", "h1g1", "h8g8", "g1h1", "g8h8"]);
    let b =
        Position::from_fen("rnbqkb1r/pppppppp/5n2/8/8/5N2/PPPPPPPP/RNBQKB1R w Qq - 6 4").unwrap();
    assert_eq!(a.hash(), b.hash());
    assert_ne!(a.hash(), play(START, &["g1f3", "g8f6"]).hash());

    // Transposition reached via a capture in different orders.
    let a = play(START, &["e2e4", "d7d5", "e4d5", "g8f6", "g1f3"]);
    let b = play(START, &["g1f3", "d7d5", "e2e4", "g8f6", "e4d5"]);
    let (fa, fb) = (a.to_fen(), b.to_fen());
    assert_eq!(
        fa.split(' ').take(4).collect::<Vec<_>>(),
        fb.split(' ').take(4).collect::<Vec<_>>()
    );
    assert_eq!(a.hash(), b.hash());
}

#[test]
fn ep_file_hashed_only_when_capture_possible() {
    // No black pawn can capture on e3: hash equals the ep-less position.
    let a = play(START, &["e2e4"]);
    assert_eq!(a.ep_square(), Some(Square::E3));
    let b =
        Position::from_fen("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1").unwrap();
    assert_eq!(a.hash(), b.hash());

    // Black pawn on d4 can capture on e3: hash must differ.
    let fen = "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1";
    let a = play(fen, &["e2e4"]);
    let b = Position::from_fen("4k3/8/8/8/3pP3/8/8/4K3 b - - 0 1").unwrap();
    assert_ne!(a.hash(), b.hash());
    let c = Position::from_fen("4k3/8/8/8/3pP3/8/8/4K3 b - e3 0 1").unwrap();
    assert_eq!(a.hash(), c.hash());

    // After any reply the ep key disappears again.
    let a = play(fen, &["e2e4", "e8d8", "e1d1", "d8e8", "d1e1"]);
    let b = Position::from_fen("4k3/8/8/8/3pP3/8/8/4K3 b - - 0 1").unwrap();
    assert_eq!(a.hash(), b.hash());
}

/// Regression: the ep file used to be hashed whenever a capture was merely
/// *pseudo*-legal, so a position right after a double push whose ep capture
/// is illegal (pinned capturer) hashed differently from the same position
/// later on. FIDE (Art. 9.2.3) treats them as identical.
#[test]
fn pinned_ep_capturer_should_not_change_hash() {
    let fen = "6n1/8/8/8/k2p3R/8/4P3/4K1N1 w - - 0 1";
    let after_push = play(fen, &["e2e4"]);
    // dxe3 e.p. is illegal (it would expose the black king on a4 to h4).
    assert!(!after_push.legal_moves().iter().any(|m| m.is_en_passant()));
    let same_without_ep = Position::from_fen("6n1/8/8/8/k2pP2R/8/8/4K1N1 b - - 0 1").unwrap();

    let mut game = Game::from_fen(fen).unwrap();
    for u in [
        "e2e4", "g8f6", "g1f3", "f6g8", "f3g1", "g8f6", "g1f3", "f6g8", "f3g1",
    ] {
        game.push_uci(u).unwrap();
    }
    // Same position (black to move) for the third time.
    assert_eq!(game.repetition_count(), 3);
    assert_eq!(after_push.hash(), same_without_ep.hash(), "hash");
}

#[test]
fn null_move_restores_and_hashes() {
    for fen in PERFT_POSITIONS.iter().chain(TRICKY.iter()) {
        let pos = Position::from_fen(fen).unwrap();
        if pos.is_check() {
            continue;
        }
        let mut p = pos;
        let undo = p.make_null_move();
        assert_eq!(p.hash(), p.compute_hash(), "{fen}");
        assert_ne!(p.hash(), pos.hash());
        // A double null move returns to the same hash iff no ep key was set.
        let undo2 = p.make_null_move();
        if pos.ep_square().is_none() {
            assert_eq!(p.hash(), pos.hash(), "{fen}");
        }
        p.unmake_null_move(undo2);
        p.unmake_null_move(undo);
        assert_eq!(p, pos, "{fen}");
    }
}
