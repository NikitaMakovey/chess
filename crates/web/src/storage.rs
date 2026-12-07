//! What the app keeps in `localStorage`, as serde JSON under versioned
//! keys. Pure (the browser calls are in [`crate::browser`]), so it is
//! unit-tested natively.
//!
//! * [`SETTINGS_KEY`]: [`SavedSettings`]: the mode, the top-bar settings,
//!   Watch mode's speed and the board orientation. Saved on every change.
//! * [`GAME_KEY`]: [`SavedGame`]: the unfinished game as PGN (with the
//!   engines' comments) plus its players and seed; the thinking is not
//!   kept. Saved after every move and new game, removed once the game is
//!   over.
//!
//! Data that does not parse (corrupted, or written by another version) is
//! ignored; a format change gets a new key (`v2`), so old data is never
//! misread.

use chess_core::Game;
use serde::{Deserialize, Serialize};

use crate::app::{Mode, Settings};
use crate::model::{GameState, Player};
use crate::watch::Speed;

/// Key of the saved [`SavedSettings`].
pub const SETTINGS_KEY: &str = "explainable-chess:v1:settings";

/// Key of the saved [`SavedGame`].
pub const GAME_KEY: &str = "explainable-chess:v1:game";

/// The settings that survive a reload.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSettings {
    /// Play or Watch.
    pub mode: Mode,
    /// The top-bar settings.
    pub settings: Settings,
    /// Watch mode's speed.
    pub speed: Speed,
    /// Board seen from Black's side.
    pub flipped: bool,
}

impl SavedSettings {
    /// As JSON.
    pub fn to_json(self) -> String {
        serde_json::to_string(&self).unwrap_or_default()
    }

    /// Parses saved JSON; `None` if it does not parse. Levels are clamped
    /// to `1..=10`.
    pub fn from_json(json: &str) -> Option<SavedSettings> {
        let mut s: SavedSettings = serde_json::from_str(json).ok()?;
        let st = &mut s.settings;
        st.opponent = st.opponent.sanitized();
        st.white = st.white.sanitized();
        st.black = st.black.sanitized();
        Some(s)
    }
}

/// An unfinished game that survives a reload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedGame {
    /// The game as PGN (start position in `SetUp`/`FEN`, engine comments).
    pub pgn: String,
    /// White's player.
    pub white: Player,
    /// Black's player.
    pub black: Player,
    /// The game's engine seed.
    pub seed: u64,
}

impl SavedGame {
    /// The game to save (`date` is the PGN date), or `None` once it is
    /// over: finished games are not restored.
    pub fn of(state: &GameState, date: &str) -> Option<SavedGame> {
        if state.status().is_over() {
            return None;
        }
        let [white, black] = state.players();
        Some(SavedGame {
            pgn: state.pgn(date),
            white,
            black,
            seed: state.seed(),
        })
    }

    /// As JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Parses saved JSON back into a game; `None` if it does not parse,
    /// the PGN is not valid or longer than [`crate::share::MAX_PLIES`],
    /// the players are not a supported pairing, or the game is over.
    pub fn restore(json: &str) -> Option<GameState> {
        let saved: SavedGame = serde_json::from_str(json).ok()?;
        let game: Game = chess_core::parse_pgn(&saved.pgn).ok()?;
        crate::share::check_length(&game).ok()?;
        let players = [saved.white, saved.black].map(|p| match p {
            Player::Engine(o) => Player::Engine(o.sanitized()),
            Player::Human => Player::Human,
        });
        let state = GameState::for_players(players, saved.seed)?.with_game(game);
        (!state.status().is_over()).then_some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ColorChoice, Opponent, Status};
    use chess_core::Color;
    use engine::{EngineSpec, personality};

    fn settings() -> SavedSettings {
        let o = |engine, level| Opponent { engine, level };
        SavedSettings {
            mode: Mode::Watch,
            settings: Settings {
                color: ColorChoice::Random,
                opponent: o(EngineSpec::Mcts(&personality::MATERIALIST), 7),
                white: o(EngineSpec::Random, 1),
                black: o(EngineSpec::AlphaBeta(&personality::AGGRESSIVE), 4),
            },
            speed: Speed::Fast,
            flipped: true,
        }
    }

    #[test]
    fn keys_are_versioned() {
        assert_eq!(SETTINGS_KEY, "explainable-chess:v1:settings");
        assert_eq!(GAME_KEY, "explainable-chess:v1:game");
    }

    #[test]
    fn settings_round_trip() {
        let s = settings();
        let json = s.to_json();
        assert!(json.contains("\"mode\":\"watch\""), "{json}");
        assert!(json.contains("\"mcts:materialist\""), "{json}");
        assert!(json.contains("\"speed\":\"fast\""), "{json}");
        assert_eq!(SavedSettings::from_json(&json), Some(s));
    }

    #[test]
    fn bad_settings_are_ignored() {
        assert_eq!(SavedSettings::from_json(""), None);
        assert_eq!(SavedSettings::from_json("{not json"), None);
        assert_eq!(SavedSettings::from_json("{\"mode\":\"play\"}"), None);
        let json = settings().to_json();
        assert_eq!(
            SavedSettings::from_json(&json.replace("mcts:materialist", "stockfish")),
            None
        );
        assert_eq!(
            SavedSettings::from_json(&json.replace("\"watch\"", "\"blitz\"")),
            None
        );
        // Out-of-range levels are clamped.
        let s = SavedSettings::from_json(&json.replace("\"level\":7", "\"level\":99")).unwrap();
        assert_eq!(s.settings.opponent.level, 10);
    }

    #[test]
    fn game_round_trip_and_finished_games() {
        let ab = Opponent {
            engine: EngineSpec::AlphaBeta(&personality::POSITIONAL),
            level: 2,
        };
        let mut s = GameState::new(Color::Black, ab, 42);
        let mut g = Game::from_fen("4k3/8/8/8/8/8/4P3/4K3 w - - 0 1").unwrap();
        g.push_san("e4").unwrap();
        g.set_comment(0, Some("+0.50/3 0.01s; kept".to_owned()))
            .unwrap();
        s = s.with_game(g);
        assert_eq!(s.status(), Status::HumanToMove);
        let saved = SavedGame::of(&s, "2026.12.07").unwrap();
        assert!(
            saved
                .pgn
                .contains("[FEN \"4k3/8/8/8/8/8/4P3/4K3 w - - 0 1\"]")
        );
        let back = SavedGame::restore(&saved.to_json()).unwrap();
        assert_eq!(back.players(), s.players());
        assert_eq!(back.seed(), 42);
        assert_eq!(back.game().position(), s.game().position());
        assert_eq!(back.san_moves(), ["e4"]);
        assert_eq!(back.game().comment(0), Some("+0.50/3 0.01s; kept"));
        // Comments survive another save.
        let again = SavedGame::of(&back, "2026.12.07").unwrap();
        assert!(again.pgn.contains("kept"), "{}", again.pgn);

        // A finished game is neither saved nor restored.
        let mut over = GameState::new(Color::White, ab, 1);
        let mut g = Game::new();
        for san in ["f3", "e5", "g4", "Qh4#"] {
            g.push_san(san).unwrap();
        }
        over = over.with_game(g);
        assert!(over.status().is_over());
        assert_eq!(SavedGame::of(&over, "2026.12.07"), None);
        let forced = SavedGame {
            pgn: over.pgn("2026.12.07"),
            white: Player::Human,
            black: Player::Engine(ab),
            seed: 1,
        };
        assert!(SavedGame::restore(&forced.to_json()).is_none());
    }

    #[test]
    fn bad_games_are_ignored() {
        assert!(SavedGame::restore("").is_none());
        assert!(SavedGame::restore("[]").is_none());
        let bad_pgn = SavedGame {
            pgn: "1. e5 *".to_owned(),
            white: Player::Human,
            black: Player::Human,
            seed: 1,
        };
        assert!(SavedGame::restore(&bad_pgn.to_json()).is_none());
        let humans = SavedGame {
            pgn: "1. e4 *".to_owned(),
            ..bad_pgn
        };
        assert!(
            SavedGame::restore(&humans.to_json()).is_none(),
            "human vs human"
        );
    }
}
