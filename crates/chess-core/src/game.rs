//! A game record: starting position, played moves (with optional comments),
//! repetition history, PGN tags and game-ending rules.
//!
//! # Draw rules (v1 decision)
//!
//! [`Game::outcome`] ends the game **automatically**: there is no claim
//! mechanism. A threefold repetition or 100 half-moves without a capture or
//! pawn move immediately end the game as a draw, exactly like the fivefold /
//! 75-move rules would. This keeps engine-vs-engine play and the UI simple.
//! Checkmate and stalemate take priority, so a mate delivered on the 100th
//! half-move is still a win.
//!
//! [`Game::push`] refuses moves once [`Game::outcome`] is `Some`. The PGN
//! importer, however, replays recorded games as written (human games may
//! legitimately continue after an unclaimed threefold repetition).

use core::fmt;

use crate::fen::FenError;
use crate::moves::Move;
use crate::position::{Position, Undo};
use crate::san::{SanError, parse_san};
use crate::types::Color;
use crate::uci::{MoveParseError, parse_uci};

/// Who won.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GameResult {
    /// 1-0.
    WhiteWins,
    /// 0-1.
    BlackWins,
    /// ½-½.
    Draw,
}

impl GameResult {
    /// The PGN result token: `"1-0"`, `"0-1"` or `"1/2-1/2"`.
    pub const fn as_pgn(self) -> &'static str {
        match self {
            GameResult::WhiteWins => "1-0",
            GameResult::BlackWins => "0-1",
            GameResult::Draw => "1/2-1/2",
        }
    }

    /// Parses a PGN result token (`"*"` yields `None`, as does anything else).
    pub fn from_pgn(token: &str) -> Option<GameResult> {
        match token {
            "1-0" => Some(GameResult::WhiteWins),
            "0-1" => Some(GameResult::BlackWins),
            "1/2-1/2" => Some(GameResult::Draw),
            _ => None,
        }
    }

    /// The win for `color`.
    pub const fn win_for(color: Color) -> GameResult {
        match color {
            Color::White => GameResult::WhiteWins,
            Color::Black => GameResult::BlackWins,
        }
    }
}

impl fmt::Display for GameResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_pgn())
    }
}

/// Why the game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum OutcomeReason {
    /// The side to move is checkmated.
    Checkmate,
    /// The side to move has no legal move and is not in check.
    Stalemate,
    /// The current position occurred (at least) three times.
    ThreefoldRepetition,
    /// 100 half-moves without a capture or pawn move.
    FiftyMoveRule,
    /// Neither side can mate (see [`Position::is_insufficient_material`]).
    InsufficientMaterial,
    /// The current position occurred five times. Only reachable when a game
    /// was continued past a threefold repetition (e.g. imported from PGN).
    FivefoldRepetition,
    /// 150 half-moves without a capture or pawn move. Only reachable from
    /// such a FEN or an imported game.
    SeventyFiveMoveRule,
}

impl OutcomeReason {
    /// True for draws that FIDE rules make *claimable* rather than
    /// automatic (threefold repetition, 50-move rule). This crate's
    /// [`Game::outcome`] still reports them as game-ending, but
    /// [`Game::result_token`] lets a recorded result override them.
    pub const fn is_claimable(self) -> bool {
        matches!(
            self,
            OutcomeReason::ThreefoldRepetition | OutcomeReason::FiftyMoveRule
        )
    }
}

/// How a game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Outcome {
    /// Who won.
    pub result: GameResult,
    /// Why.
    pub reason: OutcomeReason,
}

/// A move played in a [`Game`] with an optional comment (e.g. the engine's
/// explanation), exported to PGN as `{ ... }` after the move.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GameMove {
    /// The move.
    pub mv: Move,
    /// Comment attached after the move, if any.
    pub comment: Option<String>,
}

/// Errors from [`Game`] operations.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GameError {
    /// The move is not legal in the current position.
    IllegalMove(Move),
    /// A UCI string could not be resolved.
    Uci(MoveParseError),
    /// A SAN string could not be resolved.
    San(SanError),
    /// The game is already over.
    GameOver(Outcome),
    /// No move with this (0-based) ply index.
    NoSuchPly(usize),
    /// Tag names must be non-empty and consist of ASCII letters, digits and
    /// `_`.
    InvalidTagName(String),
}

impl fmt::Display for GameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GameError::IllegalMove(m) => write!(f, "illegal move {m}"),
            GameError::Uci(e) => e.fmt(f),
            GameError::San(e) => e.fmt(f),
            GameError::GameOver(o) => write!(f, "game is over ({:?}, {})", o.reason, o.result),
            GameError::NoSuchPly(p) => write!(f, "no move at ply index {p}"),
            GameError::InvalidTagName(n) => write!(f, "invalid tag name '{n}'"),
        }
    }
}

impl std::error::Error for GameError {}

impl From<SanError> for GameError {
    fn from(e: SanError) -> GameError {
        GameError::San(e)
    }
}

impl From<MoveParseError> for GameError {
    fn from(e: MoveParseError) -> GameError {
        GameError::Uci(e)
    }
}

/// The Seven Tag Roster, in PGN export order.
pub const SEVEN_TAG_ROSTER: [&str; 7] =
    ["Event", "Site", "Date", "Round", "White", "Black", "Result"];

/// A chess game record.
///
/// Holds the starting position, the moves played (each with an optional
/// comment), the Zobrist key after every ply (for repetition detection), and
/// an ordered list of PGN tags. See the [module docs](self) for the draw
/// rules.
///
/// Ply indices are 0-based into [`moves`](Game::moves); positions are
/// numbered by the number of plies played, so
/// [`position_at(i + 1)`](Game::position_at) is the position after
/// `moves()[i]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    start: Position,
    position: Position,
    moves: Vec<GameMove>,
    undos: Vec<Undo>,
    /// `keys[i]` is the hash after `i` plies (`keys[0]` = start position).
    keys: Vec<u64>,
    tags: Vec<(String, String)>,
    comment: Option<String>,
}

impl Default for Game {
    fn default() -> Game {
        Game::new()
    }
}

impl Game {
    /// A new game from the standard starting position with default Seven
    /// Tag Roster values (`"?"`, date `"????.??.??"`, result `"*"`).
    pub fn new() -> Game {
        Game::from_position(Position::startpos())
    }

    /// A new game starting from `pos`.
    pub fn from_position(pos: Position) -> Game {
        let tags = SEVEN_TAG_ROSTER
            .iter()
            .map(|&name| {
                let value = match name {
                    "Date" => "????.??.??",
                    "Result" => "*",
                    _ => "?",
                };
                (name.to_owned(), value.to_owned())
            })
            .collect();
        Game {
            start: pos,
            position: pos,
            moves: Vec::new(),
            undos: Vec::new(),
            keys: vec![pos.hash()],
            tags,
            comment: None,
        }
    }

    /// A new game starting from a FEN.
    pub fn from_fen(fen: &str) -> Result<Game, FenError> {
        Position::from_fen(fen).map(Game::from_position)
    }

    /// The starting position.
    pub fn start_position(&self) -> &Position {
        &self.start
    }

    /// True if the game starts from the standard starting position.
    pub fn starts_from_startpos(&self) -> bool {
        self.start == Position::startpos()
    }

    /// The current position.
    pub fn position(&self) -> &Position {
        &self.position
    }

    /// The moves played so far, with their comments.
    pub fn moves(&self) -> &[GameMove] {
        &self.moves
    }

    /// Number of plies (half-moves) played.
    pub fn ply_count(&self) -> usize {
        self.moves.len()
    }

    /// Zobrist keys of every position of the game: index `i` is the key
    /// after `i` plies; the last entry is the current position's key.
    pub fn hash_history(&self) -> &[u64] {
        &self.keys
    }

    /// Plays `m` after checking that it is legal and the game is not over.
    pub fn push(&mut self, m: Move) -> Result<(), GameError> {
        if let Some(o) = self.outcome() {
            return Err(GameError::GameOver(o));
        }
        self.push_unchecked_end(m)
    }

    /// Plays a legal move even if the game is already decided by a draw rule
    /// (used by the PGN importer).
    pub(crate) fn push_unchecked_end(&mut self, m: Move) -> Result<(), GameError> {
        if !self.position.is_legal(m) {
            return Err(GameError::IllegalMove(m));
        }
        let undo = self.position.make_move(m);
        self.undos.push(undo);
        self.keys.push(self.position.hash());
        self.moves.push(GameMove {
            mv: m,
            comment: None,
        });
        Ok(())
    }

    /// Parses a SAN move (leniently, see [`parse_san`]) and plays it.
    pub fn push_san(&mut self, san: &str) -> Result<Move, GameError> {
        let m = parse_san(&self.position, san)?;
        self.push(m)?;
        Ok(m)
    }

    /// Parses a UCI move and plays it.
    pub fn push_uci(&mut self, uci: &str) -> Result<Move, GameError> {
        let m = parse_uci(&self.position, uci)?;
        self.push(m)?;
        Ok(m)
    }

    /// Takes back the last move, returning it (with its comment), or `None`
    /// at the start of the game.
    pub fn pop(&mut self) -> Option<GameMove> {
        let gm = self.moves.pop()?;
        let undo = self.undos.pop()?;
        self.keys.pop();
        self.position.unmake_move(gm.mv, undo);
        Some(gm)
    }

    /// Sets (or with `None` clears) the comment of the move with 0-based ply
    /// index `ply`. Whitespace is kept as given; PGN export normalizes it.
    pub fn set_comment(&mut self, ply: usize, text: Option<String>) -> Result<(), GameError> {
        let gm = self.moves.get_mut(ply).ok_or(GameError::NoSuchPly(ply))?;
        gm.comment = text;
        Ok(())
    }

    /// The comment of the move with 0-based ply index `ply`.
    pub fn comment(&self, ply: usize) -> Option<&str> {
        self.moves.get(ply)?.comment.as_deref()
    }

    /// The game comment (exported before the first move).
    pub fn game_comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// Sets or clears the game comment.
    pub fn set_game_comment(&mut self, text: Option<String>) {
        self.comment = text;
    }

    /// The position after `ply` plies (0 = start), replayed from the start;
    /// `None` if `ply > ply_count()`.
    pub fn position_at(&self, ply: usize) -> Option<Position> {
        if ply > self.moves.len() {
            return None;
        }
        let mut pos = self.start;
        for gm in &self.moves[..ply] {
            pos.make_move(gm.mv);
        }
        Some(pos)
    }

    /// How many times the current position has occurred, counting the
    /// current occurrence.
    ///
    /// Only positions with the same side to move inside the half-move-clock
    /// window (since the last capture or pawn move, and not before the game
    /// start) are compared, by full Zobrist key. Keys include castling rights
    /// and the en-passant file only when an en-passant capture is legal.
    pub fn repetition_count(&self) -> usize {
        let n = self.keys.len() - 1;
        let current = self.keys[n];
        let window = usize::from(self.position.halfmove_clock()).min(n);
        1 + (2..=window)
            .step_by(2)
            .filter(|&back| self.keys[n - back] == current)
            .count()
    }

    /// True if the current position has occurred at least `count` times
    /// (including now). `is_repetition(3)` is threefold repetition.
    pub fn is_repetition(&self, count: usize) -> bool {
        self.repetition_count() >= count
    }

    /// The game outcome, or `None` while the game is in progress.
    ///
    /// Evaluated in this order: checkmate, stalemate, insufficient
    /// material, fivefold / threefold repetition, 75-move / 50-move rule.
    /// Threefold repetition and the 50-move rule end the game automatically
    /// (no claim needed). Because mate/stalemate are checked first, a mate
    /// on the 100th half-move counts as a win.
    pub fn outcome(&self) -> Option<Outcome> {
        let pos = &self.position;
        let draw = |reason| {
            Some(Outcome {
                result: GameResult::Draw,
                reason,
            })
        };
        if !pos.has_legal_moves() {
            return if pos.is_check() {
                Some(Outcome {
                    result: GameResult::win_for(!pos.side_to_move()),
                    reason: OutcomeReason::Checkmate,
                })
            } else {
                draw(OutcomeReason::Stalemate)
            };
        }
        if pos.is_insufficient_material() {
            return draw(OutcomeReason::InsufficientMaterial);
        }
        let reps = self.repetition_count();
        if reps >= 5 {
            return draw(OutcomeReason::FivefoldRepetition);
        }
        if reps >= 3 {
            return draw(OutcomeReason::ThreefoldRepetition);
        }
        if pos.halfmove_clock() >= 150 {
            return draw(OutcomeReason::SeventyFiveMoveRule);
        }
        if pos.halfmove_clock() >= 100 {
            return draw(OutcomeReason::FiftyMoveRule);
        }
        None
    }

    /// The PGN result token for this game.
    ///
    /// * A mandatory outcome (checkmate, stalemate, insufficient material,
    ///   fivefold repetition, 75-move rule) always wins.
    /// * Otherwise a valid recorded `Result` tag other than `"*"` is kept
    ///   (e.g. a resignation `"1-0"`), even if the final position is past a
    ///   threefold repetition or the 50-move mark: over the board those
    ///   draws must be claimed, so an imported game may legitimately have
    ///   continued and ended differently.
    /// * Otherwise the claimable draw from [`outcome`](Game::outcome), if
    ///   any (this app treats them as automatic), else `"*"`.
    pub fn result_token(&self) -> &'static str {
        let outcome = self.outcome();
        if let Some(o) = outcome {
            if !o.reason.is_claimable() {
                return o.result.as_pgn();
            }
        }
        let recorded = self.tag("Result").and_then(GameResult::from_pgn);
        match (recorded, outcome) {
            (Some(r), _) => r.as_pgn(),
            (None, Some(o)) => o.result.as_pgn(),
            (None, None) => "*",
        }
    }

    /// All tags in stored order (the Seven Tag Roster first for games
    /// created by [`Game::new`]). `SetUp`/`FEN` are not stored; PGN export
    /// derives them from the starting position.
    pub fn tags(&self) -> &[(String, String)] {
        &self.tags
    }

    /// Value of tag `name`.
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Sets tag `name` (replacing the value in place if present, appending
    /// otherwise). `SetUp` and `FEN` are ignored (they are derived from the
    /// starting position on export).
    pub fn set_tag(&mut self, name: &str, value: &str) -> Result<(), GameError> {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(GameError::InvalidTagName(crate::uci::quote(name)));
        }
        if name == "SetUp" || name == "FEN" {
            return Ok(());
        }
        match self.tags.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => value.clone_into(v),
            None => self.tags.push((name.to_owned(), value.to_owned())),
        }
        Ok(())
    }

    /// Removes tag `name`, returning its value.
    pub fn remove_tag(&mut self, name: &str) -> Option<String> {
        let i = self.tags.iter().position(|(n, _)| n == name)?;
        Some(self.tags.remove(i).1)
    }
}
