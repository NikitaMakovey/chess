//! The app shell: state shared through context ([`AppCtx`]), the engine
//! drivers for Play mode, Watch mode and the post-game analysis pass, and
//! the components around the board (top bar, status banner, move list,
//! controls).
//!
//! On load the app reads the page URL (see [`crate::share`]); if it names
//! a game, position or settings, they win, and the URL is then cleared
//! from the address bar so that a reload resumes the game as played since.
//! Otherwise it restores the settings and the unfinished game from
//! `localStorage` (see [`crate::storage`]). A `hashchange` (a link pasted
//! into the address bar of the open app) is read the same way.

use core::time::Duration;

use chess_core::{Color, Game};
use engine::{EngineSpec, Limits, Thought, personality};
use leptos::ev;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use worker::{FromWorker, ThinkRequest};

use crate::board::{Board, PromotionPicker};
use crate::browser;
use crate::engine_client::EngineClient;
use crate::graph::EvalGraph;
use crate::model::{
    ANALYSIS_ENGINE, Action, AnalysisScope, ColorChoice, GameState, Opponent, Player, Status,
    WATCH_MAX_PLIES, outcome_text,
};
use crate::panel::ThinkingPanel;
use crate::review::{self, EvalPoint, Judgement};
use crate::share::{self, Start};
use crate::storage::{self, SavedGame, SavedSettings};
use crate::thinking::{self, ShownThought};
use crate::watch::{Phase, Speed, WatchControl};

/// The two screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Human against an engine.
    Play,
    /// Engine against engine, with the thinking panel.
    Watch,
}

/// Settings chosen in the top bar; they apply from the next new game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Play mode: the human's side.
    pub color: ColorChoice,
    /// Play mode: the opponent engine and level.
    pub opponent: Opponent,
    /// Watch mode: White's engine and level.
    pub white: Opponent,
    /// Watch mode: Black's engine and level.
    pub black: Opponent,
}

/// Progress of the analysis pass (the post-game review, or Watch mode's
/// positions without an engine score).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnalysisProgress {
    /// Positions analysed so far.
    pub done: usize,
    /// Positions to analyse in all (so far, in Watch mode).
    pub total: usize,
    /// True while positions remain.
    pub running: bool,
    /// Why the pass stopped early (the worker failed); it resumes only
    /// when the user retries.
    pub failed: Option<String>,
}

/// Index of the analysis worker in [`AppCtx`]'s clients (White's and
/// Black's engines use [`Color::index`]).
const ANALYSIS_CLIENT: usize = 2;

/// The app's shared state and actions, provided as context.
#[derive(Clone, Copy)]
pub struct AppCtx {
    /// Play or Watch.
    pub mode: RwSignal<Mode>,
    /// The game being played or watched.
    pub state: RwSignal<GameState>,
    /// The searching engine's latest thought (one per completed depth),
    /// cleared when its move is played. Kept apart from `state` so that
    /// streamed updates only re-render the thinking panel and arrows.
    pub live_thought: RwSignal<Option<Thought>>,
    /// The thinking for the shown ply (see [`thinking::shown_thought`]).
    pub shown: Memo<Option<ShownThought>>,
    /// The ply the board shows ([`GameState::shown_ply`]).
    pub shown_ply: Memo<usize>,
    /// The moves in SAN.
    pub sans: Memo<Vec<String>>,
    /// The eval of every ply ([`review::eval_series`]); empty outside the
    /// analysis view.
    pub series: Memo<Vec<Option<EvalPoint>>>,
    /// One review mark per move ([`review::judgements`]).
    pub judgements: Memo<Vec<Option<Judgement>>>,
    /// True when the thinking panel, arrows and eval graph are shown:
    /// always in Watch mode, in Play mode only while reviewing.
    pub analysis_view: Memo<bool>,
    /// Board seen from Black's side.
    pub flipped: RwSignal<bool>,
    /// Top-bar settings for the next game.
    pub settings: RwSignal<Settings>,
    /// The settings the current game was started with.
    pub game_settings: RwSignal<Settings>,
    /// Watch mode's play/pause, step and speed.
    pub watch: RwSignal<WatchControl>,
    /// Play mode: the finished game is being reviewed.
    pub reviewing: RwSignal<bool>,
    /// The post-game analysis pass.
    pub analysis: RwSignal<AnalysisProgress>,
    /// What was wrong with the page URL (bad FEN, PGN or settings), shown
    /// until dismissed.
    pub url_error: RwSignal<Option<String>>,
    /// A short confirmation ("Link copied"), shown for a moment.
    pub toast: RwSignal<Option<String>>,
    /// Counts toasts, so an older toast's timer does not hide a newer one.
    toast_id: StoredValue<u32>,
    /// A share link the clipboard refused, shown for copying by hand.
    pub link_fallback: RwSignal<Option<String>>,
    /// White's engine, Black's engine, and the analysis engine: each its
    /// own worker, so each keeps its own memory across the game.
    clients: StoredValue<Vec<EngineClient>, LocalStorage>,
    /// Bumped by every new game, so a move held back by Watch mode's
    /// delay is dropped if a new game started meanwhile.
    generation: StoredValue<u32>,
    /// The ply the analysis worker is thinking about.
    analysis_ply: StoredValue<Option<usize>>,
}

impl AppCtx {
    /// The context provided by [`App`].
    pub fn get() -> AppCtx {
        // `App` provides it before any child component runs.
        expect_context::<AppCtx>()
    }

    fn new() -> AppCtx {
        let ab = |level| Opponent {
            engine: EngineSpec::ALPHABETA,
            level,
        };
        let settings = Settings {
            color: ColorChoice::White,
            opponent: ab(3),
            white: ab(2),
            black: ab(3),
        };
        let human = Color::White;
        let mode = RwSignal::new(Mode::Play);
        let state = RwSignal::new(GameState::new(
            human,
            settings.opponent,
            browser::random_u64(),
        ));
        let live_thought = RwSignal::new(None::<Thought>);
        let reviewing = RwSignal::new(false);
        let analysis_view = Memo::new(move |_| mode.get() == Mode::Watch || reviewing.get());
        let watch = RwSignal::new(WatchControl::new(Speed::default()));
        let decided = Memo::new(move |_| watch.with(|w| w.phase() == Phase::Holding));
        let shown = Memo::new(move |_| {
            if !analysis_view.get() {
                return None;
            }
            let decided = decided.get();
            live_thought
                .with(|live| state.with(|s| thinking::shown_thought(s, live.as_ref(), decided)))
        });
        let shown_ply = Memo::new(move |_| state.with(GameState::shown_ply));
        let sans = Memo::new(move |_| state.with(|s| s.san_moves().to_vec()));
        let series = Memo::new(move |_| {
            if analysis_view.get() {
                state.with(review::eval_series)
            } else {
                Vec::new()
            }
        });
        let first = Memo::new(move |_| state.with(|s| s.game().start_position().side_to_move()));
        let judgements = Memo::new(move |_| series.with(|s| review::judgements(s, first.get())));
        let ctx = AppCtx {
            mode,
            state,
            live_thought,
            shown,
            shown_ply,
            sans,
            series,
            judgements,
            analysis_view,
            flipped: RwSignal::new(false),
            settings: RwSignal::new(settings),
            game_settings: RwSignal::new(settings),
            watch,
            reviewing,
            analysis: RwSignal::new(AnalysisProgress::default()),
            url_error: RwSignal::new(None),
            toast: RwSignal::new(None),
            toast_id: StoredValue::new(0),
            link_fallback: RwSignal::new(None),
            clients: StoredValue::new_local(Vec::new()),
            generation: StoredValue::new(0),
            analysis_ply: StoredValue::new(None),
        };
        let clients = vec![
            EngineClient::new(move |msg| ctx.on_engine_reply(msg)),
            EngineClient::new(move |msg| ctx.on_engine_reply(msg)),
            EngineClient::new(move |msg| ctx.on_analysis_reply(msg)),
        ];
        ctx.clients.set_value(clients);
        ctx
    }

    /// Runs `f` with client `index` (see [`ANALYSIS_CLIENT`]).
    fn with_client<R>(&self, index: usize, f: impl FnOnce(&EngineClient) -> R) -> Option<R> {
        self.clients.with_value(|c| c.get(index).map(f))
    }

    /// A reply from White's or Black's engine (only one searches at a
    /// time, so they share the handler).
    fn on_engine_reply(self, msg: FromWorker) {
        match msg {
            FromWorker::Update { thought, .. } => self.live_thought.set(Some(thought)),
            FromWorker::Done { thought, .. } => {
                if self.mode.get_untracked() == Mode::Watch {
                    // Hold the move until the speed's delay has passed.
                    let wait = self
                        .watch
                        .try_update(|w| w.search_done(browser::now_ms()))
                        .unwrap_or(0);
                    if wait == 0 {
                        self.play_engine_move(thought);
                    } else {
                        // Show the final thought (with candidates) while
                        // the move is held.
                        self.live_thought.set(Some(thought.clone()));
                        let generation = self.generation.get_value();
                        set_timeout(
                            move || {
                                if self.generation.get_value() == generation {
                                    self.play_engine_move(thought);
                                }
                            },
                            Duration::from_millis(wait),
                        );
                    }
                } else {
                    self.play_engine_move(thought);
                }
            }
            FromWorker::Error { message, .. } => {
                self.live_thought.set(None);
                self.watch.update(WatchControl::failed);
                self.state
                    .update(|s| s.set_error(format!("engine error: {message}")));
            }
            // Handled inside the worker handle; never passed on.
            FromWorker::Ready => {}
        }
    }

    /// Plays an engine's move and moves on to the next search.
    fn play_engine_move(self, thought: Thought) {
        self.live_thought.set(None);
        self.state.update(|s| {
            if let Err(e) = s.apply_ai_move(thought) {
                s.set_error(e);
            }
        });
        self.save_game();
        if self.mode.get_untracked() == Mode::Watch {
            self.watch.update(|w| w.move_played(browser::now_ms()));
            // Positions the random mover played from have no score.
            self.pump_analysis();
        }
        self.pump();
    }

    /// Follow-up for a board action: after the human's move, the AI
    /// thinks.
    pub fn after(&self, action: Action) {
        if action == Action::Moved {
            self.save_game();
            self.pump();
        }
    }

    /// Starts the next engine search if one is due: in Play mode when the
    /// AI is to move; in Watch mode when [`WatchControl::wants_search`].
    fn pump(&self) {
        let state = self.state;
        let can_move = state.with_untracked(GameState::needs_ai_move);
        if self.mode.get_untracked() == Mode::Watch
            && !self.watch.with_untracked(|w| w.wants_search(can_move))
        {
            return;
        }
        if !can_move {
            return;
        }
        let Some(request) = state.with_untracked(|s| s.think_request(0)) else {
            return;
        };
        let side = state.with_untracked(|s| s.game().position().side_to_move());
        if self
            .with_client(side.index(), EngineClient::is_busy)
            .unwrap_or(true)
        {
            return;
        }
        // Before `think`: a worker that fails to start reports the error
        // (and `WatchControl::failed`) synchronously.
        self.watch.update(WatchControl::search_started);
        self.with_client(side.index(), |c| {
            c.think(move |id| ThinkRequest { id, ..request });
        });
    }

    /// Starts a new game of the current mode with the current settings.
    pub fn new_game(&self) {
        self.start_game(None, None);
    }

    /// Starts a game of the current mode with the current settings: from
    /// the standard position, or `start` (a position, or a game to go on
    /// with, shown at its last position). In Play mode `human` overrides
    /// the color setting. A Watch game that already has moves starts
    /// paused, so it can be replayed first.
    fn start_game(&self, start: Option<Game>, human: Option<Color>) {
        let settings = self.settings.get_untracked();
        let state = match self.mode.get_untracked() {
            Mode::Play => {
                let human = human.unwrap_or_else(|| settings.color.resolve(browser::coin()));
                self.flipped.set(human == Color::Black);
                GameState::new(human, settings.opponent, browser::random_u64())
            }
            Mode::Watch => {
                self.flipped.set(false);
                GameState::watch(settings.white, settings.black, browser::random_u64())
            }
        };
        let state = match start {
            Some(game) => state.with_game(game),
            None => state,
        };
        self.load_state(state, settings);
    }

    /// Makes `state` the current game (new, linked or restored), played
    /// with `settings`, and starts the engines as due.
    fn load_state(&self, state: GameState, settings: Settings) {
        self.generation.update_value(|g| *g = g.wrapping_add(1));
        self.clients
            .with_value(|cs| cs.iter().for_each(EngineClient::new_game));
        self.game_settings.set(settings);
        self.live_thought.set(None);
        self.reviewing.set(false);
        self.analysis.set(AnalysisProgress::default());
        self.analysis_ply.set_value(None);
        let fresh = state.game().ply_count() == 0;
        self.mode.set(if state.is_watch() {
            Mode::Watch
        } else {
            Mode::Play
        });
        self.state.set(state);
        if self.mode.get_untracked() == Mode::Watch {
            self.watch.update(|w| {
                w.reset();
                if fresh {
                    w.play();
                } else {
                    w.pause();
                }
            });
            self.pump_analysis();
        }
        self.save_game();
        self.pump();
    }

    // ----- links and storage ---------------------------------------------

    /// Saves the game (or forgets it once it is over).
    fn save_game(&self) {
        let (y, m, d) = browser::today();
        let saved = self
            .state
            .with_untracked(|s| SavedGame::of(s, &format!("{y:04}.{m:02}.{d:02}")));
        match saved {
            Some(g) => browser::save(storage::GAME_KEY, &g.to_json()),
            None => browser::forget(storage::GAME_KEY),
        }
    }

    /// On load: the saved settings, then the page URL if it says anything,
    /// else the saved unfinished game, else a new game.
    fn restore(&self) {
        if let Some(saved) = browser::load(storage::SETTINGS_KEY)
            .as_deref()
            .and_then(SavedSettings::from_json)
        {
            self.mode.set(saved.mode);
            self.settings.set(saved.settings);
            self.watch.update(|w| w.set_speed(saved.speed));
            self.flipped.set(saved.flipped);
        }
        if self.open_url() {
            return;
        }
        let flipped = self.flipped.get_untracked();
        match browser::load(storage::GAME_KEY)
            .as_deref()
            .and_then(SavedGame::restore)
        {
            Some(state) => {
                let mut settings = self.settings.get_untracked();
                match state.players() {
                    [Player::Engine(w), Player::Engine(b)] => {
                        settings.white = w;
                        settings.black = b;
                    }
                    [Player::Human, Player::Engine(o)] | [Player::Engine(o), Player::Human] => {
                        settings.opponent = o;
                    }
                    [Player::Human, Player::Human] => {}
                }
                self.load_state(state, settings);
                self.flipped.set(flipped);
            }
            None => self.new_game(),
        }
    }

    /// Reads the page URL: settings in the query, a position or a game in
    /// the fragment (see [`crate::share`]). Returns false if it names no
    /// known parameter and no valid fragment (e.g. only `?fbclid=`), so the
    /// saved game is kept. Errors are shown in a banner (the parts that
    /// parsed still apply), and the URL is cleared once read.
    pub fn open_url(&self) -> bool {
        let (search, hash) = browser::url_parts();
        let search = search.trim_start_matches('?');
        let hash = hash.trim_start_matches('#');
        if search.is_empty() && hash.is_empty() {
            return false;
        }
        browser::clear_url();
        let (query, mut errors) = share::parse_query(search);
        let start = share::parse_fragment(hash).unwrap_or_else(|e| {
            errors.push(e);
            None
        });
        self.url_error
            .set((!errors.is_empty()).then(|| errors.join("; ")));
        if query.is_empty() && start.is_none() {
            return false;
        }
        let (mode, settings) = (self.mode.get_untracked(), self.settings.get_untracked());
        let launch = share::launch(mode, settings, &query, start.clone()).or_else(|e| {
            errors.push(e);
            share::launch(mode, settings, &share::Query::default(), start)
        });
        self.url_error
            .set((!errors.is_empty()).then(|| errors.join("; ")));
        match launch {
            Ok(l) => {
                self.mode.set(l.mode);
                self.settings.set(l.settings);
                self.start_game(l.start.map(Start::into_game), l.human);
            }
            Err(_) => self.new_game(),
        }
        true
    }

    /// Saves the settings whenever they change.
    fn save_settings_on_change(&self) {
        let ctx = *self;
        let speed = Memo::new(move |_| ctx.watch.with(WatchControl::speed));
        Effect::new(move |_| {
            let saved = SavedSettings {
                mode: ctx.mode.get(),
                settings: ctx.settings.get(),
                speed: speed.get(),
                flipped: ctx.flipped.get(),
            };
            browser::save(storage::SETTINGS_KEY, &saved.to_json());
        });
    }

    /// Copies a link to the current game (players in the query, the game
    /// as compressed PGN in the fragment) and confirms with a toast; if
    /// the clipboard refuses, shows the link instead.
    pub fn copy_link(&self) {
        let (y, m, d) = browser::today();
        let link = self.state.with_untracked(|s| {
            let pgn = s.pgn_with(&format!("{y:04}.{m:02}.{d:02}"), false);
            share::share_link(&browser::page_base(), s.players(), s.game(), &pgn)
        });
        let ctx = *self;
        leptos::task::spawn_local(async move {
            match browser::copy_text(&link).await {
                Ok(()) => {
                    ctx.link_fallback.set(None);
                    ctx.show_toast("Link copied");
                }
                Err(e) => {
                    leptos::logging::warn!("clipboard: {e:?}");
                    ctx.link_fallback.set(Some(link));
                }
            }
        });
    }

    /// Shows `text` for 2 s; a newer toast restarts the time.
    fn show_toast(&self, text: &str) {
        let id = self.toast_id.get_value().wrapping_add(1);
        self.toast_id.set_value(id);
        self.toast.set(Some(text.to_owned()));
        let (toast, toast_id) = (self.toast, self.toast_id);
        set_timeout(
            move || {
                if toast_id.get_value() == id {
                    toast.set(None);
                }
            },
            Duration::from_millis(2000),
        );
    }

    /// Switches between Play and Watch (starting a new game).
    pub fn set_mode(&self, mode: Mode) {
        if self.mode.get_untracked() != mode {
            self.mode.set(mode);
            self.new_game();
        }
    }

    /// Watch mode: play or pause.
    pub fn toggle_play(&self) {
        self.watch.update(|w| {
            if w.is_running() {
                w.pause();
            } else {
                w.play();
            }
        });
        self.pump();
    }

    /// Watch mode (paused): the side to move thinks and plays one move.
    pub fn step_once(&self) {
        self.watch.update(WatchControl::step);
        self.pump();
    }

    /// Takes back the AI's reply and the human's last move (cancelling a
    /// running search, and leaving a review).
    pub fn undo(&self) {
        self.clients
            .with_value(|cs| cs.iter().for_each(EngineClient::cancel));
        self.live_thought.set(None);
        self.reviewing.set(false);
        self.analysis.set(AnalysisProgress::default());
        self.analysis_ply.set_value(None);
        self.state.update(|s| {
            s.undo();
        });
        self.save_game();
        self.pump();
    }

    /// Play mode, game over: opens the review (thinking panel, arrows,
    /// eval graph) and analyses every position of the game with
    /// [`ANALYSIS_ENGINE`], so both sides' moves are judged alike.
    pub fn start_review(&self) {
        if self.reviewing.get_untracked() {
            return;
        }
        self.analysis.set(AnalysisProgress::default());
        self.reviewing.set(true);
        self.pump_analysis();
    }

    /// After a failure: resumes the analysis pass where it stopped.
    pub fn retry_analysis(&self) {
        self.analysis.update(|a| a.failed = None);
        self.pump_analysis();
    }

    /// Which positions the analysis pass covers now, if it runs at all:
    /// every position in a Play review, the unscored ones in Watch mode.
    fn analysis_scope(&self) -> Option<AnalysisScope> {
        match self.mode.get_untracked() {
            Mode::Watch => Some(AnalysisScope::Unscored),
            Mode::Play if self.reviewing.get_untracked() => Some(AnalysisScope::AllPositions),
            Mode::Play => None,
        }
    }

    /// Sends the next position the analysis pass still has to think about
    /// to the analysis worker, and updates the progress.
    fn pump_analysis(&self) {
        let Some(scope) = self.analysis_scope() else {
            return;
        };
        if self.analysis.with_untracked(|a| a.failed.is_some())
            || self
                .with_client(ANALYSIS_CLIENT, EngineClient::is_busy)
                .unwrap_or(true)
        {
            return;
        }
        let (remaining, next) = self.state.with_untracked(|s| {
            let targets = s.analysis_targets(scope);
            let next = targets
                .first()
                .and_then(|&ply| Some((ply, s.think_request_at(ply, 0, ANALYSIS_ENGINE)?)));
            (targets.len(), next)
        });
        self.analysis.update(|a| {
            a.total = a.done + remaining;
            a.running = next.is_some();
        });
        let Some((ply, request)) = next else {
            return;
        };
        self.analysis_ply.set_value(Some(ply));
        self.with_client(ANALYSIS_CLIENT, |c| {
            c.think(move |id| ThinkRequest { id, ..request });
        });
    }

    /// A reply from the analysis worker.
    fn on_analysis_reply(self, msg: FromWorker) {
        match msg {
            FromWorker::Done { thought, .. } => {
                if let Some(ply) = self.analysis_ply.try_update_value(Option::take).flatten() {
                    self.state.update(|s| s.set_analysis(ply, thought));
                    self.analysis.update(|a| a.done += 1);
                }
                self.pump_analysis();
            }
            FromWorker::Error { message, .. } => {
                leptos::logging::error!("analysis failed: {message}");
                self.analysis_ply.set_value(None);
                self.analysis.update(|a| {
                    a.running = false;
                    a.failed = Some(message);
                });
            }
            FromWorker::Update { .. } | FromWorker::Ready => {}
        }
    }

    /// Downloads the game as `explainable-chess-YYYYMMDD.pgn`.
    pub fn export_pgn(&self) {
        let (y, m, d) = browser::today();
        let text = self
            .state
            .with_untracked(|s| s.pgn(&format!("{y:04}.{m:02}.{d:02}")));
        let name = format!("explainable-chess-{y:04}{m:02}{d:02}.pgn");
        if let Err(e) = browser::download(&name, "application/x-chess-pgn", &text) {
            leptos::logging::error!("PGN download failed: {e:?}");
        }
    }
}

/// The root component.
#[component]
pub fn App() -> impl IntoView {
    let ctx = AppCtx::new();
    provide_context(ctx);
    ctx.restore();
    ctx.save_settings_on_change();
    let _ = window_event_listener(ev::hashchange, move |_| {
        ctx.open_url();
    });

    // ←/→ step through the moves (not while a form control has focus or
    // the promotion picker is open); Escape closes the promotion picker.
    let _ = window_event_listener(ev::keydown, move |ev| {
        let in_form = ev
            .target()
            .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
            .is_some_and(|el| matches!(el.tag_name().as_str(), "SELECT" | "INPUT" | "TEXTAREA"));
        if in_form || ev.alt_key() || ev.ctrl_key() || ev.meta_key() {
            return;
        }
        let promoting = ctx.state.with_untracked(|s| s.promotion().is_some());
        let delta = match ev.key().as_str() {
            "Escape" if promoting => {
                ev.prevent_default();
                ctx.state.update(GameState::cancel_promotion);
                return;
            }
            "ArrowLeft" => -1,
            "ArrowRight" => 1,
            _ => return,
        };
        if promoting {
            return;
        }
        ev.prevent_default();
        ctx.state.update(|s| s.step(delta));
    });

    let analysis_view = ctx.analysis_view;
    view! {
        <div class="app">
            <TopBar />
            <Notices />
            <main class="play" class:analysis=move || analysis_view.get()>
                <section class="board-col" aria-label="Board">
                    <div class="board-wrap">
                        <Board />
                        <PromotionPicker />
                    </div>
                </section>
                <aside class="side">
                    <StatusBanner />
                    <Show
                        when=move || analysis_view.get()
                        fallback=|| view! { <MoveList /> <Controls /> }
                    >
                        <ThinkingPanel />
                    </Show>
                </aside>
                <Show when=move || analysis_view.get()>
                    <section class="graph-row" aria-label="Evaluation graph">
                        <EvalGraph />
                    </section>
                    <section class="moves-row">
                        <MoveList />
                        <Controls />
                    </section>
                </Show>
            </main>
        </div>
    }
}

/// `<option>`s for the levels 1..=10.
fn level_options() -> impl IntoView {
    (1..=Limits::MAX_LEVEL)
        .map(|l| view! { <option value=l.to_string()>{l}</option> })
        .collect_view()
}

/// Engine, personality and level selects for one engine setting (the
/// random mover has neither personality nor levels).
#[component]
fn EnginePicker(
    /// The visible label ("Engine", "White", ...).
    label: &'static str,
    /// Reads the setting.
    get: Signal<Opponent>,
    /// Writes the setting.
    set: Callback<Opponent>,
) -> impl IntoView {
    let set_engine = move |ev: ev::Event| {
        if let Some(o) = get
            .get_untracked()
            .with_engine_name(&event_target_value(&ev))
        {
            set.run(o);
        }
    };
    let set_personality = move |ev: ev::Event| {
        if let Some(p) = personality::find(&event_target_value(&ev)) {
            set.run(get.get_untracked().with_personality(p));
        }
    };
    let is_random = move || get.get().engine == EngineSpec::Random;
    let personality_name = move || {
        get.get()
            .engine
            .personality()
            .map_or("", |p| p.name)
            .to_owned()
    };
    let set_level = move |ev: ev::Event| {
        if let Ok(level) = event_target_value(&ev).parse::<u8>() {
            set.run(Opponent {
                level: level.clamp(1, Limits::MAX_LEVEL),
                ..get.get_untracked()
            });
        }
    };
    view! {
        <span class="picker" role="group" aria-label=label>
            <span class="picker-label">{label}</span>
            <select
                aria-label=format!("{label} engine")
                prop:value=move || get.get().engine.engine_name()
                on:change=set_engine
            >
                <option value="alphabeta">"alphabeta"</option>
                <option value="mcts">"mcts"</option>
                <option value="random">"random"</option>
            </select>
            <Show when=move || !is_random()>
                <select
                    aria-label=format!("{label} personality")
                    title=move || {
                        get.get().engine.personality().map_or("", |p| p.description).to_owned()
                    }
                    prop:value=personality_name
                    on:change=set_personality
                >
                    {personality::ALL
                        .iter()
                        .map(|p| view! { <option value=p.name title=p.description>{p.name}</option> })
                        .collect_view()}
                </select>
            </Show>
            <select
                aria-label=format!("{label} level")
                title="Level"
                prop:value=move || get.get().level.to_string()
                on:change=set_level
                disabled=is_random
            >
                {level_options()}
            </select>
        </span>
    }
}

/// Title, the mode switch, the settings for the next game and Watch
/// mode's play/pause, step and speed.
#[component]
fn TopBar() -> impl IntoView {
    let ctx = AppCtx::get();
    let settings = ctx.settings;
    let mode = ctx.mode;
    let color_value = move || match settings.get().color {
        ColorChoice::White => "white",
        ColorChoice::Black => "black",
        ColorChoice::Random => "random",
    };
    let set_color = move |ev: ev::Event| {
        let color = match event_target_value(&ev).as_str() {
            "black" => ColorChoice::Black,
            "random" => ColorChoice::Random,
            _ => ColorChoice::White,
        };
        settings.update(|s| s.color = color);
    };
    // Changes wait for the next game; say so while the current mode's
    // settings differ from the current game's.
    let changed = Memo::new(move |_| {
        let (now, game) = (settings.get(), ctx.game_settings.get());
        match mode.get() {
            Mode::Play => (now.color, now.opponent) != (game.color, game.opponent),
            Mode::Watch => (now.white, now.black) != (game.white, game.black),
        }
    });
    let mode_button = move |m: Mode, label: &'static str| {
        view! {
            <button
                type="button"
                class="mode-btn"
                class:active=move || mode.get() == m
                aria-pressed=move || (mode.get() == m).to_string()
                on:click=move |_| ctx.set_mode(m)
            >
                {label}
            </button>
        }
    };

    let play_settings = move || {
        view! {
            <label>
                <span>"You play"</span>
                <select prop:value=color_value on:change=set_color>
                    <option value="white">"White"</option>
                    <option value="black">"Black"</option>
                    <option value="random">"Random"</option>
                </select>
            </label>
            <EnginePicker
                label="Engine"
                get=Signal::derive(move || settings.get().opponent)
                set=Callback::new(move |o| settings.update(|s| s.opponent = o))
            />
        }
    };
    let watch_settings = move || {
        view! {
            <EnginePicker
                label="White"
                get=Signal::derive(move || settings.get().white)
                set=Callback::new(move |o| settings.update(|s| s.white = o))
            />
            <EnginePicker
                label="Black"
                get=Signal::derive(move || settings.get().black)
                set=Callback::new(move |o| settings.update(|s| s.black = o))
            />
        }
    };

    view! {
        <header class="topbar">
            <h1 class="brand">"Explainable Chess"</h1>
            <div class="mode-switch" role="group" aria-label="Mode">
                {mode_button(Mode::Play, "Play")}
                {mode_button(Mode::Watch, "Watch")}
            </div>
            <form class="settings" on:submit=|ev| ev.prevent_default()>
                {move || match mode.get() {
                    Mode::Play => play_settings().into_any(),
                    Mode::Watch => watch_settings().into_any(),
                }}
                <Show when=move || changed.get()>
                    <span class="next-game" role="status">
                        "Applies to the next game"
                        <button type="button" class="primary" on:click=move |_| ctx.new_game()>
                            "New game"
                        </button>
                    </span>
                </Show>
                <Show when=move || mode.get() == Mode::Watch>
                    <WatchControls />
                </Show>
            </form>
        </header>
    }
}

/// Watch mode: play/pause, step one move, speed.
#[component]
fn WatchControls() -> impl IntoView {
    let ctx = AppCtx::get();
    let watch = ctx.watch;
    let running = move || watch.with(WatchControl::is_running);
    let over = move || {
        ctx.state
            .with(|s| s.status().is_over() || s.error().is_some())
    };
    let can_step = move || !running() && !over() && watch.with(|w| w.phase() == Phase::Idle);
    let set_speed = move |ev: ev::Event| {
        if let Ok(speed) = event_target_value(&ev).parse::<Speed>() {
            watch.update(|w| w.set_speed(speed));
        }
    };
    view! {
        <span class="watch-controls" role="group" aria-label="Watch controls">
            <button
                type="button"
                class="icon"
                disabled=over
                aria-label=move || if running() { "Pause" } else { "Play" }
                title=move || if running() { "Pause (after the current move)" } else { "Play" }
                on:click=move |_| ctx.toggle_play()
            >
                {move || if running() { "Pause" } else { "Play" }}
            </button>
            <button
                type="button"
                class="icon"
                disabled=move || !can_step()
                aria-label="Step one move"
                title="Step: the side to move thinks and plays one move"
                on:click=move |_| ctx.step_once()
            >
                "Step"
            </button>
            <label>
                <span>"Speed"</span>
                <select prop:value=move || watch.with(|w| w.speed().to_string()) on:change=set_speed>
                    {Speed::ALL
                        .map(|s| view! { <option value=s.as_str()>{s.label()}</option> })
                        .collect_view()}
                </select>
            </label>
        </span>
    }
}

/// Whose turn it is, a thinking indicator, errors, the analysis progress,
/// the history-view notice and the game-over banner.
#[component]
fn StatusBanner() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let side_label = move |color: Color| {
        state.with(|s| {
            let player = s.player(color).label();
            format!("{} · {player}", thinking::side_name(color))
        })
    };
    let to_move = move || state.with(|s| s.game().position().side_to_move());
    move || {
        let (status, error, live, ply, total, human) = state.with(|s| {
            (
                s.status(),
                s.error().map(str::to_owned),
                s.is_live(),
                s.shown_ply(),
                s.game().ply_count(),
                s.human(),
            )
        });
        let watch_mode = ctx.mode.get() == Mode::Watch;
        let main = if let Some(message) = error {
            view! {
                <div class="banner error" role="alert">
                    <strong>"Something went wrong"</strong>
                    <span>{message}</span>
                    <span class="hint">
                        {if watch_mode { "Start a new game." } else { "Undo or start a new game." }}
                    </span>
                </div>
            }
            .into_any()
        } else {
            match status {
                Status::Over(_) | Status::Adjudicated => {
                    let (headline, reason) = match status {
                        Status::Over(outcome) => outcome_text(outcome, human),
                        _ => (
                            "Draw".to_owned(),
                            format!("Adjudicated after {WATCH_MAX_PLIES} plies"),
                        ),
                    };
                    let can_review = !watch_mode && !ctx.reviewing.get();
                    view! {
                        <div class="banner over" role="status">
                            <strong>{headline}</strong>
                            <span>{reason}</span>
                            <div class="banner-actions">
                                {can_review.then(|| view! {
                                    <button
                                        type="button"
                                        class="primary"
                                        on:click=move |_| ctx.start_review()
                                    >
                                        "Review"
                                    </button>
                                })}
                                <button
                                    type="button"
                                    class:primary=!can_review
                                    on:click=move |_| ctx.new_game()
                                >
                                    "New game"
                                </button>
                            </div>
                        </div>
                    }
                    .into_any()
                }
                Status::AiToMove
                    if watch_mode
                        && !ctx
                            .watch
                            .with(|w| w.is_running() || w.phase() != Phase::Idle) =>
                {
                    view! {
                        <div class="banner turn" role="status" aria-live="polite">
                            <span>"Paused · "{move || side_label(to_move())}" to move"</span>
                        </div>
                    }
                    .into_any()
                }
                Status::AiToMove => {
                    let held = watch_mode && ctx.watch.with(|w| w.phase() == Phase::Holding);
                    view! {
                        <div class="banner thinking" role="status" aria-live="polite">
                            <span class="pulse" aria-hidden="true"></span>
                            <span>{move || {
                                if watch_mode {
                                    side_label(to_move())
                                } else {
                                    state.with(|s| s.engine(to_move()).map(|o| o.label()).unwrap_or_default())
                                }
                            }}{if held { " has chosen its move" } else { " is thinking…" }}</span>
                        </div>
                    }
                    .into_any()
                }
                Status::HumanToMove => {
                    let opponent = move || {
                        state.with(|s| s.engine(!to_move()).map(|o| o.label()).unwrap_or_default())
                    };
                    view! {
                        <div class="banner turn" role="status" aria-live="polite">
                            <span>"Your move ("{move || thinking::side_name(to_move())}")"</span>
                            <span class="vs">"vs "{opponent}</span>
                        </div>
                    }
                    .into_any()
                }
            }
        };
        let progress = ctx.analysis.get();
        let engine = ANALYSIS_ENGINE.label();
        let analysing = (progress.total > 0
            && (ctx.reviewing.get() || progress.running || progress.failed.is_some()))
        .then(|| {
            let pct = progress.done * 100 / progress.total.max(1);
            let (done, all) = (progress.done, progress.total);
            let text = match (&progress.failed, progress.running, watch_mode) {
                (Some(message), ..) => {
                    format!("Analysis stopped after {done} / {all} positions: {message}")
                }
                (None, true, false) => format!("Analysing the game with {engine}… {done} / {all}"),
                (None, true, true) => {
                    format!("Analysing the random mover's positions with {engine}… {done} / {all}")
                }
                (None, false, _) => format!("Analysis done: {done} positions, {engine}"),
            };
            let failed = progress.failed.is_some();
            view! {
                <div class="banner progress" class:error=failed role="status" aria-live="polite">
                    <span>{text}</span>
                    <progress max="100" value=pct.to_string()></progress>
                    {failed.then(|| view! {
                        <button type="button" on:click=move |_| ctx.retry_analysis()>
                            "Retry"
                        </button>
                    })}
                </div>
            }
        });
        let history = (!live).then(|| {
            // Chess numbering for the position after the last shown move.
            let after = ply
                .checked_sub(1)
                .and_then(|i| {
                    let pos = state.with(|s| s.game().position_at(i))?;
                    let mv = state.with(|s| s.game().moves().get(i).map(|gm| gm.mv))?;
                    Some(format!(
                        "position after {}",
                        thinking::numbered_san(&pos, mv)
                    ))
                })
                .unwrap_or_else(|| "start position".to_owned());
            view! {
                <div class="banner history">
                    <span>{format!("Viewing the {after} (ply {ply} of {total}, read-only)")}</span>
                    <button type="button" on:click=move |_| state.update(GameState::back_to_live)>
                        "Back to live"
                    </button>
                </div>
            }
        });
        view! { {main} {analysing} {history} }
    }
}

/// The page-URL error banner, the share-link fallback and the toast.
#[component]
fn Notices() -> impl IntoView {
    let ctx = AppCtx::get();
    view! {
        {move || ctx.url_error.get().map(|message| view! {
            <div class="banner error notice" role="alert">
                <strong>"Could not open the link"</strong>
                <span>{message}</span>
                <button type="button" on:click=move |_| ctx.url_error.set(None)>"Dismiss"</button>
            </div>
        })}
        {move || ctx.link_fallback.get().map(|link| view! {
            <div class="banner notice" role="status">
                <strong>"Copy this link"</strong>
                <span class="hint">"The clipboard is not available; select the link and copy it."</span>
                <input class="link-box" type="text" readonly prop:value=link aria-label="Share link" />
                <button type="button" on:click=move |_| ctx.link_fallback.set(None)>"Close"</button>
            </div>
        })}
        {move || ctx.toast.get().map(|text| view! {
            <div class="toast" role="status" aria-live="polite">{text}</div>
        })}
    }
}

/// One move in the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MoveCell {
    /// 0-based ply index of the move (it leads to ply `ply + 1`).
    ply: usize,
    san: String,
    judgement: Option<Judgement>,
}

/// SAN moves in numbered pairs with review marks. Clicking a move shows
/// the position after it in Play mode; where the thinking is shown (Watch
/// mode, review) it shows the position the move was played from, with the
/// thinking that chose it (see the [model docs](crate::model)).
#[component]
fn MoveList() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let analysis_view = ctx.analysis_view;
    let sans = ctx.sans;
    let marks = ctx.judgements;
    let shown = ctx.shown_ply;
    let first_black = Memo::new(move |_| {
        state.with(|s| s.game().start_position().side_to_move() == Color::Black)
    });
    // Move numbers continue the start position's (a FEN may start at 30).
    let first_number = Memo::new(move |_| {
        state.with(|s| usize::from(s.game().start_position().fullmove_number().max(1)))
    });
    let live = Memo::new(move |_| state.with(GameState::is_live));
    let list_ref = NodeRef::<leptos::html::Ol>::new();

    // The highlighted move: the one the panel explains (played from the
    // shown position) in the analysis view, else the one that led to the
    // shown position. A selector, so a change only re-renders the two
    // moves concerned, not every move of a long game.
    let highlighted = Selector::new(move || {
        let ply = shown.get();
        if analysis_view.get() {
            Some(ply)
        } else {
            ply.checked_sub(1)
        }
    });

    // Keep the newest move in view while playing live (only when a move is
    // added or taken back, or on returning to live, not on every click).
    Effect::new(move |_| {
        let live = live.get();
        sans.track();
        if let (true, Some(list)) = (live, list_ref.get()) {
            list.set_scroll_top(list.scroll_height());
        }
    });

    // Rows are keyed by their content, so a new move or a new review mark
    // only re-renders the rows that changed (games can be 400 plies long).
    let rows = Memo::new(move |_| {
        let offset = usize::from(first_black.get());
        sans.with(|sans| {
            marks.with(|marks| {
                // No rows (not an empty "1.") before the first move.
                let total = if sans.is_empty() {
                    0
                } else {
                    sans.len() + offset
                };
                (0..total.div_ceil(2))
                    .map(|row| {
                        let cell = |slot: usize| {
                            let ply = (row * 2 + slot).checked_sub(offset)?;
                            Some(MoveCell {
                                ply,
                                san: sans.get(ply)?.clone(),
                                judgement: marks.get(ply).copied().flatten(),
                            })
                        };
                        (row, cell(0), cell(1))
                    })
                    .collect::<Vec<_>>()
            })
        })
    });

    let cell_view = move |cell: Option<MoveCell>| {
        let highlighted = highlighted.clone();
        cell.map(|MoveCell { ply, san, judgement }| {
            let current = move || highlighted.selected(&Some(ply));
            let label = match judgement {
                Some(j) => format!("{san}{}, {}", j.symbol(), j.name()),
                None => san.clone(),
            };
            let on_click = move |_| {
                let target = if analysis_view.get_untracked() { ply } else { ply + 1 };
                state.update(|s| s.jump_to(target));
            };
            view! {
                <button
                    type="button"
                    class="ply"
                    class:current=current.clone()
                    aria-current=move || current().then_some("step")
                    aria-label=label
                    on:click=on_click
                >
                    {san}
                    {judgement.map(|j| view! {
                        <span class=format!("mark {}", j.name()) aria-hidden="true">{j.symbol()}</span>
                    })}
                </button>
            }
        })
    };

    view! {
        <nav class="moves" aria-label="Moves">
            <div class="moves-head">
                <h2>"Moves"</h2>
                <button
                    type="button"
                    class="ghost"
                    title="Start position"
                    aria-label="Show the start position"
                    on:click=move |_| state.update(|s| s.jump_to(0))
                >
                    "⏮"
                </button>
                <button type="button" class="ghost" aria-label="Previous move (←)"
                    on:click=move |_| state.update(|s| s.step(-1))>"◀"</button>
                <button type="button" class="ghost" aria-label="Next move (→)"
                    on:click=move |_| state.update(|s| s.step(1))>"▶"</button>
                <button type="button" class="ghost" aria-label="Latest position"
                    on:click=move |_| state.update(GameState::back_to_live)>"⏭"</button>
            </div>
            <ol class="move-list" node_ref=list_ref>
                {move || sans.with(Vec::is_empty).then(|| view! {
                    <li class="empty">"No moves yet."</li>
                })}
                <For
                    each=move || rows.get()
                    key=|row| row.clone()
                    children=move |(row, white, black)| {
                        // Black moved first: "1... Kd7", with a gap where
                        // White's move would be.
                        let gap = (white.is_none() && black.is_some()).then(|| view! {
                            <span class="ply-gap" aria-hidden="true">"…"</span>
                        });
                        view! {
                            <li>
                                <span class="num">{move || first_number.get() + row}"."</span>
                                {gap}
                                {cell_view(white)}
                                {cell_view(black)}
                            </li>
                        }
                    }
                />
            </ol>
        </nav>
    }
}

/// New game, undo, review, flip and export.
#[component]
fn Controls() -> impl IntoView {
    let ctx = AppCtx::get();
    let play = move || ctx.mode.get() == Mode::Play;
    let can_undo = move || ctx.state.with(GameState::can_undo);
    let can_review =
        move || play() && !ctx.reviewing.get() && ctx.state.with(|s| s.status().is_over());
    view! {
        <div class="controls">
            <button type="button" on:click=move |_| ctx.new_game()>"New game"</button>
            <Show when=play>
                <button
                    type="button"
                    disabled=move || !can_undo()
                    title="Take back your last move and the reply"
                    on:click=move |_| ctx.undo()
                >
                    "Undo"
                </button>
            </Show>
            <Show when=can_review>
                <button
                    type="button"
                    title="Show the engines' thinking, analyse your moves and mark mistakes"
                    on:click=move |_| ctx.start_review()
                >
                    "Review"
                </button>
            </Show>
            <button type="button" on:click=move |_| ctx.flipped.update(|f| *f = !*f)>
                "Flip board"
            </button>
            <button
                type="button"
                title="Copy a link that opens this game with these players"
                on:click=move |_| ctx.copy_link()
            >
                "Copy link"
            </button>
            <button type="button" on:click=move |_| ctx.export_pgn()>"Export PGN"</button>
        </div>
    }
}
