//! The explanation layer: turns search data (scores, principal variations,
//! evaluation breakdowns, attack maps) into short English sentences.
//!
//! Every sentence is filled in from a template with measured data; nothing
//! is guessed. In particular:
//!
//! * Term changes ("mobility +0.3") are differences between two static
//!   [`breakdown`](crate::eval::breakdown)s, e.g. the root position and the
//!   last position of a line, from the named side's point of view.
//! * Patterns ("gives check", "captures a knight", "doubled rooks on the
//!   d-file") are only stated when detected on the board.
//! * Threats are enemy knights, bishops, rooks and queens attacked by a
//!   lower-valued piece, or attacked and not defended at all.
//! * Numbers are in pawns with one decimal (`+0.3`).
//!
//! Moves are written in SAN; a Black move is written `...g6` when it is
//! shown on its own or starts a line.
//!
//! The term-name-to-phrase mapping ([`term_phrase`]) and the formatting
//! helpers are public: they define how names and numbers appear in the
//! text, so callers can match or reproduce it.

use chess_core::{Bitboard, Color, Move, PieceKind, Position, Square, to_san};

use crate::search::mate_in;
use crate::thought::{Candidate, EvalTerm};

/// Term changes smaller than this (centipawns) are not mentioned.
const MIN_TERM_CP: i32 = 5;
/// Score thresholds (centipawns, absolute) for [`summary`]'s wording:
/// up to `EQUAL` "equal", up to `SLIGHTLY` "slightly better", up to
/// `BETTER` "better", above it "winning".
const EQUAL: i32 = 25;
const SLIGHTLY: i32 = 75;
const BETTER: i32 = 200;
/// Moves of a line quoted in a reason.
const LINE_MOVES: usize = 4;

/// Human-readable phrase for an evaluation term name (see
/// [`TERM_NAMES`](crate::eval::TERM_NAMES)); unknown names are returned
/// unchanged.
pub fn term_phrase(name: &str) -> &str {
    match name {
        "Material" => "material",
        "Piece placement" => "piece placement",
        "Mobility" => "mobility",
        "King safety" => "king safety",
        "Pawn structure" => "pawn structure",
        "Bishop pair" => "bishop pair",
        "Rook on open file" => "rooks on open files",
        other => other,
    }
}

/// English name of a piece kind ("knight").
pub fn piece_name(kind: PieceKind) -> &'static str {
    match kind {
        PieceKind::Pawn => "pawn",
        PieceKind::Knight => "knight",
        PieceKind::Bishop => "bishop",
        PieceKind::Rook => "rook",
        PieceKind::Queen => "queen",
        PieceKind::King => "king",
    }
}

/// "White" or "Black".
pub fn side_name(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

/// Centipawns as signed pawns with one decimal: `+0.3`, `-1.2`, `0.0`.
pub fn format_pawns(cp: i32) -> String {
    let tenths = (cp.abs() + 5) / 10;
    if tenths == 0 {
        return "0.0".to_string();
    }
    let sign = if cp < 0 { '-' } else { '+' };
    format!("{sign}{}.{}", tenths / 10, tenths % 10)
}

/// A search score (side to move's view) as pawns, or `mate in N` /
/// `mated in N` for mate scores.
pub fn format_score(score: i32) -> String {
    match mate_in(score) {
        Some(n) if n > 0 => format!("mate in {n}"),
        Some(n) => format!("mated in {}", -n),
        None => format_pawns(score),
    }
}

/// SAN of `mv` in `pos`, prefixed with `...` if Black is to move.
pub fn move_label(pos: &Position, mv: Move) -> String {
    let san = to_san(pos, mv);
    match pos.side_to_move() {
        Color::White => san,
        Color::Black => format!("...{san}"),
    }
}

/// A line of moves starting from `pos` in SAN, e.g. `...d5 Nc3 Nf6`. Stops
/// at the first illegal move.
pub(crate) fn line_text(pos: &Position, moves: &[Move]) -> String {
    let mut pos = *pos;
    let mut parts = Vec::with_capacity(moves.len());
    for (i, &mv) in legal_prefix(&pos, moves).iter().enumerate() {
        parts.push(if i == 0 {
            move_label(&pos, mv)
        } else {
            to_san(&pos, mv)
        });
        pos.make_move(mv);
    }
    parts.join(" ")
}

/// The longest prefix of `moves` that is legal when played from `pos`.
pub(crate) fn legal_prefix(pos: &Position, moves: &[Move]) -> Vec<Move> {
    let mut pos = *pos;
    let mut out = Vec::with_capacity(moves.len());
    for &mv in moves {
        if mv.is_null() || !pos.is_legal(mv) {
            break;
        }
        pos.make_move(mv);
        out.push(mv);
    }
    out
}

/// Positions along `moves` from `pos`: before each move, then the final one
/// (`moves.len() + 1` entries). `moves` must be legal.
fn positions(pos: &Position, moves: &[Move]) -> Vec<Position> {
    let mut out = Vec::with_capacity(moves.len() + 1);
    let mut p = *pos;
    out.push(p);
    for &mv in moves {
        p.make_move(mv);
        out.push(p);
    }
    out
}

/// Net value of a term for `color` (its contribution minus the opponent's).
fn net(term: &EvalTerm, color: Color) -> i32 {
    match color {
        Color::White => term.white - term.black,
        Color::Black => term.black - term.white,
    }
}

/// Per-term change of the net value for `color` from `before` to `after`.
fn term_deltas<'a>(
    before: &[EvalTerm],
    after: &'a [EvalTerm],
    color: Color,
) -> Vec<(&'a str, i32)> {
    before
        .iter()
        .zip(after)
        .map(|(b, a)| (a.name.as_str(), net(a, color) - net(b, color)))
        .collect()
}

/// "mobility +0.3".
fn term_text(name: &str, cp: i32) -> String {
    format!("{} {}", term_phrase(name), format_pawns(cp))
}

/// Conventional piece values in pawns, for material counting.
fn value(kind: PieceKind) -> i32 {
    match kind {
        PieceKind::Pawn => 1,
        PieceKind::Knight | PieceKind::Bishop => 3,
        PieceKind::Rook => 5,
        PieceKind::Queen => 9,
        PieceKind::King => 100,
    }
}

const NON_KING: [PieceKind; 5] = [
    PieceKind::Queen,
    PieceKind::Rook,
    PieceKind::Bishop,
    PieceKind::Knight,
    PieceKind::Pawn,
];

/// Material of `color` minus the opponent's, in pawns.
fn material_balance(pos: &Position, color: Color) -> i32 {
    NON_KING
        .iter()
        .map(|&k| {
            value(k) * (pos.pieces(color, k).count() as i32 - pos.pieces(!color, k).count() as i32)
        })
        .sum()
}

/// Captured pieces, most valuable first, e.g. "a rook and two pawns".
fn pieces_text(captured: &[PieceKind]) -> Option<String> {
    let parts: Vec<String> = NON_KING
        .iter()
        .map(|&kind| (kind, captured.iter().filter(|&&k| k == kind).count()))
        .filter(|&(_, n)| n > 0)
        .map(|(kind, n)| count_text(n as i32, kind))
        .collect();
    join_and(&parts)
}

/// "a knight", "two pawns".
fn count_text(n: i32, kind: PieceKind) -> String {
    const WORDS: [&str; 9] = [
        "", "a", "two", "three", "four", "five", "six", "seven", "eight",
    ];
    let name = piece_name(kind);
    match WORDS.get(n as usize) {
        Some(&"a") => format!("a {name}"),
        Some(w) if n > 1 => format!("{w} {name}s"),
        _ => format!("{n} {name}s"),
    }
}

/// "a", "a and b", "a, b and c"; `None` if empty.
fn join_and(parts: &[String]) -> Option<String> {
    match parts {
        [] => None,
        [one] => Some(one.clone()),
        [init @ .., last] => Some(format!("{} and {last}", init.join(", "))),
    }
}

/// Value of the piece captured by `mv` in `pos`, if any.
fn captured_kind(pos: &Position, mv: Move) -> Option<PieceKind> {
    if mv.is_en_passant() {
        Some(PieceKind::Pawn)
    } else if mv.is_capture() {
        pos.piece_at(mv.to()).map(|p| p.kind)
    } else {
        None
    }
}

/// True if the pawn of `color` on `sq` has no enemy pawn in front of it on
/// its own or an adjacent file.
fn is_passed(pos: &Position, sq: Square, color: Color) -> bool {
    pos.pieces(!color, PieceKind::Pawn).into_iter().all(|p| {
        let ahead = match color {
            Color::White => p.rank() > sq.rank(),
            Color::Black => p.rank() < sq.rank(),
        };
        !(ahead && p.file().abs_diff(sq.file()) <= 1)
    })
}

/// Knights, bishops, rooks and queens of `!by` that `by` threatens: attacked
/// by a lower-valued piece, or attacked and undefended.
fn threats(pos: &Position, by: Color) -> Vec<(Square, PieceKind)> {
    let occ = pos.occupied();
    let mut out = Vec::new();
    for kind in [
        PieceKind::Queen,
        PieceKind::Rook,
        PieceKind::Bishop,
        PieceKind::Knight,
    ] {
        for sq in pos.pieces(!by, kind) {
            let all = pos.attackers_to(sq, occ);
            let attackers = all & pos.occupied_by(by);
            if attackers.is_empty() {
                continue;
            }
            let defended = (all & pos.occupied_by(!by)).any();
            let cheapest = attackers
                .into_iter()
                .filter_map(|s| pos.piece_at(s))
                .map(|p| value(p.kind))
                .min()
                .unwrap_or(i32::MAX);
            if !defended || cheapest < value(kind) {
                out.push((sq, kind));
            }
        }
    }
    out
}

/// Knights, bishops and rooks moving off their back rank for the first
/// time, i.e. standard development.
fn is_development(pos: &Position, mv: Move) -> Option<PieceKind> {
    let piece = pos.piece_at(mv.from())?;
    (matches!(piece.kind, PieceKind::Knight | PieceKind::Bishop)
        && mv.from().rank() == piece.color.back_rank()
        && mv.to().rank() != piece.color.back_rank())
    .then_some(piece.kind)
}

/// Facts about playing `mv` in `pos`, all checked on the board.
pub(crate) fn move_facts(pos: &Position, mv: Move) -> Vec<String> {
    let us = pos.side_to_move();
    let after = pos.with_move(mv);
    let mut facts = Vec::new();
    if mv.is_kingside_castle() {
        facts.push("castles kingside".to_string());
    } else if mv.is_queenside_castle() {
        facts.push("castles queenside".to_string());
    }
    if let Some(kind) = captured_kind(pos, mv) {
        facts.push(format!("captures a {}", piece_name(kind)));
    }
    if let Some(kind) = mv.promotion() {
        facts.push(format!("promotes to a {}", piece_name(kind)));
    } else if pos
        .piece_at(mv.from())
        .is_some_and(|p| p.kind == PieceKind::Pawn)
        && is_passed(&after, mv.to(), us)
    {
        facts.push("pushes a passed pawn".to_string());
    }
    if let Some(kind) = is_development(pos, mv) {
        facts.push(format!("develops the {}", piece_name(kind)));
    }
    if after.is_checkmate() {
        facts.push("checkmates".to_string());
    } else if after.is_check() {
        facts.push("gives check".to_string());
    }
    let before = threats(pos, us);
    for (sq, kind) in threats(&after, us)
        .into_iter()
        .filter(|t| !before.contains(t))
        .take(2)
    {
        facts.push(format!("threatens the {} on {sq}", piece_name(kind)));
    }
    facts
}

/// A root move with an exact score and its expected line (starting with
/// the move itself, legal from the root).
#[derive(Clone, Debug)]
pub(crate) struct Line {
    /// The root move.
    pub mv: Move,
    /// Exact score, root side to move's point of view.
    pub score: i32,
    /// The move followed by the expected continuation.
    pub moves: Vec<Move>,
}

/// Builds the candidate list: `best` first, then `others` best first, each
/// with a reason.
pub(crate) fn candidates(
    root: &Position,
    root_breakdown: &[EvalTerm],
    weights: &crate::Weights,
    best: &Line,
    others: &[Line],
) -> Vec<Candidate> {
    let best_leaf = positions(root, &best.moves).pop().unwrap_or(*root);
    let best_terms = crate::eval::breakdown(&best_leaf, weights);
    let mut out = vec![Candidate {
        mv: best.mv,
        score_cp: best.score,
        reason: chosen_reason(root, root_breakdown, &best_terms, best),
    }];
    for line in others {
        out.push(Candidate {
            mv: line.mv,
            score_cp: line.score,
            reason: rejected_reason(root, weights, best, &best_leaf, &best_terms, line),
        });
    }
    out
}

/// Why the chosen move is best: board facts, the largest positive term
/// changes from the root to the end of its line, and the line.
fn chosen_reason(
    root: &Position,
    root_terms: &[EvalTerm],
    leaf_terms: &[EvalTerm],
    best: &Line,
) -> String {
    let us = root.side_to_move();
    let san = to_san(root, best.mv);
    let mut segments = Vec::new();

    let mut facts = move_facts(root, best.mv);
    if let Some(n) = mate_in(best.score).filter(|&n| n > 1) {
        facts.push(format!("mates in {n}"));
    }

    let after = root.with_move(best.mv);
    let reply_line = line_text(&after, best.moves.get(1..).unwrap_or(&[]));
    let leaf = positions(root, &best.moves).pop().unwrap_or(after);
    if best.moves.len() > 1 && leaf.is_insufficient_material() {
        facts.push("the line ends in a draw by insufficient material".to_string());
    }
    if !facts.is_empty() {
        segments.push(facts.join(", "));
    }
    if mate_in(best.score).is_none() {
        let mut gains: Vec<(&str, i32)> = term_deltas(root_terms, leaf_terms, us)
            .into_iter()
            .filter(|&(_, d)| d >= MIN_TERM_CP)
            .collect();
        gains.sort_by_key(|&(_, d)| std::cmp::Reverse(d));
        let terms: Vec<String> = gains
            .iter()
            .take(2)
            .map(|&(n, d)| term_text(n, d))
            .collect();
        if !terms.is_empty() {
            let terms = terms.join(", ");
            segments.push(if reply_line.is_empty() {
                terms
            } else {
                format!(
                    "{terms} by the end of the expected line {}",
                    truncate_line(&after, best)
                )
            });
        } else if !reply_line.is_empty() {
            segments.push(format!(
                "expected line {} ({})",
                truncate_line(&after, best),
                format_score(best.score)
            ));
        }
    } else if !reply_line.is_empty() {
        segments.push(format!("expected line {}", truncate_line(&after, best)));
    }
    if segments.is_empty() {
        segments.push(format!(
            "highest search score ({})",
            format_score(best.score)
        ));
    }
    format!("{san} (best): {}", segments.join("; "))
}

/// The first [`LINE_MOVES`] moves of a line after its root move, with the
/// number of further plies if it is longer.
fn truncate_line(after: &Position, line: &Line) -> String {
    let rest = line.moves.get(1..).unwrap_or(&[]);
    let shown = line_text(after, &rest[..rest.len().min(LINE_MOVES)]);
    match rest.len().saturating_sub(LINE_MOVES) {
        0 => shown,
        1 => format!("{shown} (+1 more ply)"),
        more => format!("{shown} (+{more} more plies)"),
    }
}

/// Why a candidate was not chosen: mate, material lost along its line, or
/// the term that is worst compared with the best line's final position.
fn rejected_reason(
    root: &Position,
    weights: &crate::Weights,
    best: &Line,
    best_leaf: &Position,
    best_terms: &[EvalTerm],
    line: &Line,
) -> String {
    let us = root.side_to_move();
    let san = to_san(root, line.mv);
    let best_san = to_san(root, best.mv);
    let diff = line.score - best.score;
    let path = positions(root, &line.moves);
    let after = path.get(1).copied().unwrap_or(*root);
    let reply = line.moves.get(1).map(|&r| move_label(&after, r));
    let after_reply = reply
        .as_ref()
        .map(|r| format!(" after {r}"))
        .unwrap_or_default();

    if diff == 0 {
        return format!(
            "{san} (equal): same score as {best_san}{after_reply} ({})",
            format_pawns(0)
        );
    }
    let (line_mate, best_mate) = (mate_in(line.score), mate_in(best.score));
    if diff.abs() < MIN_TERM_CP && line_mate.is_none() && best_mate.is_none() {
        // Rounds to 0.0 pawns: state the centipawns instead.
        let direction = if diff < 0 { "below" } else { "above" };
        return format!(
            "{san} (practically equal): {} cp {direction} {best_san}{after_reply}",
            diff.abs()
        );
    }
    if let Some(m) = line_mate.filter(|&m| m < 0) {
        return format!("{san} rejected: allows mate in {}{after_reply}", -m);
    }
    if let Some(b) = best_mate.filter(|&b| b > 0) {
        return match line_mate {
            Some(m) if m > 0 => format!("{san} rejected: mates only in {m}, misses mate in {b}"),
            _ => format!("{san} rejected: misses mate in {b}"),
        };
    }
    let diff_text = format_pawns(diff);
    if diff > 0 {
        // Search instability: a re-search found it better than the move
        // chosen in the main search. Report the numbers as they are.
        return format!("{san}: scored {diff_text} above {best_san} on re-search{after_reply}");
    }
    if after.is_stalemate() {
        return format!("{san} rejected: stalemates ({diff_text})");
    }

    let leaf = path.last().copied().unwrap_or(after);
    let balance = material_balance(&leaf, us);
    if balance < material_balance(root, us) && balance < material_balance(best_leaf, us) {
        return format!(
            "{san} rejected: {} ({diff_text})",
            material_loss(line, &path, us, &after_reply)
        );
    }

    let leaf_terms = crate::eval::breakdown(&leaf, weights);
    let worst = term_deltas(best_terms, &leaf_terms, us)
        .into_iter()
        .filter(|&(_, d)| d <= -MIN_TERM_CP)
        .min_by_key(|&(_, d)| d);
    let prefix = match &reply {
        Some(r) => format!("after {r}, "),
        None => String::new(),
    };
    match worst {
        Some((name, d)) => format!(
            "{san} rejected: {prefix}its line ends with {} compared with the {best_san} line ({diff_text})",
            term_text(name, d)
        ),
        None => format!("{san} rejected: {prefix}the search scores it lower ({diff_text})"),
    }
}

/// What `us` loses along `line` (`path` holds the positions before each of
/// its moves): the pieces the opponent captures, with the opponent's first
/// capture, the pieces `us` captures in return, and an opponent promotion.
fn material_loss(line: &Line, path: &[Position], us: Color, after_reply: &str) -> String {
    let mut lost = Vec::new();
    let mut got = Vec::new();
    // (index in the line, text) of the opponent's first capture / promotion.
    let mut capture: Option<(usize, String)> = None;
    let mut promotion: Option<(usize, String)> = None;
    for (i, (&mv, p)) in line.moves.iter().zip(path).enumerate() {
        let ours = p.side_to_move() == us;
        if let Some(kind) = captured_kind(p, mv) {
            if ours {
                got.push(kind);
            } else {
                lost.push(kind);
                capture.get_or_insert_with(|| (i, move_label(p, mv)));
            }
        }
        if !ours && mv.promotion().is_some() {
            promotion.get_or_insert_with(|| (i, move_label(p, mv)));
        }
    }
    let loses = pieces_text(&lost).map(|lost| {
        let got = pieces_text(&got)
            .map(|g| format!(" for {g}"))
            .unwrap_or_default();
        let after = capture
            .as_ref()
            .map(|(_, c)| format!(" after {c}"))
            .unwrap_or_default();
        (
            capture.as_ref().map_or(0, |c| c.0),
            format!("loses {lost}{got}{after}"),
        )
    });
    // A capture that promotes is already named by the capture.
    let allows = promotion
        .filter(|(i, _)| capture.as_ref().is_none_or(|(c, _)| c != i))
        .map(|(i, p)| (i, format!("allows {p}")));
    let mut parts: Vec<(usize, String)> = loses.into_iter().chain(allows).collect();
    parts.sort_by_key(|&(i, _)| i);
    let parts: Vec<String> = parts.into_iter().map(|(_, t)| t).collect();
    join_and(&parts).unwrap_or_else(|| format!("loses material{after_reply}"))
}

/// One-line summary: the score, the side to move's plan (its own first
/// moves of the principal variation, attributed by name) and the largest
/// root breakdown term, e.g. `White is winning (+5.6); Black plans ...g5
/// and ...f6; key term: Material (+5.0 for White)`.
pub(crate) fn summary(root: &Position, score: i32, pv: &[Move], breakdown: &[EvalTerm]) -> String {
    summary_with(root, score, pv, breakdown, None)
}

/// [`summary`] with an engine-specific segment after the score, e.g.
/// `White is slightly better (+0.3); MCTS prefers Nf3 (41% of visits);
/// White plans Nf3 and d4; key term: ...`.
pub(crate) fn summary_with(
    root: &Position,
    score: i32,
    pv: &[Move],
    breakdown: &[EvalTerm],
    note: Option<String>,
) -> String {
    let us = root.side_to_move();
    let path = positions(root, pv);
    let our_moves: Vec<String> = pv
        .iter()
        .zip(&path)
        .step_by(2)
        .take(3)
        .map(|(&mv, p)| move_label(p, mv))
        .collect();
    let plan = join_and(&our_moves).map(|m| format!("{} plans {m}", side_name(us)));

    let head = match mate_in(score) {
        Some(n) if n > 0 => format!("{} mates in {n}", side_name(us)),
        Some(n) => format!("{} mates in {}", side_name(!us), -n),
        None if score.abs() <= EQUAL => {
            format!(
                "Equal position ({} for {})",
                format_pawns(score),
                side_name(us)
            )
        }
        None => {
            let (side, adv) = if score > 0 {
                (us, score)
            } else {
                (!us, -score)
            };
            let word = if adv <= SLIGHTLY {
                "is slightly better"
            } else if adv <= BETTER {
                "is better"
            } else {
                "is winning"
            };
            format!("{} {word} ({})", side_name(side), format_pawns(adv))
        }
    };

    let key = breakdown
        .iter()
        .map(|t| (t, net(t, Color::White)))
        .filter(|&(_, n)| n.abs() >= MIN_TERM_CP)
        .max_by_key(|&(_, n)| n.abs())
        .map(|(t, n)| {
            let side = if n > 0 { Color::White } else { Color::Black };
            format!(
                "key term: {} ({} for {})",
                t.name,
                format_pawns(n.abs()),
                side_name(side)
            )
        });

    std::iter::once(head)
        .chain(note)
        .chain(plan)
        .chain(key)
        .collect::<Vec<_>>()
        .join("; ")
}

/// What the engine remembers after choosing a move, to read the opponent's
/// reply on the next search.
#[derive(Clone, Debug)]
pub(crate) struct Memory {
    /// Position after the engine's move (opponent to move).
    pub after: Position,
    /// Static breakdown of `after`.
    pub breakdown: Vec<EvalTerm>,
    /// Search score of the engine's move, engine's point of view.
    pub score: i32,
    /// The reply the engine expected (second move of its PV).
    pub expected: Option<Move>,
}

/// Describes the opponent's move from `mem.after` to `pos`, if one legal
/// move connects them. The returned text does not yet include the score
/// comparison (see [`with_score`]).
pub(crate) fn read_opponent(
    mem: &Memory,
    pos: &Position,
    weights: &crate::Weights,
) -> Option<String> {
    let before = &mem.after;
    let them = before.side_to_move();
    if pos.side_to_move() == them {
        return None;
    }
    let mv = before
        .legal_moves()
        .iter()
        .copied()
        .find(|&m| before.with_move(m).hash() == pos.hash())?;
    let mut patterns = Vec::new();
    if let Some(kind) = captured_kind(before, mv) {
        let sq = if mv.is_en_passant() {
            "en passant".to_string()
        } else {
            format!("on {}", mv.to())
        };
        patterns.push(format!("captured our {} {sq}", piece_name(kind)));
    }
    if mv.is_kingside_castle() {
        patterns.push("castled kingside".to_string());
    } else if mv.is_queenside_castle() {
        patterns.push("castled queenside".to_string());
    }
    let moved = before.piece_at(mv.from()).map(|p| p.kind);
    if let Some(kind) = mv.promotion() {
        patterns.push(format!("promoted to a {}", piece_name(kind)));
    } else if moved == Some(PieceKind::Pawn) && is_passed(pos, mv.to(), them) {
        patterns.push(format!("pushed a passed pawn to {}", mv.to()));
    }
    if let Some(kind) = is_development(before, mv) {
        patterns.push(format!("developed the {}", piece_name(kind)));
    }
    if moved == Some(PieceKind::Rook) {
        let file = Bitboard::FILES[usize::from(mv.to().file())];
        let doubled = (pos.pieces(them, PieceKind::Rook) & file)
            .into_iter()
            .any(|sq| {
                sq != mv.to()
                    && (chess_core::attacks::between(sq, mv.to()) & pos.occupied()).is_empty()
            });
        if doubled {
            patterns.push(format!("doubled rooks on the {}-file", file_char(mv.to())));
        }
    }
    if moved == Some(PieceKind::Pawn) && mv.is_capture() {
        let file = Bitboard::FILES[usize::from(mv.from().file())];
        if (pos.pieces_of_kind(PieceKind::Pawn) & file).is_empty() {
            patterns.push(format!("opened the {}-file", file_char(mv.from())));
        }
    }
    if pos.is_check() {
        patterns.push("gave check".to_string());
    } else {
        let before_threats = threats(before, them);
        if let Some((_, kind)) = threats(pos, them)
            .into_iter()
            .find(|t| !before_threats.contains(t))
        {
            patterns.push(format!("attacked our {}", piece_name(kind)));
        }
    }

    let after_terms = crate::eval::breakdown(pos, weights);
    let biggest = term_deltas(&mem.breakdown, &after_terms, them)
        .into_iter()
        .filter(|&(_, d)| d.abs() >= MIN_TERM_CP)
        .max_by_key(|&(_, d)| d.abs());
    let term = match biggest {
        Some((name, d)) => format!("{} for {}", term_text(name, d), side_name(them)),
        None => "no evaluation term changed by 0.05 or more".to_string(),
    };
    let expected = match mem.expected {
        Some(e) if e == mv => "as expected".to_string(),
        Some(e) => format!("unexpected; we expected {}", move_label(before, e)),
        None => "we had no expected reply".to_string(),
    };
    let patterns = if patterns.is_empty() {
        String::new()
    } else {
        format!(" ({})", patterns.join(", "))
    };
    Some(format!(
        "{} played {}{patterns}: {term}; {expected}",
        side_name(them),
        move_label(before, mv)
    ))
}

/// Appends the score change (both from the engine's point of view) to an
/// opponent read.
pub(crate) fn with_score(read: &str, previous: i32, now: i32) -> String {
    format!(
        "{read}; our score {} -> {}",
        format_score(previous),
        format_score(now)
    )
}

fn file_char(sq: Square) -> char {
    char::from(b'a' + sq.file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawns_format() {
        assert_eq!(format_pawns(0), "0.0");
        assert_eq!(format_pawns(4), "0.0");
        assert_eq!(format_pawns(-4), "0.0");
        assert_eq!(format_pawns(5), "+0.1");
        assert_eq!(format_pawns(-60), "-0.6");
        assert_eq!(format_pawns(123), "+1.2");
        assert_eq!(format_pawns(-1050), "-10.5");
    }

    #[test]
    fn counts_and_lists() {
        assert_eq!(count_text(1, PieceKind::Knight), "a knight");
        assert_eq!(count_text(2, PieceKind::Pawn), "two pawns");
        assert_eq!(
            join_and(&["a".into(), "b".into(), "c".into()]).as_deref(),
            Some("a, b and c")
        );
        assert_eq!(join_and(&[]), None);
    }

    #[test]
    fn labels_and_lines() {
        let pos = Position::startpos();
        let e4 = pos.parse_uci("e2e4").unwrap();
        let after = pos.with_move(e4);
        let e5 = after.parse_uci("e7e5").unwrap();
        assert_eq!(move_label(&after, e5), "...e5");
        assert_eq!(line_text(&pos, &[e4, e5]), "e4 e5");
        assert_eq!(line_text(&after, &[e5]), "...e5");
        // Truncated at the first illegal move.
        assert_eq!(legal_prefix(&pos, &[e4, e4]), vec![e4]);
    }

    #[test]
    fn threat_detection() {
        // The knight on d5 attacks the black rook on c7 (lower value).
        let pos = Position::from_fen("4k3/2r5/8/3N4/8/8/8/4K3 b - - 0 1").unwrap();
        assert_eq!(
            threats(&pos, Color::White),
            vec![(Square::C7, PieceKind::Rook)]
        );
        // The rook attacks the undefended knight, and the knight the rook.
        assert_eq!(threats(&pos, Color::Black), vec![]);
    }
}
