//! The UI-independent game model: everything the Play screen shows and the
//! rules for what the human may do, with no Leptos or browser types, so it
//! is unit-tested natively.
//!
//! The Leptos components keep one [`GameState`] in a signal and call its
//! methods from event handlers; the engine worker is driven from outside
//! (see [`crate::engine_client`]) using [`GameState::think_request`] and
//! [`GameState::apply_ai_move`].

use core::time::Duration;

use chess_core::{
    Bitboard, Color, Game, GameResult, Move, Outcome, OutcomeReason, PieceKind, Position, Square,
    san,
};
use engine::{EngineSpec, Limits, Thought};
use worker::ThinkRequest;

/// Which side the human chooses to play in the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorChoice {
    /// Play White (move first).
    White,
    /// Play Black.
    Black,
    /// Pick a side at random when the game starts.
    Random,
}

impl ColorChoice {
    /// The human's color; `coin` (any `bool` from a random source) decides
    /// [`ColorChoice::Random`].
    pub fn resolve(self, coin: bool) -> Color {
        match self {
            ColorChoice::White => Color::White,
            ColorChoice::Black => Color::Black,
            ColorChoice::Random if coin => Color::White,
            ColorChoice::Random => Color::Black,
        }
    }
}

/// The AI opponent of a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opponent {
    /// Which engine plays.
    pub engine: EngineSpec,
    /// Skill level `1..=10` (see [`Limits::for_level`]).
    pub level: u8,
}

impl Opponent {
    /// The PGN player name, e.g. `"alphabeta (level 5)"`; the random mover
    /// has no levels, so it is just `"random"`.
    pub fn label(&self) -> String {
        match self.engine {
            EngineSpec::Random => self.engine.to_string(),
            _ => format!("{} (level {})", self.engine, self.level),
        }
    }
}

/// Whose turn it is, or how the game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The human is to move.
    HumanToMove,
    /// The AI is to move (a search is, or should be, running).
    AiToMove,
    /// The game is over.
    Over(Outcome),
}

/// A pawn move to the last rank waiting for the human to pick a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingPromotion {
    /// The pawn's square.
    pub from: Square,
    /// The promotion square.
    pub to: Square,
}

/// What a board interaction did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing happened (not the human's turn, an empty square, ...).
    None,
    /// The human's piece on this square is now selected; the UI may start
    /// dragging it. `was_selected` tells whether it already was, so a click
    /// without a drag can toggle the selection off.
    Selected {
        /// The square that is now selected.
        square: Square,
        /// True if the square was already selected before this press.
        was_selected: bool,
    },
    /// The selection was cleared.
    Deselected,
    /// A move was played; the AI is now to move unless the game ended.
    Moved,
    /// A promotion move is waiting for [`GameState::choose_promotion`].
    Promotion,
}

/// The state of one game against the AI.
#[derive(Clone, Debug)]
pub struct GameState {
    game: Game,
    human: Color,
    opponent: Opponent,
    seed: u64,
    /// The AI's final thought for each ply it played, `None` for the
    /// human's plies; always `game.ply_count()` long.
    thoughts: Vec<Option<Thought>>,
    selected: Option<Square>,
    promotion: Option<PendingPromotion>,
    /// `Some(ply)` while the user looks at an earlier position (the
    /// position after `ply` plies); `None` shows the live position.
    view_ply: Option<usize>,
    error: Option<String>,
}

impl GameState {
    /// A new game from the starting position. `seed` seeds engines that use
    /// randomness and stays fixed for the game.
    pub fn new(human: Color, opponent: Opponent, seed: u64) -> GameState {
        GameState {
            game: Game::new(),
            human,
            opponent,
            seed,
            thoughts: Vec::new(),
            selected: None,
            promotion: None,
            view_ply: None,
            error: None,
        }
    }

    /// The game record.
    pub fn game(&self) -> &Game {
        &self.game
    }

    /// The human's color.
    pub fn human(&self) -> Color {
        self.human
    }

    /// The AI opponent.
    pub fn opponent(&self) -> Opponent {
        self.opponent
    }

    /// The AI's final thought for each ply (`None` for the human's moves).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by the thinking panel (milestone 5)")
    )]
    pub fn thoughts(&self) -> &[Option<Thought>] {
        &self.thoughts
    }

    /// The selected square, if any.
    pub fn selected(&self) -> Option<Square> {
        self.selected
    }

    /// The promotion waiting for a piece choice, if any.
    pub fn promotion(&self) -> Option<PendingPromotion> {
        self.promotion
    }

    /// The last engine or move error, shown to the user.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Records an error to show (e.g. a worker failure). The AI stops
    /// playing until the next undo or new game.
    pub fn set_error(&mut self, message: String) {
        self.error = Some(message);
    }

    /// Whose turn it is, or the outcome.
    pub fn status(&self) -> Status {
        match self.game.outcome() {
            Some(outcome) => Status::Over(outcome),
            None if self.game.position().side_to_move() == self.human => Status::HumanToMove,
            None => Status::AiToMove,
        }
    }

    /// True when the AI should be searching: its turn and no error.
    pub fn needs_ai_move(&self) -> bool {
        self.status() == Status::AiToMove && self.error.is_none()
    }

    // ----- viewing -------------------------------------------------------

    /// True when the board shows the live (latest) position.
    pub fn is_live(&self) -> bool {
        self.view_ply.is_none()
    }

    /// The ply whose position the board shows (`ply_count()` when live).
    pub fn shown_ply(&self) -> usize {
        self.view_ply.unwrap_or(self.game.ply_count())
    }

    /// The position the board shows.
    pub fn shown_position(&self) -> Position {
        match self.view_ply {
            Some(ply) => self.game.position_at(ply).unwrap_or(*self.game.position()),
            None => *self.game.position(),
        }
    }

    /// The move that led to the shown position, if any.
    pub fn shown_last_move(&self) -> Option<Move> {
        let ply = self.shown_ply();
        ply.checked_sub(1)
            .and_then(|i| self.game.moves().get(i))
            .map(|gm| gm.mv)
    }

    /// The king square to mark as in check in the shown position.
    pub fn shown_check_square(&self) -> Option<Square> {
        let pos = self.shown_position();
        pos.is_check().then(|| pos.king_square(pos.side_to_move()))
    }

    /// Shows the position after `ply` plies (read-only); a ply at or past
    /// the end returns to the live position.
    pub fn jump_to(&mut self, ply: usize) {
        self.view_ply = (ply < self.game.ply_count()).then_some(ply);
        self.selected = None;
        self.promotion = None;
    }

    /// Steps the shown ply by `delta` (clamped to the game).
    pub fn step(&mut self, delta: isize) {
        let ply = self.shown_ply().saturating_add_signed(delta);
        self.jump_to(ply.min(self.game.ply_count()));
    }

    /// Returns to the live position.
    pub fn back_to_live(&mut self) {
        self.view_ply = None;
    }

    /// The moves in SAN, one per ply.
    pub fn san_moves(&self) -> Vec<String> {
        let mut pos = *self.game.start_position();
        self.game
            .moves()
            .iter()
            .map(|gm| {
                let text = san::to_san(&pos, gm.mv);
                pos.make_move(gm.mv);
                text
            })
            .collect()
    }

    // ----- human moves ---------------------------------------------------

    /// True if the human may move now: live view, their turn, no pending
    /// promotion.
    pub fn can_move(&self) -> bool {
        self.is_live() && self.status() == Status::HumanToMove && self.promotion.is_none()
    }

    /// Legal destinations of the human's piece on `from` (empty when the
    /// human may not move it now).
    pub fn targets(&self, from: Square) -> Bitboard {
        let pos = self.game.position();
        match pos.piece_at(from) {
            Some(p) if self.can_move() && p.color == self.human => pos.legal_targets(from),
            _ => Bitboard::EMPTY,
        }
    }

    /// Legal destinations of the selected piece.
    pub fn selected_targets(&self) -> Bitboard {
        self.selected
            .map_or(Bitboard::EMPTY, |from| self.targets(from))
    }

    /// A press (mouse or touch) on `sq`: moves the selected piece there if
    /// legal, else selects the human's piece on `sq`, else deselects.
    pub fn press(&mut self, sq: Square) -> Action {
        if !self.can_move() {
            return Action::None;
        }
        if let Some(from) = self.selected
            && self.targets(from).contains(sq)
        {
            return self.try_move(from, sq);
        }
        if self.targets(sq).any() {
            let was_selected = self.selected == Some(sq);
            self.selected = Some(sq);
            return Action::Selected {
                square: sq,
                was_selected,
            };
        }
        if self.selected.take().is_some() {
            Action::Deselected
        } else {
            Action::None
        }
    }

    /// The release that ends a press on `from` (see [`press`](Self::press)
    /// returning [`Action::Selected`]). `to` is the square under the pointer
    /// (`None` off the board) and `dragged` tells whether the pointer moved
    /// far enough to count as a drag.
    ///
    /// A drag onto a legal square plays the move; any other drag snaps back
    /// and keeps the selection. A click (no drag) on a piece that was
    /// already selected deselects it.
    pub fn release(
        &mut self,
        from: Square,
        to: Option<Square>,
        dragged: bool,
        was_selected: bool,
    ) -> Action {
        if self.selected != Some(from) {
            return Action::None;
        }
        match to {
            Some(to) if dragged && to != from && self.targets(from).contains(to) => {
                self.try_move(from, to)
            }
            Some(to) if !dragged && to == from && was_selected => {
                self.selected = None;
                Action::Deselected
            }
            _ => Action::None,
        }
    }

    /// Plays the human's move `from`→`to` if legal; a promotion waits for
    /// [`choose_promotion`](Self::choose_promotion).
    pub fn try_move(&mut self, from: Square, to: Square) -> Action {
        if !self.can_move() {
            return Action::None;
        }
        let moves = self.game.position().legal_moves_from(from);
        let mut matching = moves.iter().copied().filter(|m| m.to() == to);
        let Some(first) = matching.next() else {
            return Action::None;
        };
        if first.promotion().is_some() {
            self.promotion = Some(PendingPromotion { from, to });
            self.selected = None;
            return Action::Promotion;
        }
        self.play_human(first)
    }

    /// Completes the pending promotion with `kind`.
    pub fn choose_promotion(&mut self, kind: PieceKind) -> Action {
        let Some(PendingPromotion { from, to }) = self.promotion.take() else {
            return Action::None;
        };
        let found = self
            .game
            .position()
            .legal_moves_from(from)
            .iter()
            .copied()
            .find(|m| m.to() == to && m.promotion() == Some(kind));
        match found {
            Some(m) if self.can_move() => self.play_human(m),
            _ => Action::None,
        }
    }

    /// Drops the pending promotion (the pawn stays put).
    pub fn cancel_promotion(&mut self) {
        self.promotion = None;
    }

    fn play_human(&mut self, m: Move) -> Action {
        self.selected = None;
        match self.game.push(m) {
            Ok(()) => {
                self.thoughts.push(None);
                Action::Moved
            }
            Err(e) => {
                self.error = Some(e.to_string());
                Action::None
            }
        }
    }

    // ----- the AI --------------------------------------------------------

    /// The worker request for the AI's move in the live position.
    pub fn think_request(&self, id: u32) -> ThinkRequest {
        let keys = self.game.hash_history();
        ThinkRequest {
            id,
            fen: self.game.position().to_fen(),
            history: keys[..keys.len().saturating_sub(1)].to_vec(),
            engine: self.opponent.engine,
            limits: Limits::for_level(self.opponent.level),
            seed: self.seed,
        }
    }

    /// Plays the AI's chosen move and keeps its thought for this ply.
    /// Fails (changing nothing) if it is not the AI's turn or the move is
    /// not legal.
    pub fn apply_ai_move(&mut self, thought: Thought) -> Result<(), String> {
        if self.status() != Status::AiToMove {
            return Err("the engine answered when it was not its turn".to_owned());
        }
        if thought.best_move.is_null() {
            return Err("the engine returned no move".to_owned());
        }
        self.game
            .push(thought.best_move)
            .map_err(|e| format!("the engine played an invalid move: {e}"))?;
        self.thoughts.push(Some(thought));
        // A move arriving while the user browses history keeps their view;
        // the selection can only belong to the previous position.
        self.selected = None;
        Ok(())
    }

    /// The color that played ply `i` (0-based).
    fn mover(&self, i: usize) -> Color {
        let first = self.game.start_position().side_to_move();
        if i.is_multiple_of(2) { first } else { !first }
    }

    /// True if [`undo`](Self::undo) would take something back: the human
    /// has played at least one move.
    pub fn can_undo(&self) -> bool {
        (0..self.game.ply_count()).any(|i| self.mover(i) == self.human)
    }

    /// Takes back the AI's reply (if any) and the human's last move, so it
    /// is the human's turn again. Returns false if there was nothing to
    /// undo. Clears any error, selection or history view.
    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        while let Some(last) = self.game.ply_count().checked_sub(1) {
            let human_move = self.mover(last) == self.human;
            self.game.pop();
            self.thoughts.truncate(self.game.ply_count());
            if human_move {
                break;
            }
        }
        self.selected = None;
        self.promotion = None;
        self.view_ply = None;
        self.error = None;
        true
    }

    // ----- export --------------------------------------------------------

    /// The game as PGN. `date` is the PGN date (`"YYYY.MM.DD"`). AI moves
    /// carry their thought as a comment (`{+0.35/8 0.21s; summary}`, the
    /// arena's format).
    pub fn pgn(&self, date: &str) -> String {
        let mut game = self.game.clone();
        let ai = self.opponent.label();
        let (white, black) = match self.human {
            Color::White => ("Human".to_owned(), ai),
            Color::Black => (ai, "Human".to_owned()),
        };
        let tags = [
            ("Event", "Casual game".to_owned()),
            ("Site", "Explainable Chess".to_owned()),
            ("Date", date.to_owned()),
            ("Round", "-".to_owned()),
            ("White", white),
            ("Black", black),
            ("Result", game.result_token().to_owned()),
        ];
        for (name, value) in tags {
            // Tag names above are valid, so this cannot fail.
            let _ = game.set_tag(name, &value);
        }
        for (ply, thought) in self.thoughts.iter().enumerate() {
            if let Some(t) = thought {
                let comment = t.pgn_comment(Duration::from_millis(t.time_ms));
                // `ply` is a played ply (thoughts has one entry per ply).
                let _ = game.set_comment(ply, Some(comment));
            }
        }
        game.to_pgn()
    }
}

/// A headline and an explanation for the game-over banner, from the
/// human's point of view.
pub fn outcome_text(outcome: Outcome, human: Color) -> (String, String) {
    let headline = match outcome.result {
        GameResult::Draw => "Draw".to_owned(),
        r if r == GameResult::win_for(human) => "You win".to_owned(),
        _ => "You lose".to_owned(),
    };
    let reason = match outcome.reason {
        OutcomeReason::Checkmate => {
            let winner = match outcome.result {
                GameResult::WhiteWins => "White",
                _ => "Black",
            };
            format!("Checkmate: {winner} wins ({})", outcome.result.as_pgn())
        }
        OutcomeReason::Stalemate => "Stalemate".to_owned(),
        OutcomeReason::ThreefoldRepetition => "Threefold repetition".to_owned(),
        OutcomeReason::FivefoldRepetition => "Fivefold repetition".to_owned(),
        OutcomeReason::FiftyMoveRule => "Fifty-move rule".to_owned(),
        OutcomeReason::SeventyFiveMoveRule => "Seventy-five-move rule".to_owned(),
        OutcomeReason::InsufficientMaterial => "Insufficient material".to_owned(),
        _ => "Game over".to_owned(),
    };
    (headline, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ab(level: u8) -> Opponent {
        Opponent {
            engine: EngineSpec::AlphaBeta,
            level,
        }
    }

    fn sq(name: &str) -> Square {
        name.parse().unwrap()
    }

    /// A thought that plays `uci` in the state's live position.
    fn thought(state: &GameState, uci: &str, summary: &str) -> Thought {
        Thought {
            best_move: state.game().position().parse_uci(uci).unwrap(),
            score_cp: 35,
            mate_in: None,
            depth: 8,
            nodes: 1000,
            time_ms: 210,
            eval_breakdown: Vec::new(),
            principal_variation: Vec::new(),
            candidates: Vec::new(),
            opponent_read: None,
            summary: summary.to_owned(),
        }
    }

    #[test]
    fn color_choice_and_labels() {
        assert_eq!(ColorChoice::White.resolve(false), Color::White);
        assert_eq!(ColorChoice::Black.resolve(true), Color::Black);
        assert_eq!(ColorChoice::Random.resolve(true), Color::White);
        assert_eq!(ColorChoice::Random.resolve(false), Color::Black);
        assert_eq!(ab(5).label(), "alphabeta (level 5)");
        let random = Opponent {
            engine: EngineSpec::Random,
            level: 3,
        };
        assert_eq!(random.label(), "random");
    }

    #[test]
    fn click_click_move_and_turns() {
        let mut s = GameState::new(Color::White, ab(3), 1);
        assert_eq!(s.status(), Status::HumanToMove);
        assert!(!s.needs_ai_move());
        // Opponent piece and empty squares do nothing.
        assert_eq!(s.press(sq("e7")), Action::None);
        assert_eq!(s.press(sq("e4")), Action::None);
        assert_eq!(
            s.press(sq("e2")),
            Action::Selected {
                square: sq("e2"),
                was_selected: false
            }
        );
        assert_eq!(s.selected_targets().count(), 2);
        assert_eq!(s.press(sq("e4")), Action::Moved);
        assert_eq!(s.selected(), None);
        assert_eq!(s.status(), Status::AiToMove);
        assert!(s.needs_ai_move());
        assert_eq!(s.thoughts(), &[None]);
        // Not the human's turn: nothing can be selected.
        assert_eq!(s.press(sq("d2")), Action::None);
        assert!(s.targets(sq("d2")).is_empty());
    }

    #[test]
    fn selection_switch_and_toggle() {
        let mut s = GameState::new(Color::White, ab(3), 1);
        s.press(sq("e2"));
        // Pressing another own piece switches the selection.
        assert_eq!(
            s.press(sq("g1")),
            Action::Selected {
                square: sq("g1"),
                was_selected: false
            }
        );
        // Pressing it again, then releasing without a drag, deselects.
        let again = s.press(sq("g1"));
        assert_eq!(
            again,
            Action::Selected {
                square: sq("g1"),
                was_selected: true
            }
        );
        assert_eq!(
            s.release(sq("g1"), Some(sq("g1")), false, true),
            Action::Deselected
        );
        assert_eq!(s.selected(), None);
        // A press on an empty, non-target square clears a selection.
        s.press(sq("g1"));
        assert_eq!(s.press(sq("e5")), Action::Deselected);
    }

    #[test]
    fn drag_and_drop() {
        let mut s = GameState::new(Color::White, ab(3), 1);
        s.press(sq("g1"));
        // Illegal drop and off-board drop snap back, keeping the selection.
        assert_eq!(
            s.release(sq("g1"), Some(sq("g3")), true, false),
            Action::None
        );
        assert_eq!(s.release(sq("g1"), None, true, false), Action::None);
        assert_eq!(s.selected(), Some(sq("g1")));
        assert_eq!(
            s.release(sq("g1"), Some(sq("f3")), true, false),
            Action::Moved
        );
        assert_eq!(s.game().ply_count(), 1);
    }

    #[test]
    fn promotion_flow() {
        let mut s = GameState::new(Color::White, ab(1), 1);
        s.game = Game::from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
        s.press(sq("a7"));
        assert_eq!(s.press(sq("a8")), Action::Promotion);
        assert_eq!(
            s.promotion(),
            Some(PendingPromotion {
                from: sq("a7"),
                to: sq("a8")
            })
        );
        // The board is locked while the picker is open.
        assert!(!s.can_move());
        s.cancel_promotion();
        assert_eq!(s.game().ply_count(), 0);
        assert_eq!(s.try_move(sq("a7"), sq("a8")), Action::Promotion);
        assert_eq!(s.choose_promotion(PieceKind::Knight), Action::Moved);
        assert_eq!(s.san_moves(), ["a8=N"]);
        assert_eq!(s.choose_promotion(PieceKind::Queen), Action::None);
    }

    #[test]
    fn ai_request_and_reply() {
        let mut s = GameState::new(Color::Black, ab(4), 99);
        assert!(s.needs_ai_move());
        assert!(!s.can_undo());
        let req = s.think_request(7);
        assert_eq!(req.id, 7);
        assert_eq!(req.fen, chess_core::STARTPOS_FEN);
        assert!(req.history.is_empty());
        assert_eq!(req.limits, Limits::for_level(4));
        assert_eq!(req.seed, 99);
        let t = thought(&s, "e2e4", "White is slightly better");
        s.apply_ai_move(t.clone()).unwrap();
        assert_eq!(s.thoughts(), &[Some(t.clone())]);
        assert_eq!(s.status(), Status::HumanToMove);
        // A second (stale) reply is refused.
        assert!(s.apply_ai_move(t).is_err());
        // History for the next request: keys before the current position.
        s.press(sq("e7"));
        s.press(sq("e5"));
        let req = s.think_request(8);
        assert_eq!(req.history, s.game().hash_history()[..2]);
    }

    #[test]
    fn illegal_ai_move_is_an_error() {
        let mut s = GameState::new(Color::Black, ab(4), 1);
        let mut t = thought(&s, "e2e4", "");
        t.best_move = Move::NULL;
        assert!(s.apply_ai_move(t.clone()).is_err());
        // e7e5 is not legal for White.
        let black_pos = Position::startpos().with_move(t.best_move);
        t.best_move = black_pos.parse_uci("e7e5").unwrap();
        assert!(s.apply_ai_move(t).is_err());
        assert_eq!(s.game().ply_count(), 0);
        s.set_error("boom".to_owned());
        assert!(!s.needs_ai_move());
    }

    #[test]
    fn undo_takes_back_reply_and_own_move() {
        let mut s = GameState::new(Color::White, ab(2), 1);
        s.try_move(sq("e2"), sq("e4"));
        let t = thought(&s, "e7e5", "");
        s.apply_ai_move(t).unwrap();
        s.try_move(sq("g1"), sq("f3"));
        // AI still thinking: undo takes back only the human's move.
        assert!(s.undo());
        assert_eq!(s.game().ply_count(), 2);
        assert_eq!(s.thoughts().len(), 2);
        assert_eq!(s.status(), Status::HumanToMove);
        // Human to move: undo takes back the AI reply and the human move.
        assert!(s.undo());
        assert_eq!(s.game().ply_count(), 0);
        assert!(s.thoughts().is_empty());
        assert!(!s.undo());
    }

    #[test]
    fn undo_as_black_keeps_ai_first_move() {
        let mut s = GameState::new(Color::Black, ab(2), 1);
        let t = thought(&s, "d2d4", "");
        s.apply_ai_move(t).unwrap();
        assert!(!s.can_undo());
        s.try_move(sq("d7"), sq("d5"));
        let t = thought(&s, "c2c4", "");
        s.apply_ai_move(t).unwrap();
        s.set_error("x".to_owned());
        assert!(s.undo());
        assert_eq!(s.game().ply_count(), 1);
        assert_eq!(s.status(), Status::HumanToMove);
        assert_eq!(s.error(), None);
    }

    #[test]
    fn history_view_is_read_only() {
        let mut s = GameState::new(Color::White, ab(2), 1);
        s.try_move(sq("e2"), sq("e4"));
        let t = thought(&s, "e7e5", "");
        s.apply_ai_move(t).unwrap();
        assert_eq!(s.shown_ply(), 2);
        s.step(-1);
        assert_eq!(s.shown_ply(), 1);
        assert!(!s.is_live());
        assert_eq!(
            s.shown_last_move().map(Move::to_uci).as_deref(),
            Some("e2e4")
        );
        assert_eq!(s.press(sq("d2")), Action::None);
        s.step(-5);
        assert_eq!(s.shown_ply(), 0);
        assert_eq!(s.shown_position(), Position::startpos());
        assert_eq!(s.shown_last_move(), None);
        s.step(1);
        s.step(1);
        assert!(s.is_live());
        s.jump_to(1);
        s.back_to_live();
        assert!(s.is_live());
        s.jump_to(99);
        assert!(s.is_live());
    }

    #[test]
    fn check_and_outcome() {
        let mut s = GameState::new(Color::White, ab(2), 1);
        for san in ["f3", "e5", "g4", "Qh4#"] {
            s.game.push_san(san).unwrap();
        }
        assert_eq!(s.shown_check_square(), Some(sq("e1")));
        let Status::Over(outcome) = s.status() else {
            panic!("game should be over");
        };
        let (headline, reason) = outcome_text(outcome, s.human());
        assert_eq!(headline, "You lose");
        assert_eq!(reason, "Checkmate: Black wins (0-1)");
        assert!(!s.can_move());
        assert!(!s.needs_ai_move());
    }

    #[test]
    fn pgn_export_has_tags_and_ai_comments() {
        let mut s = GameState::new(Color::White, ab(5), 1);
        s.try_move(sq("e2"), sq("e4"));
        let t = thought(&s, "e7e5", "Equal");
        s.apply_ai_move(t).unwrap();
        let pgn = s.pgn("2026.12.07");
        assert!(pgn.contains("[White \"Human\"]"), "{pgn}");
        assert!(pgn.contains("[Black \"alphabeta (level 5)\"]"), "{pgn}");
        assert!(pgn.contains("[Date \"2026.12.07\"]"), "{pgn}");
        assert!(pgn.contains("[Result \"*\"]"), "{pgn}");
        assert!(pgn.contains("1. e4 e5 {+0.35/8 0.21s; Equal} *"), "{pgn}");
        assert!(chess_core::parse_pgn(&pgn).is_ok());
    }
}
