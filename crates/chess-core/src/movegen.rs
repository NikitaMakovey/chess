//! Legal move generation.
//!
//! Moves are generated directly as legal moves using a *check mask* (squares
//! that resolve a single check) and *pin rays* (a pinned piece may only move
//! along the line through its king and the pinner). King moves are tested
//! against attacks computed with the king removed from the board, so the king
//! cannot step backwards along a slider's ray. En passant gets a dedicated
//! full occupancy test because it removes two pieces from one rank at once.
//! Pseudo-legal moves are never exposed.

use crate::attacks::{
    between, bishop_attacks, king_attacks, knight_attacks, line, pawn_attacks, rook_attacks,
};
use crate::bitboard::Bitboard;
use crate::moves::{
    CAPTURE, DOUBLE_PUSH, EN_PASSANT, KING_CASTLE, Move, MoveList, QUEEN_CASTLE, QUIET,
};
use crate::position::Position;
use crate::types::{CastlingRights, Color, PieceKind, Square};

/// Which subset of legal moves to generate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GenType {
    /// Every legal move.
    All,
    /// Only legal captures: normal captures, en passant and capturing
    /// promotions (all four promotion pieces). Non-capturing promotions are
    /// *not* included (see [`GenType::Tactical`]).
    Captures,
    /// Only legal non-captures: quiet moves, double pushes, castling and
    /// non-capturing promotions (all four pieces). `Captures` and `Quiets`
    /// partition `All`, which suits staged move ordering.
    Quiets,
    /// `Captures` plus non-capturing promotions (all four pieces): the move
    /// set a quiescence search usually wants, so that a pawn walking to
    /// the last rank is not overlooked.
    Tactical,
}

impl GenType {
    /// Whether non-capturing promotions belong to this set.
    const fn quiet_promotions(self) -> bool {
        !matches!(self, GenType::Captures)
    }

    /// Whether captures (including en passant) belong to this set.
    const fn captures(self) -> bool {
        !matches!(self, GenType::Quiets)
    }

    /// Whether quiet non-promotion moves (incl. castling) belong to this set.
    const fn quiets(self) -> bool {
        matches!(self, GenType::All | GenType::Quiets)
    }
}

impl Position {
    /// All legal moves in this position.
    pub fn legal_moves(&self) -> MoveList {
        let mut list = MoveList::new();
        self.generate_moves(GenType::All, &mut list);
        list
    }

    /// All legal captures (see [`GenType::Captures`]), e.g. for quiescence search.
    pub fn legal_captures(&self) -> MoveList {
        let mut list = MoveList::new();
        self.generate_moves(GenType::Captures, &mut list);
        list
    }

    /// All legal non-captures (see [`GenType::Quiets`]).
    pub fn legal_quiets(&self) -> MoveList {
        let mut list = MoveList::new();
        self.generate_moves(GenType::Quiets, &mut list);
        list
    }

    /// Legal moves of the piece on `from` (empty if the square is empty or
    /// holds an opponent's piece). Promotions appear once per piece kind.
    pub fn legal_moves_from(&self, from: Square) -> MoveList {
        let mut list = MoveList::new();
        self.generate_inner(GenType::All, Bitboard::from_square(from), &mut list);
        list
    }

    /// Destination squares of the legal moves of the piece on `from`
    /// (e.g. to highlight targets in a UI). Castling shows as the king's
    /// destination (`g1`/`c1`).
    pub fn legal_targets(&self, from: Square) -> Bitboard {
        self.legal_moves_from(from)
            .iter()
            .fold(Bitboard::EMPTY, |acc, m| {
                acc | Bitboard::from_square(m.to())
            })
    }

    /// True if the side to move has at least one legal move.
    pub fn has_legal_moves(&self) -> bool {
        !self.legal_moves().is_empty()
    }

    /// True if `m` is a legal move in this position.
    ///
    /// Only the moves of the piece on `m.from()` are generated, so this is
    /// cheap enough to validate a transposition-table or killer move before
    /// [`make_move`](Self::make_move).
    pub fn is_legal(&self, m: Move) -> bool {
        match self.piece_at(m.from()) {
            Some(p) if p.color == self.side_to_move() => {
                self.legal_moves_from(m.from()).contains(&m)
            }
            _ => false,
        }
    }

    /// Appends the legal moves of the requested type to `list`.
    pub fn generate_moves(&self, gen_type: GenType, list: &mut MoveList) {
        self.generate_inner(gen_type, Bitboard::FULL, list);
    }

    /// Generates the legal moves of type `gen_type` for our pieces standing
    /// on `from_mask`.
    fn generate_inner(&self, gen_type: GenType, from_mask: Bitboard, list: &mut MoveList) {
        let us = self.side_to_move();
        let them = !us;
        let our = self.occupied_by(us);
        let their = self.occupied_by(them);
        let occ = our | their;
        if self.pieces(us, PieceKind::King).is_empty() {
            return;
        }
        let ksq = self.king_square(us);
        let checkers = self.checkers();
        // Destinations for non-pawn pieces.
        let type_mask = match (gen_type.captures(), gen_type.quiets()) {
            (true, true) => Bitboard::FULL,
            (true, false) => their,
            (false, true) => !their,
            (false, false) => Bitboard::EMPTY,
        };

        // King moves: test destination with the king lifted off the board.
        if from_mask.contains(ksq) {
            let occ_without_king = occ ^ Bitboard::from_square(ksq);
            for to in king_attacks(ksq) & !our & type_mask {
                if (self.attackers_to(to, occ_without_king) & their).is_empty() {
                    list.push(Move::new(ksq, to, capture_flag(their, to)));
                }
            }
        }

        if checkers.more_than_one() {
            return; // double check: only king moves
        }
        let check_mask = match checkers.lsb() {
            None => Bitboard::FULL,
            Some(checker) => between(ksq, checker) | checkers,
        };

        // Pinned pieces: our single piece between the king and an enemy slider.
        let their_rq = self.pieces(them, PieceKind::Rook) | self.pieces(them, PieceKind::Queen);
        let their_bq = self.pieces(them, PieceKind::Bishop) | self.pieces(them, PieceKind::Queen);
        let snipers =
            (rook_attacks(ksq, their) & their_rq) | (bishop_attacks(ksq, their) & their_bq);
        let mut pinned = Bitboard::EMPTY;
        for sniper in snipers {
            let blockers = between(ksq, sniper) & occ;
            if !blockers.more_than_one() && (blockers & our).any() {
                pinned |= blockers;
            }
        }
        let allowed = |from: Square| {
            if pinned.contains(from) {
                line(ksq, from)
            } else {
                Bitboard::FULL
            }
        };

        let target = !our & check_mask & type_mask;

        for from in self.pieces(us, PieceKind::Knight) & !pinned & from_mask {
            for to in knight_attacks(from) & target {
                list.push(Move::new(from, to, capture_flag(their, to)));
            }
        }
        let queens = self.pieces(us, PieceKind::Queen);
        for from in (self.pieces(us, PieceKind::Bishop) | queens) & from_mask {
            for to in bishop_attacks(from, occ) & target & allowed(from) {
                list.push(Move::new(from, to, capture_flag(their, to)));
            }
        }
        for from in (self.pieces(us, PieceKind::Rook) | queens) & from_mask {
            for to in rook_attacks(from, occ) & target & allowed(from) {
                list.push(Move::new(from, to, capture_flag(their, to)));
            }
        }

        let pawns = self.pieces(us, PieceKind::Pawn) & from_mask;
        self.generate_pawn_moves(gen_type, list, pawns, check_mask, ksq, &allowed);

        if gen_type.quiets() && checkers.is_empty() && from_mask.contains(ksq) {
            self.generate_castling(list, ksq);
        }
    }

    fn generate_pawn_moves(
        &self,
        gen_type: GenType,
        list: &mut MoveList,
        pawns: Bitboard,
        check_mask: Bitboard,
        ksq: Square,
        allowed: &dyn Fn(Square) -> Bitboard,
    ) {
        let us = self.side_to_move();
        let them = !us;
        let their = self.occupied_by(them);
        let occ = self.occupied();
        let (dir, promo_rank, start_rank) = match us {
            Color::White => (1i8, 7u8, 1u8),
            Color::Black => (-1i8, 0u8, 6u8),
        };
        let quiet_allowed = gen_type.quiets();
        let promo_allowed = gen_type.quiet_promotions();
        let captures_allowed = gen_type.captures();

        for from in pawns {
            let allowed_to = allowed(from) & check_mask;

            let capture_targets = if captures_allowed {
                pawn_attacks(us, from) & their & allowed_to
            } else {
                Bitboard::EMPTY
            };
            for to in capture_targets {
                if to.rank() == promo_rank {
                    push_promotions(list, from, to, true);
                } else {
                    list.push(Move::new(from, to, CAPTURE));
                }
            }

            if let Some(one) = from.offset(0, dir) {
                if !occ.contains(one) {
                    if allowed_to.contains(one) {
                        if one.rank() == promo_rank {
                            if promo_allowed {
                                push_promotions(list, from, one, false);
                            }
                        } else if quiet_allowed {
                            list.push(Move::new(from, one, QUIET));
                        }
                    }
                    if quiet_allowed && from.rank() == start_rank {
                        if let Some(two) = one.offset(0, dir) {
                            if !occ.contains(two) && allowed_to.contains(two) {
                                list.push(Move::new(from, two, DOUBLE_PUSH));
                            }
                        }
                    }
                }
            }

            if let Some(ep) = self.ep_square() {
                if captures_allowed && pawn_attacks(us, from).contains(ep) {
                    self.try_en_passant(list, from, ep, ksq, check_mask);
                }
            }
        }
    }

    fn try_en_passant(
        &self,
        list: &mut MoveList,
        from: Square,
        ep: Square,
        ksq: Square,
        check_mask: Bitboard,
    ) {
        if self.en_passant_is_legal(from, ep, ksq, check_mask) {
            list.push(Move::new(from, ep, EN_PASSANT));
        }
    }

    /// Full legality test for the en-passant capture `from` x `ep` by the
    /// side to move (the caller has checked that a pawn on `from` attacks
    /// `ep`).
    fn en_passant_is_legal(
        &self,
        from: Square,
        ep: Square,
        ksq: Square,
        check_mask: Bitboard,
    ) -> bool {
        let us = self.side_to_move();
        let them = !us;
        let occ = self.occupied();
        let cap_sq = Square::new_masked(from.rank() * 8 + ep.file());
        // Sanity: the captured pawn must be there and the target empty.
        if !self.pieces(them, PieceKind::Pawn).contains(cap_sq) || occ.contains(ep) {
            return false;
        }
        // Must resolve any check: either block on `ep` or capture the checker.
        if !check_mask.contains(ep) && !check_mask.contains(cap_sq) {
            return false;
        }
        // Full test: remove both pawns, add ours on `ep`, look for sliders.
        // This handles diagonal pins and the horizontal "two pawns vanish" case.
        let occ_after = (occ ^ Bitboard::from_square(from) ^ Bitboard::from_square(cap_sq))
            | Bitboard::from_square(ep);
        let rq = self.pieces(them, PieceKind::Rook) | self.pieces(them, PieceKind::Queen);
        let bq = self.pieces(them, PieceKind::Bishop) | self.pieces(them, PieceKind::Queen);
        (rook_attacks(ksq, occ_after) & rq).is_empty()
            && (bishop_attacks(ksq, occ_after) & bq).is_empty()
    }

    /// True if the side to move has at least one *legal* en-passant capture,
    /// given the current `checkers` of its king. Used by the Zobrist hash so
    /// that an unusable en-passant square does not change the key.
    pub(crate) fn has_legal_en_passant(&self, checkers: Bitboard) -> bool {
        let Some(ep) = self.ep_square() else {
            return false;
        };
        let us = self.side_to_move();
        let capturers = pawn_attacks(!us, ep) & self.pieces(us, PieceKind::Pawn);
        if capturers.is_empty()
            || checkers.more_than_one()
            || self.pieces(us, PieceKind::King).is_empty()
        {
            return false;
        }
        let ksq = self.king_square(us);
        let check_mask = match checkers.lsb() {
            None => Bitboard::FULL,
            Some(checker) => between(ksq, checker) | checkers,
        };
        capturers
            .iter()
            .any(|from| self.en_passant_is_legal(from, ep, ksq, check_mask))
    }

    fn generate_castling(&self, list: &mut MoveList, ksq: Square) {
        let us = self.side_to_move();
        let them = !us;
        let rank = us.back_rank() * 8;
        let sq = |file: u8| Square::new_masked(rank + file);
        if ksq != sq(4) {
            return;
        }
        let occ = self.occupied();
        let rooks = self.pieces(us, PieceKind::Rook);
        let rights = self.castling_rights();
        let safe = |s: Square| !self.is_square_attacked(s, them);

        if rights.contains(CastlingRights::kingside(us))
            && rooks.contains(sq(7))
            && !occ.contains(sq(5))
            && !occ.contains(sq(6))
            && safe(sq(5))
            && safe(sq(6))
        {
            list.push(Move::new(ksq, sq(6), KING_CASTLE));
        }
        if rights.contains(CastlingRights::queenside(us))
            && rooks.contains(sq(0))
            && !occ.contains(sq(1))
            && !occ.contains(sq(2))
            && !occ.contains(sq(3))
            && safe(sq(3))
            && safe(sq(2))
        {
            list.push(Move::new(ksq, sq(2), QUEEN_CASTLE));
        }
    }
}

#[inline]
fn capture_flag(their: Bitboard, to: Square) -> u16 {
    if their.contains(to) { CAPTURE } else { QUIET }
}

#[inline]
fn push_promotions(list: &mut MoveList, from: Square, to: Square, capture: bool) {
    for kind in PieceKind::PROMOTIONS {
        list.push(Move::promotion_move(from, to, kind, capture));
    }
}
