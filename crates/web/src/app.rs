//! The Play screen: app state shared through context, and the components
//! around the board (top bar, status banner, move list, controls).

use chess_core::Color;
use engine::{EngineSpec, Limits, Thought};
use leptos::ev;
use leptos::prelude::*;
use worker::FromWorker;

use crate::board::{Board, PromotionPicker};
use crate::browser;
use crate::engine_client::EngineClient;
use crate::model::{Action, ColorChoice, GameState, Opponent, Status, outcome_text};

/// Settings chosen in the top bar; they apply from the next new game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The human's side.
    pub color: ColorChoice,
    /// The opponent engine and level.
    pub opponent: Opponent,
}

/// The app's shared state and actions, provided as context.
#[derive(Clone, Copy)]
pub struct AppCtx {
    /// The game being played.
    pub state: RwSignal<GameState>,
    /// The AI's latest in-progress thought (per completed depth). Stored
    /// for the thinking panel of a later milestone; not shown during play.
    pub live_thought: RwSignal<Option<Thought>>,
    /// Board seen from Black's side.
    pub flipped: RwSignal<bool>,
    /// Top-bar settings for the next game.
    pub settings: RwSignal<Settings>,
    /// The settings the current game was started with.
    pub game_settings: RwSignal<Settings>,
    client: StoredValue<EngineClient, LocalStorage>,
}

impl AppCtx {
    /// The context provided by [`App`].
    pub fn get() -> AppCtx {
        // `App` provides it before any child component runs.
        expect_context::<AppCtx>()
    }

    fn new() -> AppCtx {
        let settings = Settings {
            color: ColorChoice::White,
            opponent: Opponent {
                engine: EngineSpec::AlphaBeta,
                level: 3,
            },
        };
        let human = Color::White;
        let state = RwSignal::new(GameState::new(
            human,
            settings.opponent,
            browser::random_u64(),
        ));
        let live_thought = RwSignal::new(None);
        let client = StoredValue::new_local(EngineClient::new(move |msg| match msg {
            FromWorker::Update { thought, .. } => live_thought.set(Some(thought)),
            FromWorker::Done { thought, .. } => {
                live_thought.set(None);
                state.update(|s| {
                    if let Err(e) = s.apply_ai_move(thought) {
                        s.set_error(e);
                    }
                });
            }
            FromWorker::Error { message, .. } => {
                live_thought.set(None);
                state.update(|s| s.set_error(format!("engine error: {message}")));
            }
            // Handled inside the worker handle; never passed on.
            FromWorker::Ready => {}
        }));
        AppCtx {
            state,
            live_thought,
            flipped: RwSignal::new(false),
            settings: RwSignal::new(settings),
            game_settings: RwSignal::new(settings),
            client,
        }
    }

    /// Follow-up for a board action: after the human's move, the AI
    /// thinks.
    pub fn after(&self, action: Action) {
        if action == Action::Moved {
            self.request_ai_move();
        }
    }

    /// Starts the AI's search if it is the AI's turn and none is running.
    fn request_ai_move(&self) {
        let state = self.state;
        if !state.with_untracked(GameState::needs_ai_move) {
            return;
        }
        self.client.with_value(|c| {
            if !c.is_busy() {
                c.think(|id| state.with_untracked(|s| s.think_request(id)));
            }
        });
    }

    /// Starts a new game with the current settings.
    pub fn new_game(&self) {
        self.client.with_value(EngineClient::new_game);
        let settings = self.settings.get_untracked();
        self.game_settings.set(settings);
        let human = settings.color.resolve(browser::coin());
        self.live_thought.set(None);
        self.flipped.set(human == Color::Black);
        self.state.set(GameState::new(
            human,
            settings.opponent,
            browser::random_u64(),
        ));
        self.request_ai_move();
    }

    /// Takes back the AI's reply and the human's last move (cancelling a
    /// running search).
    pub fn undo(&self) {
        self.client.with_value(EngineClient::cancel);
        self.live_thought.set(None);
        self.state.update(|s| {
            s.undo();
        });
        self.request_ai_move();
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
    ctx.request_ai_move();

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

    view! {
        <div class="app">
            <TopBar />
            <main class="play">
                <section class="board-col" aria-label="Board">
                    <div class="board-wrap">
                        <Board />
                        <PromotionPicker />
                    </div>
                </section>
                <aside class="side">
                    <StatusBanner />
                    <MoveList />
                    <Controls />
                </aside>
            </main>
        </div>
    }
}

/// Title, mode and the settings for the next game.
#[component]
fn TopBar() -> impl IntoView {
    let ctx = AppCtx::get();
    let settings = ctx.settings;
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
    let set_engine = move |ev: ev::Event| {
        if let Ok(engine) = event_target_value(&ev).parse::<EngineSpec>() {
            settings.update(|s| s.opponent.engine = engine);
        }
    };
    let set_level = move |ev: ev::Event| {
        if let Ok(level) = event_target_value(&ev).parse::<u8>() {
            settings.update(|s| s.opponent.level = level.clamp(1, Limits::MAX_LEVEL));
        }
    };
    // Changes wait for the next game; say so while they differ from the
    // current game's settings.
    let changed = Memo::new(move |_| settings.get() != ctx.game_settings.get());
    let levels = (1..=Limits::MAX_LEVEL)
        .map(|l| view! { <option value=l.to_string()>{l}</option> })
        .collect_view();

    view! {
        <header class="topbar">
            <h1 class="brand">"Explainable Chess"</h1>
            <span class="mode" aria-current="page">"Play"</span>
            <form class="settings" on:submit=|ev| ev.prevent_default()>
                <label>
                    <span>"You play"</span>
                    <select prop:value=color_value on:change=set_color>
                        <option value="white">"White"</option>
                        <option value="black">"Black"</option>
                        <option value="random">"Random"</option>
                    </select>
                </label>
                <label>
                    <span>"Engine"</span>
                    <select
                        prop:value=move || settings.get().opponent.engine.to_string()
                        on:change=set_engine
                    >
                        <option value="alphabeta">"alphabeta"</option>
                        <option value="random">"random"</option>
                    </select>
                </label>
                <label>
                    <span>"Level"</span>
                    <select
                        prop:value=move || settings.get().opponent.level.to_string()
                        on:change=set_level
                        disabled=move || settings.get().opponent.engine == EngineSpec::Random
                    >
                        {levels}
                    </select>
                </label>
                <Show when=move || changed.get()>
                    <span class="next-game" role="status">
                        "Applies to the next game"
                        <button type="button" class="primary" on:click=move |_| ctx.new_game()>
                            "New game"
                        </button>
                    </span>
                </Show>
            </form>
        </header>
    }
}

/// Whose turn it is, a thinking indicator, errors, the history-view notice
/// and the game-over banner.
#[component]
fn StatusBanner() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let opponent = move || state.with(|s| s.opponent().label());
    let side = move || match state.with(GameState::human) {
        Color::White => "White",
        Color::Black => "Black",
    };
    move || {
        let (status, error, live, ply, total) = state.with(|s| {
            (
                s.status(),
                s.error().map(str::to_owned),
                s.is_live(),
                s.shown_ply(),
                s.game().ply_count(),
            )
        });
        let main = if let Some(message) = error {
            view! {
                <div class="banner error" role="alert">
                    <strong>"Something went wrong"</strong>
                    <span>{message}</span>
                    <span class="hint">"Undo or start a new game."</span>
                </div>
            }
            .into_any()
        } else {
            match status {
                Status::Over(outcome) => {
                    let (headline, reason) = outcome_text(outcome, state.with(GameState::human));
                    view! {
                        <div class="banner over" role="status">
                            <strong>{headline}</strong>
                            <span>{reason}</span>
                            <button type="button" class="primary" on:click=move |_| ctx.new_game()>
                                "New game"
                            </button>
                        </div>
                    }
                    .into_any()
                }
                Status::AiToMove => view! {
                    <div class="banner thinking" role="status" aria-live="polite">
                        <span class="pulse" aria-hidden="true"></span>
                        <span>{opponent}" is thinking…"</span>
                    </div>
                }
                .into_any(),
                Status::HumanToMove => view! {
                    <div class="banner turn" role="status" aria-live="polite">
                        <span>"Your move ("{side}")"</span>
                        <span class="vs">"vs "{opponent}</span>
                    </div>
                }
                .into_any(),
            }
        };
        let history = (!live).then(|| {
            view! {
                <div class="banner history">
                    <span>{format!("Viewing move {ply} of {total} (read-only)")}</span>
                    <button type="button" on:click=move |_| state.update(GameState::back_to_live)>
                        "Back to live"
                    </button>
                </div>
            }
        });
        view! { {main} {history} }
    }
}

/// SAN moves in numbered pairs; click one to view that position.
#[component]
fn MoveList() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let sans = Memo::new(move |_| state.with(GameState::san_moves));
    let shown = Memo::new(move |_| state.with(GameState::shown_ply));
    let first_black = Memo::new(move |_| {
        state.with(|s| s.game().start_position().side_to_move() == Color::Black)
    });
    let live = Memo::new(move |_| state.with(GameState::is_live));
    let list_ref = NodeRef::<leptos::html::Ol>::new();

    // Keep the newest move in view while playing live (only when a move is
    // added or taken back, or on returning to live, not on every click).
    Effect::new(move |_| {
        let live = live.get();
        sans.track();
        if let (true, Some(list)) = (live, list_ref.get()) {
            list.set_scroll_top(list.scroll_height());
        }
    });

    let rows = move || {
        let sans = sans.get();
        // Ply index offset: a game starting with Black has an empty slot.
        let offset = usize::from(first_black.get());
        let total = sans.len() + offset;
        (0..total.div_ceil(2))
            .map(|row| {
                let cell = |slot: usize| {
                    let ply = (row * 2 + slot).checked_sub(offset)?;
                    let san = sans.get(ply)?.clone();
                    let current = move || shown.get() == ply + 1;
                    Some(view! {
                        <button
                            type="button"
                            class="ply"
                            class:current=current
                            aria-current=move || current().then_some("step")
                            on:click=move |_| state.update(|s| s.jump_to(ply + 1))
                        >
                            {san}
                        </button>
                    })
                };
                view! {
                    <li>
                        <span class="num">{row + 1}"."</span>
                        {cell(0)}
                        {cell(1)}
                    </li>
                }
            })
            .collect_view()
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
                {rows}
            </ol>
        </nav>
    }
}

/// New game, undo, flip and export.
#[component]
fn Controls() -> impl IntoView {
    let ctx = AppCtx::get();
    let can_undo = move || ctx.state.with(GameState::can_undo);
    view! {
        <div class="controls">
            <button type="button" on:click=move |_| ctx.new_game()>"New game"</button>
            <button
                type="button"
                disabled=move || !can_undo()
                title="Take back your last move and the reply"
                on:click=move |_| ctx.undo()
            >
                "Undo"
            </button>
            <button type="button" on:click=move |_| ctx.flipped.update(|f| *f = !*f)>
                "Flip board"
            </button>
            <button type="button" on:click=move |_| ctx.export_pgn()>"Export PGN"</button>
        </div>
    }
}
