//! The UI-independent game model: everything the board, move list and
//! thinking panel show and the rules for what the human may do, with no
//! Leptos or browser types, so it is unit-tested natively.
//!
//! The Leptos components keep one [`GameState`] in a signal and call its
//! methods from event handlers; the engine workers are driven from outside
//! (see [`crate::engine_client`]) using [`GameState::think_request`] and
//! [`GameState::apply_ai_move`].
//!
//! A game has two [`Player`]s: one human and one engine (Play mode) or two
//! engines (Watch mode).
//!
//! # Per-ply thinking and what "viewing ply N" means
//!
//! Plies are counted from the start position: "ply N" is **the position
//! after N plies** (ply 0 is the start, ply `ply_count()` the live end).
//! Move `N + 1` is played *from* ply N. The thinking stored for ply N
//! ([`GameState::thought_at`]) is the [`Thought`] that chose (or, for
//! [`ThoughtSource::Analysis`], evaluated) move `N + 1`, so when the user
//! views ply N the board shows that position and the arrows show that
//! thought's line. At the live end of a game in progress there is no
//! stored thought yet; the UI shows the engine's streaming thought instead.
//!
//! The eval graph and the mistake marks use [`GameState::eval_thought_at`]
//! instead: the post-game analysis where there is one, so that a review
//! judges every move with the same engine and depth (see
//! [`crate::review`]).

use core::time::Duration;

use chess_core::{
    Bitboard, Color, Game, GameError, GameResult, Move, Outcome, OutcomeReason, PieceKind,
    Position, Square, san,
};
use engine::{EngineSpec, Limits, Personality, Thought, personality};
use serde::{Deserialize, Serialize};
use worker::ThinkRequest;

/// Which side the human chooses to play in the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

    /// Parses a [label](Self::label) back (`"mcts:aggressive (level 4)"`,
    /// `"random"`); `None` if it is not one. The random mover gets level 1.
    pub fn from_label(label: &str) -> Option<Opponent> {
        let (spec, level) = match label.strip_suffix(')') {
            Some(rest) => {
                let (spec, level) = rest.split_once(" (level ")?;
                (spec, level.parse::<u8>().ok()?)
            }
            None => (label, 1),
        };
        let engine = spec.parse::<EngineSpec>().ok()?;
        let has_level = engine != EngineSpec::Random;
        if has_level != label.ends_with(')') || !(1..=Limits::MAX_LEVEL).contains(&level) {
            return None;
        }
        Some(Opponent { engine, level })
    }

    /// The same opponent with the level clamped to `1..=10` (for settings
    /// read from storage).
    pub fn sanitized(self) -> Opponent {
        Opponent {
            level: self.level.clamp(1, Limits::MAX_LEVEL),
            ..self
        }
    }

    /// The same level and personality with another engine (`"random"`,
    /// `"alphabeta"` or `"mcts"`); `None` for an unknown name. Switching
    /// from the random mover picks the balanced personality.
    pub fn with_engine_name(self, name: &str) -> Option<Opponent> {
        let p = self.engine.personality().unwrap_or(&personality::BALANCED);
        let engine = match name {
            "random" => EngineSpec::Random,
            "alphabeta" => EngineSpec::AlphaBeta(p),
            "mcts" => EngineSpec::Mcts(p),
            _ => return None,
        };
        Some(Opponent { engine, ..self })
    }

    /// The same engine with personality `p` (no change for the random
    /// mover, which has none).
    pub fn with_personality(self, p: &'static Personality) -> Opponent {
        let engine = match self.engine {
            EngineSpec::AlphaBeta(_) => EngineSpec::AlphaBeta(p),
            EngineSpec::Mcts(_) => EngineSpec::Mcts(p),
            other => other,
        };
        Opponent { engine, ..self }
    }
}

/// Who plays one side of a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Player {
    /// The person at the board.
    Human,
    /// An engine.
    Engine(Opponent),
}

impl Player {
    /// The PGN player name: `"Human"` or the engine's
    /// [label](Opponent::label).
    pub fn label(&self) -> String {
        match self {
            Player::Human => "Human".to_owned(),
            Player::Engine(o) => o.label(),
        }
    }

    /// Parses a [label](Self::label) back (as in a PGN `White`/`Black`
    /// tag the app wrote); `None` if it is not one.
    pub fn from_label(label: &str) -> Option<Player> {
        if label == "Human" {
            Some(Player::Human)
        } else {
            Opponent::from_label(label).map(Player::Engine)
        }
    }
}

/// The engine and level of the post-game analysis pass.
pub const ANALYSIS_ENGINE: Opponent = Opponent {
    engine: EngineSpec::ALPHABETA,
    level: 5,
};

/// True if `thought` carries a search score: the random mover reports
/// depth 0 and no mate, which is no evaluation at all.
pub fn has_score(thought: &Thought) -> bool {
    thought.depth > 0 || thought.mate_in.is_some()
}

/// Which positions the analysis pass has to think about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisScope {
    /// The post-game review of a Play game: every position a move was
    /// played from, so that both sides are judged by the same engine.
    AllPositions,
    /// Watch mode: only positions whose engine gave no score (the random
    /// mover), so that the graph and the marks have no holes.
    Unscored,
}

/// Plies after which a Watch-mode game is adjudicated a draw (the arena's
/// default `--max-plies`).
pub const WATCH_MAX_PLIES: usize = 400;

/// Whose turn it is, or how the game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The human is to move.
    HumanToMove,
    /// An engine is to move (a search is, or should be, running).
    AiToMove,
    /// The game is over.
    Over(Outcome),
    /// The game reached the ply limit ([`WATCH_MAX_PLIES`]) and was
    /// adjudicated a draw.
    Adjudicated,
}

impl Status {
    /// True once the game has ended (by the rules or by adjudication).
    pub fn is_over(self) -> bool {
        matches!(self, Status::Over(_) | Status::Adjudicated)
    }
}

/// Where the thinking stored for a ply comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThoughtSource {
    /// The engine that played the move from that position.
    Played,
    /// The post-game analysis pass (for positions where the human moved).
    Analysis,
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

/// The state of one game: human against engine, or engine against engine.
#[derive(Clone, Debug)]
pub struct GameState {
    game: Game,
    /// White's and Black's player (indexed by [`Color::index`]).
    players: [Player; 2],
    seed: u64,
    /// Plies after which the game is adjudicated a draw (Watch mode).
    max_plies: Option<usize>,
    /// The engines' final thought for each ply they played, `None` for the
    /// human's plies; always `game.ply_count()` long. Entry `i` chose the
    /// move played from ply `i`.
    thoughts: Vec<Option<Thought>>,
    /// The moves in SAN, one per ply (kept in step with `game`, so the
    /// move list does not replay the game on every change).
    sans: Vec<String>,
    /// The analysis pass's thoughts, indexed by ply (the position after
    /// that many plies).
    analysis: Vec<Option<Thought>>,
    selected: Option<Square>,
    promotion: Option<PendingPromotion>,
    /// `Some(ply)` while the user looks at an earlier position (the
    /// position after `ply` plies); `None` shows the live position.
    view_ply: Option<usize>,
    error: Option<String>,
}

impl GameState {
    /// A new Play-mode game from the starting position: the human plays
    /// `human`, the engine `opponent` the other side. `seed` seeds engines
    /// that use randomness and stays fixed for the game.
    pub fn new(human: Color, opponent: Opponent, seed: u64) -> GameState {
        let mut players = [Player::Engine(opponent); 2];
        players[human.index()] = Player::Human;
        GameState::with_players(players, None, seed)
    }

    /// A new Watch-mode game: engine `white` against engine `black`,
    /// adjudicated a draw after [`WATCH_MAX_PLIES`].
    pub fn watch(white: Opponent, black: Opponent, seed: u64) -> GameState {
        let players = [Player::Engine(white), Player::Engine(black)];
        GameState::with_players(players, Some(WATCH_MAX_PLIES), seed)
    }

    /// A game between `players` (one human and one engine, or two
    /// engines); a game with two engines is adjudicated after
    /// [`WATCH_MAX_PLIES`]. `None` if both are human.
    pub fn for_players(players: [Player; 2], seed: u64) -> Option<GameState> {
        match players {
            [Player::Human, Player::Human] => None,
            [Player::Engine(w), Player::Engine(b)] => Some(GameState::watch(w, b, seed)),
            _ => Some(GameState::with_players(players, None, seed)),
        }
    }

    /// The same players with `game` instead (a start position from a link,
    /// or a game being resumed or replayed): the moves get their SAN and
    /// no thinking; PGN comments stay in the game record (and are exported
    /// again). The board shows the last position.
    pub fn with_game(mut self, game: Game) -> GameState {
        // One forward pass (`position_at` replays from the start each time).
        let mut pos = *game.start_position();
        self.sans = game
            .moves()
            .iter()
            .map(|m| {
                let text = san::to_san(&pos, m.mv);
                pos.make_move(m.mv);
                text
            })
            .collect();
        self.thoughts = vec![None; game.ply_count()];
        self.game = game;
        self.analysis.clear();
        self.selected = None;
        self.promotion = None;
        self.view_ply = None;
        self.error = None;
        self
    }

    /// White's and Black's player.
    pub fn players(&self) -> [Player; 2] {
        self.players
    }

    /// The seed engines that use randomness get in this game.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    fn with_players(players: [Player; 2], max_plies: Option<usize>, seed: u64) -> GameState {
        GameState {
            game: Game::new(),
            players,
            seed,
            max_plies,
            thoughts: Vec::new(),
            sans: Vec::new(),
            analysis: Vec::new(),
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

    /// The human's color (`None` in an engine-vs-engine game).
    pub fn human(&self) -> Option<Color> {
        Color::ALL
            .into_iter()
            .find(|&c| self.player(c) == Player::Human)
    }

    /// Who plays `color`.
    pub fn player(&self, color: Color) -> Player {
        self.players[color.index()]
    }

    /// The engine playing `color`, if an engine plays it.
    pub fn engine(&self, color: Color) -> Option<Opponent> {
        match self.player(color) {
            Player::Engine(o) => Some(o),
            Player::Human => None,
        }
    }

    /// True for an engine-vs-engine (Watch mode) game.
    pub fn is_watch(&self) -> bool {
        self.human().is_none()
    }

    /// The engines' final thought for each ply (`None` for the human's
    /// moves).
    #[cfg(test)]
    pub fn thoughts(&self) -> &[Option<Thought>] {
        &self.thoughts
    }

    /// The thinking for the move from ply `ply` (see the
    /// [module docs](self)), as the thinking panel and the arrows show it:
    /// the engine's thought if an engine played that move (unless it has
    /// no score and there is analysis), else the analysis of that
    /// position, if any.
    pub fn thought_at(&self, ply: usize) -> Option<(&Thought, ThoughtSource)> {
        let played = self.thoughts.get(ply).and_then(Option::as_ref);
        let analysis = self.analysis_at(ply);
        match (played, analysis) {
            (Some(t), Some(_)) if has_score(t) => Some((t, ThoughtSource::Played)),
            (_, Some(a)) => Some((a, ThoughtSource::Analysis)),
            (Some(t), None) => Some((t, ThoughtSource::Played)),
            (None, None) => None,
        }
    }

    /// The analysis pass's thought for ply `ply`, if any.
    pub fn analysis_at(&self, ply: usize) -> Option<&Thought> {
        self.analysis.get(ply).and_then(Option::as_ref)
    }

    /// The thought the eval graph and the mistake marks use for ply `ply`:
    /// the analysis if there is one (a review analyses every position with
    /// one engine and depth), else the engine's own thought.
    pub fn eval_thought_at(&self, ply: usize) -> Option<&Thought> {
        self.analysis_at(ply)
            .or_else(|| self.thoughts.get(ply).and_then(Option::as_ref))
    }

    /// The color that played ply `i` (0-based), i.e. the side to move at
    /// ply `i`.
    pub fn mover(&self, i: usize) -> Color {
        let first = self.game.start_position().side_to_move();
        if i.is_multiple_of(2) { first } else { !first }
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
            None if self
                .max_plies
                .is_some_and(|max| self.game.ply_count() >= max) =>
            {
                Status::Adjudicated
            }
            None if self.player(self.game.position().side_to_move()) == Player::Human => {
                Status::HumanToMove
            }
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
    pub fn san_moves(&self) -> &[String] {
        &self.sans
    }

    /// Plays `mv` in the game, keeping the SAN list in step.
    fn push(&mut self, mv: Move) -> Result<(), GameError> {
        let before = *self.game.position();
        self.game.push(mv)?;
        self.sans.push(san::to_san(&before, mv));
        Ok(())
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
            Some(p) if self.can_move() && self.player(p.color) == Player::Human => {
                pos.legal_targets(from)
            }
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
        match self.push(m) {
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

    /// The worker request for the engine's move in the live position
    /// (`None` if a human is to move).
    pub fn think_request(&self, id: u32) -> Option<ThinkRequest> {
        let engine = self.engine(self.game.position().side_to_move())?;
        self.think_request_at(self.game.ply_count(), id, engine)
    }

    /// A worker request for `engine` to think about ply `ply` (the
    /// position after that many plies), with the game's earlier positions
    /// as repetition history. `None` if `ply` is past the end.
    pub fn think_request_at(&self, ply: usize, id: u32, engine: Opponent) -> Option<ThinkRequest> {
        let pos = self.game.position_at(ply)?;
        let keys = self.game.hash_history();
        Some(ThinkRequest {
            id,
            fen: pos.to_fen(),
            history: keys.get(..ply)?.to_vec(),
            engine: engine.engine,
            limits: Limits::for_level(engine.level),
            seed: self.seed,
        })
    }

    /// Plays the engine's chosen move and keeps its thought for this ply.
    /// Fails (changing nothing) if it is not the AI's turn or the move is
    /// not legal.
    pub fn apply_ai_move(&mut self, thought: Thought) -> Result<(), String> {
        if self.status() != Status::AiToMove {
            return Err("the engine answered when it was not its turn".to_owned());
        }
        if thought.best_move.is_null() {
            return Err("the engine returned no move".to_owned());
        }
        self.push(thought.best_move)
            .map_err(|e| format!("the engine played an invalid move: {e}"))?;
        self.thoughts.push(Some(thought));
        // A move arriving while the user browses history keeps their view;
        // the selection can only belong to the previous position.
        self.selected = None;
        Ok(())
    }

    // ----- post-game analysis --------------------------------------------

    /// The plies (positions) the analysis pass still has to think about,
    /// in game order: the positions a move was played from that `scope`
    /// covers and that have no analysis yet. The final position is not
    /// analysed: a review starts when the game is over, and its value
    /// follows from the outcome (see [`crate::review::eval_series`]).
    pub fn analysis_targets(&self, scope: AnalysisScope) -> Vec<usize> {
        (0..self.game.ply_count())
            .filter(|&ply| self.analysis_at(ply).is_none())
            .filter(|&ply| match scope {
                AnalysisScope::AllPositions => true,
                AnalysisScope::Unscored => self
                    .thoughts
                    .get(ply)
                    .and_then(Option::as_ref)
                    .is_none_or(|t| !has_score(t)),
            })
            .collect()
    }

    /// Stores the analysis pass's thought for ply `ply` (ignored past the
    /// end of the game).
    pub fn set_analysis(&mut self, ply: usize, thought: Thought) {
        if ply > self.game.ply_count() {
            return;
        }
        if self.analysis.len() <= ply {
            self.analysis.resize(ply + 1, None);
        }
        self.analysis[ply] = Some(thought);
    }

    /// True if [`undo`](Self::undo) would take something back: the human
    /// has played at least one move.
    pub fn can_undo(&self) -> bool {
        let human = self.human();
        (0..self.game.ply_count()).any(|i| Some(self.mover(i)) == human)
    }

    /// Takes back the AI's reply (if any) and the human's last move, so it
    /// is the human's turn again. Returns false if there was nothing to
    /// undo. Clears any error, selection or history view.
    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        let human = self.human();
        while let Some(last) = self.game.ply_count().checked_sub(1) {
            let human_move = Some(self.mover(last)) == human;
            self.game.pop();
            self.thoughts.truncate(self.game.ply_count());
            self.sans.truncate(self.game.ply_count());
            if human_move {
                break;
            }
        }
        // The game is no longer over, so its review is gone too.
        self.analysis.clear();
        self.selected = None;
        self.promotion = None;
        self.view_ply = None;
        self.error = None;
        true
    }

    // ----- export --------------------------------------------------------

    /// The game as PGN. `date` is the PGN date (`"YYYY.MM.DD"`). Moves an
    /// engine played carry its thought as a comment (`{+0.35/8 0.21s;
    /// summary}`, the arena's format); post-game analysis is not exported.
    /// An adjudicated game is a draw with `Termination "adjudication"`, as
    /// in the arena.
    pub fn pgn(&self, date: &str) -> String {
        self.pgn_with(date, true)
    }

    /// [`pgn`](Self::pgn), with or without the comments (share links leave
    /// them out to stay short).
    pub fn pgn_with(&self, date: &str, comments: bool) -> String {
        let mut game = self.game.clone();
        let adjudicated = self.status() == Status::Adjudicated;
        let result = if adjudicated {
            GameResult::Draw.as_pgn()
        } else {
            game.result_token()
        };
        let event = if self.is_watch() {
            "Engine game"
        } else {
            "Casual game"
        };
        let tags = [
            ("Event", event.to_owned()),
            ("Site", "Explainable Chess".to_owned()),
            ("Date", date.to_owned()),
            ("Round", "-".to_owned()),
            ("White", self.player(Color::White).label()),
            ("Black", self.player(Color::Black).label()),
            ("Result", result.to_owned()),
        ];
        for (name, value) in tags {
            // Tag names above are valid, so this cannot fail.
            let _ = game.set_tag(name, &value);
        }
        if adjudicated {
            let _ = game.set_tag("Termination", "adjudication");
        }
        for (ply, thought) in self.thoughts.iter().enumerate() {
            // `ply` is a played ply (thoughts has one entry per ply).
            if !comments {
                let _ = game.set_comment(ply, None);
            } else if let Some(t) = thought {
                let comment = t.pgn_comment(Duration::from_millis(t.time_ms));
                let _ = game.set_comment(ply, Some(comment));
            }
        }
        if !comments {
            game.set_game_comment(None);
        }
        game.to_pgn()
    }
}

/// A headline and an explanation for the game-over banner, from the
/// human's point of view (or neutral when two engines play).
pub fn outcome_text(outcome: Outcome, human: Option<Color>) -> (String, String) {
    let headline = match (outcome.result, human) {
        (GameResult::Draw, _) => "Draw".to_owned(),
        (r, Some(h)) if r == GameResult::win_for(h) => "You win".to_owned(),
        (_, Some(_)) => "You lose".to_owned(),
        (GameResult::WhiteWins, None) => "White wins".to_owned(),
        (GameResult::BlackWins, None) => "Black wins".to_owned(),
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
            engine: EngineSpec::ALPHABETA,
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
    fn labels_parse_back() {
        let agg = Opponent {
            engine: EngineSpec::Mcts(&personality::AGGRESSIVE),
            level: 7,
        };
        let random = Opponent {
            engine: EngineSpec::Random,
            level: 1,
        };
        for p in [
            Player::Human,
            Player::Engine(ab(5)),
            Player::Engine(agg),
            Player::Engine(random),
        ] {
            assert_eq!(Player::from_label(&p.label()), Some(p), "{}", p.label());
        }
        assert_eq!(agg.label(), "mcts:aggressive (level 7)");
        for bad in [
            "Carlsen",
            "alphabeta",
            "alphabeta (level 11)",
            "alphabeta (level x)",
            "random (level 3)",
            "stockfish (level 3)",
            "",
        ] {
            assert_eq!(Player::from_label(bad), None, "{bad}");
        }
    }

    #[test]
    fn engine_and_personality_changes() {
        let o = ab(4).with_personality(&personality::POSITIONAL);
        assert_eq!(o.engine, EngineSpec::AlphaBeta(&personality::POSITIONAL));
        let m = o.with_engine_name("mcts").unwrap();
        assert_eq!(m.engine, EngineSpec::Mcts(&personality::POSITIONAL));
        assert_eq!(m.level, 4);
        let r = m.with_engine_name("random").unwrap();
        assert_eq!(r.engine, EngineSpec::Random);
        assert_eq!(r.with_personality(&personality::AGGRESSIVE), r);
        assert_eq!(
            r.with_engine_name("alphabeta").unwrap().engine,
            EngineSpec::ALPHABETA
        );
        assert_eq!(r.with_engine_name("stockfish"), None);
        let wild = Opponent { level: 0, ..ab(1) };
        assert_eq!(wild.sanitized().level, 1);
        assert_eq!(Opponent { level: 50, ..ab(1) }.sanitized().level, 10);
    }

    #[test]
    fn games_from_a_position_or_a_record() {
        assert!(GameState::for_players([Player::Human; 2], 1).is_none());
        let w = GameState::for_players([Player::Engine(ab(1)), Player::Engine(ab(2))], 1).unwrap();
        assert!(w.is_watch());
        let mut g = Game::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 0 1").unwrap();
        g.push_san("Kd7").unwrap();
        g.push_san("e4").unwrap();
        let s = GameState::for_players([Player::Engine(ab(3)), Player::Human], 1)
            .unwrap()
            .with_game(g);
        assert_eq!(s.san_moves(), ["Kd7", "e4"]);
        assert_eq!(s.thoughts(), &[None, None]);
        assert_eq!(s.mover(0), Color::Black);
        assert_eq!(s.status(), Status::HumanToMove, "Black (the human) to move");
        assert!(s.can_undo());
        let pgn = s.pgn("2026.12.07");
        assert!(pgn.contains("[SetUp \"1\"]"), "{pgn}");
        assert!(pgn.contains("1... Kd7 2. e4"), "{pgn}");
    }

    #[test]
    fn pgn_without_comments() {
        let mut s = GameState::new(Color::White, ab(5), 1);
        s.try_move(sq("e2"), sq("e4"));
        let t = thought(&s, "e7e5", "Equal");
        s.apply_ai_move(t).unwrap();
        assert!(s.pgn_with("2026.12.07", true).contains("Equal"));
        let bare = s.pgn_with("2026.12.07", false);
        assert!(!bare.contains('{'), "{bare}");
        assert!(bare.contains("1. e4 e5 *"), "{bare}");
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
        s.undo();
        assert!(s.san_moves().is_empty(), "undo keeps the SAN list in step");
        assert_eq!(s.choose_promotion(PieceKind::Queen), Action::None);
    }

    #[test]
    fn ai_request_and_reply() {
        let mut s = GameState::new(Color::Black, ab(4), 99);
        assert!(s.needs_ai_move());
        assert!(!s.can_undo());
        let req = s.think_request(7).unwrap();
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
        let req = s.think_request(8).unwrap();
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

    #[test]
    fn watch_game_has_two_engines_and_a_ply_cap() {
        let mut s = GameState::watch(ab(2), ab(3), 5);
        assert!(s.is_watch());
        assert_eq!(s.human(), None);
        assert_eq!(s.engine(Color::White), Some(ab(2)));
        assert_eq!(s.engine(Color::Black), Some(ab(3)));
        assert_eq!(s.status(), Status::AiToMove);
        assert!(!s.can_undo());
        assert_eq!(s.press(sq("e2")), Action::None, "nobody to move by hand");
        let req = s.think_request(1).unwrap();
        assert_eq!(req.limits, Limits::for_level(2));
        let t = thought(&s, "e2e4", "");
        s.apply_ai_move(t).unwrap();
        // Black's engine now.
        assert_eq!(s.think_request(2).unwrap().limits, Limits::for_level(3));
        // Reaching the cap (lowered here) adjudicates a draw.
        s.max_plies = Some(1);
        assert_eq!(s.status(), Status::Adjudicated);
        assert!(s.status().is_over());
        assert!(!s.needs_ai_move());
        let pgn = s.pgn("2026.12.07");
        assert!(pgn.contains("[White \"alphabeta (level 2)\"]"), "{pgn}");
        assert!(pgn.contains("[Black \"alphabeta (level 3)\"]"), "{pgn}");
        assert!(pgn.contains("[Result \"1/2-1/2\"]"), "{pgn}");
        assert!(pgn.contains("[Termination \"adjudication\"]"), "{pgn}");
        assert!(pgn.contains("1. e4 {+0.35/8 0.21s} 1/2-1/2"), "{pgn}");
        assert_eq!(WATCH_MAX_PLIES, 400);
        let (headline, _) = outcome_text(
            Outcome {
                result: GameResult::BlackWins,
                reason: OutcomeReason::Checkmate,
            },
            None,
        );
        assert_eq!(headline, "Black wins");
    }

    #[test]
    fn thought_at_is_the_thinking_for_the_move_from_that_ply() {
        let mut s = GameState::new(Color::White, ab(2), 1);
        s.try_move(sq("e2"), sq("e4"));
        let t = thought(&s, "e7e5", "reply");
        s.apply_ai_move(t.clone()).unwrap();
        s.try_move(sq("g1"), sq("f3"));
        // Ply 1 (after 1. e4) holds the thought that chose 1... e5.
        assert_eq!(s.thought_at(1), Some((&t, ThoughtSource::Played)));
        assert_eq!(s.thought_at(0), None, "the human's move has no thought");
        assert_eq!(s.thought_at(3), None);
        assert_eq!(s.analysis_targets(AnalysisScope::Unscored), vec![0, 2]);
        assert_eq!(
            s.analysis_targets(AnalysisScope::AllPositions),
            vec![0, 1, 2]
        );
        let a = thought(&s, "b8c6", "analysis");
        s.set_analysis(2, a.clone());
        s.set_analysis(99, a.clone());
        assert_eq!(s.thought_at(2), Some((&a, ThoughtSource::Analysis)));
        assert_eq!(s.analysis_targets(AnalysisScope::Unscored), vec![0]);
        // An engine's own thought wins over analysis of the same ply.
        s.set_analysis(1, a.clone());
        assert_eq!(
            s.thought_at(1).map(|(_, src)| src),
            Some(ThoughtSource::Played)
        );
        // ... but the eval graph and the marks use the analysis.
        assert_eq!(s.eval_thought_at(1), Some(&a));
        assert_eq!(s.eval_thought_at(0), None);
        // Analysis is not exported to PGN.
        assert!(!s.pgn("2026.12.07").contains("analysis"));
        // Undo drops the review.
        s.undo();
        assert_eq!(s.thought_at(2), None);
        assert_eq!(s.mover(0), Color::White);
        assert_eq!(s.mover(1), Color::Black);
    }

    #[test]
    fn think_request_at_any_ply() {
        let mut s = GameState::new(Color::White, ab(2), 9);
        s.try_move(sq("e2"), sq("e4"));
        let req = s.think_request_at(0, 3, ANALYSIS_ENGINE).unwrap();
        assert_eq!(req.fen, chess_core::STARTPOS_FEN);
        assert!(req.history.is_empty());
        assert_eq!(req.limits, Limits::for_level(5));
        let req = s.think_request_at(1, 4, ANALYSIS_ENGINE).unwrap();
        assert_eq!(req.history, s.game().hash_history()[..1]);
        assert!(s.think_request_at(2, 5, ANALYSIS_ENGINE).is_none());
        // Human to move: no engine request for the live position.
        let mut h = GameState::new(Color::White, ab(2), 9);
        assert!(h.think_request(1).is_none());
        h.try_move(sq("d2"), sq("d4"));
        assert!(h.think_request(1).is_some());
    }
}
