//! Plays the games of a match on a pool of worker threads.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use chess_core::{Color, Game, GameResult, OutcomeReason};
use engine::{Engine, EngineSpec, Limits};

use crate::elo::Wdl;
use crate::openings::{Opening, OpeningError};
use crate::pgn_out;

/// Everything needed to run a match between engine A and engine B.
#[derive(Clone, Debug)]
pub struct MatchConfig {
    /// Engine A: White in odd-numbered games, Black in even ones.
    pub engine_a: EngineSpec,
    /// Engine B.
    pub engine_b: EngineSpec,
    /// Per-move limits for engine A.
    pub limits_a: Limits,
    /// Per-move limits for engine B.
    pub limits_b: Limits,
    /// Number of games.
    pub games: u32,
    /// Number of games played at the same time (at least 1).
    pub concurrency: usize,
    /// Base seed; each game derives its engines' seeds from it.
    pub seed: u64,
    /// Openings, assigned round-robin to game pairs. Must not be empty.
    pub openings: Vec<Opening>,
    /// Plies after which an unfinished game is adjudicated a draw.
    pub max_plies: usize,
}

impl MatchConfig {
    /// The opening of game `number` (1-based): games `2k-1` and `2k` share
    /// opening `k-1` (modulo the number of openings).
    pub fn opening_for(&self, number: u32) -> Option<&Opening> {
        if self.openings.is_empty() || number == 0 {
            return None;
        }
        let pair = (number as usize - 1) / 2;
        self.openings.get(pair % self.openings.len())
    }
}

/// Why a game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    /// By the rules of chess (checkmate, stalemate, draw rules).
    Rules(OutcomeReason),
    /// The ply cap was reached: adjudicated a draw.
    MaxPlies,
    /// An engine returned an illegal (or null) move and lost.
    IllegalMove,
}

impl Termination {
    /// Short description, e.g. `"checkmate"`.
    pub fn describe(&self) -> &'static str {
        match self {
            Termination::Rules(reason) => match reason {
                OutcomeReason::Checkmate => "checkmate",
                OutcomeReason::Stalemate => "stalemate",
                OutcomeReason::ThreefoldRepetition => "threefold repetition",
                OutcomeReason::FiftyMoveRule => "fifty-move rule",
                OutcomeReason::InsufficientMaterial => "insufficient material",
                OutcomeReason::FivefoldRepetition => "fivefold repetition",
                OutcomeReason::SeventyFiveMoveRule => "seventy-five-move rule",
                _ => "game over",
            },
            Termination::MaxPlies => "adjudicated: ply limit",
            Termination::IllegalMove => "illegal move",
        }
    }

    /// The PGN `Termination` tag value.
    pub fn pgn_tag(&self) -> &'static str {
        match self {
            Termination::Rules(_) => "normal",
            Termination::MaxPlies => "adjudication",
            Termination::IllegalMove => "rules infraction",
        }
    }
}

/// A finished game.
#[derive(Clone, Debug)]
pub struct GameRecord {
    /// 1-based game number.
    pub number: u32,
    /// True if engine A played White.
    pub a_is_white: bool,
    /// White's engine.
    pub white: EngineSpec,
    /// Black's engine.
    pub black: EngineSpec,
    /// White's per-move limits.
    pub white_limits: Limits,
    /// Black's per-move limits.
    pub black_limits: Limits,
    /// Name of the opening.
    pub opening: String,
    /// The moves; engine moves carry a cutechess-style comment (see
    /// [`pgn_out::move_comment`]), opening moves none. No tags are set.
    pub game: Game,
    /// The result.
    pub result: GameResult,
    /// Why the game ended.
    pub termination: Termination,
}

impl GameRecord {
    /// The result from engine A's point of view, as a one-game [`Wdl`].
    pub fn wdl_for_a(&self) -> Wdl {
        let a_won = match self.result {
            GameResult::Draw => {
                return Wdl {
                    draws: 1,
                    ..Wdl::default()
                };
            }
            GameResult::WhiteWins => self.a_is_white,
            GameResult::BlackWins => !self.a_is_white,
        };
        if a_won {
            Wdl {
                wins: 1,
                ..Wdl::default()
            }
        } else {
            Wdl {
                losses: 1,
                ..Wdl::default()
            }
        }
    }
}

/// Adds up the results from engine A's point of view.
pub fn tally(records: &[GameRecord]) -> Wdl {
    records
        .iter()
        .fold(Wdl::default(), |acc, r| acc + r.wdl_for_a())
}

/// SplitMix64 finalizer: decorrelates per-game seeds.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Plays game `number` (1-based) of the match.
pub fn play_game(config: &MatchConfig, number: u32) -> Result<GameRecord, OpeningError> {
    let opening = config.opening_for(number).ok_or_else(|| OpeningError {
        opening: "-".to_owned(),
        message: "no openings".to_owned(),
    })?;
    let mut game = opening.to_game()?;
    let a_is_white = number % 2 == 1;
    let game_seed = mix(config.seed ^ u64::from(number));
    let mut a = config.engine_a.build_with_seed(mix(game_seed));
    let mut b = config.engine_b.build_with_seed(mix(game_seed ^ 1));
    a.new_game();
    b.new_game();
    let (white, black, white_limits, black_limits) = if a_is_white {
        (
            config.engine_a,
            config.engine_b,
            config.limits_a,
            config.limits_b,
        )
    } else {
        (
            config.engine_b,
            config.engine_a,
            config.limits_b,
            config.limits_a,
        )
    };

    let (result, termination) = loop {
        if let Some(o) = game.outcome() {
            break (o.result, Termination::Rules(o.reason));
        }
        if game.ply_count() >= config.max_plies {
            break (GameResult::Draw, Termination::MaxPlies);
        }
        let pos = *game.position();
        let mover = pos.side_to_move();
        let a_to_move = (mover == Color::White) == a_is_white;
        let (engine, limits): (&mut dyn Engine, Limits) = if a_to_move {
            (a.as_mut(), config.limits_a)
        } else {
            (b.as_mut(), config.limits_b)
        };
        if let Some((_, before)) = game.hash_history().split_last() {
            engine.set_history(before);
        }
        let start = Instant::now();
        let thought = engine.think(&pos, limits, &mut |_| {});
        let elapsed = start.elapsed();
        if game.push(thought.best_move).is_err() {
            break (GameResult::win_for(!mover), Termination::IllegalMove);
        }
        let ply = game.ply_count() - 1;
        // `ply` was just played, so setting its comment cannot fail.
        let _ = game.set_comment(ply, Some(pgn_out::move_comment(&thought, elapsed)));
    };

    Ok(GameRecord {
        number,
        a_is_white,
        white,
        black,
        white_limits,
        black_limits,
        opening: opening.name.clone(),
        game,
        result,
        termination,
    })
}

/// Plays the whole match on `config.concurrency` threads. `on_game` is
/// called on the calling thread as each game finishes (in completion
/// order). Returns the records in game-number order.
///
/// Fails before playing if an opening cannot be played.
pub fn run_match(
    config: &MatchConfig,
    mut on_game: impl FnMut(&GameRecord),
) -> Result<Vec<GameRecord>, OpeningError> {
    if config.openings.is_empty() {
        return Err(OpeningError {
            opening: "-".to_owned(),
            message: "no openings".to_owned(),
        });
    }
    for o in &config.openings {
        o.to_game()?;
    }
    let next = AtomicU32::new(1);
    let workers = config.concurrency.clamp(1, config.games.max(1) as usize);
    let mut records = Vec::with_capacity(config.games as usize);
    let mut first_error = None;
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || {
                loop {
                    let number = next.fetch_add(1, Ordering::Relaxed);
                    if number > config.games {
                        break;
                    }
                    if tx.send(play_game(config, number)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for result in rx {
            match result {
                Ok(record) => {
                    on_game(&record);
                    records.push(record);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
    });
    if let Some(e) = first_error {
        return Err(e);
    }
    records.sort_by_key(|r| r.number);
    Ok(records)
}

/// `"depth=5 movetime=1000ms nodes=100000"` (set limits only), or
/// `"default"` if none is set.
pub fn limits_label(limits: &Limits) -> String {
    let mut parts = Vec::new();
    if let Some(d) = limits.max_depth {
        parts.push(format!("depth={d}"));
    }
    if let Some(t) = limits.max_time_ms {
        parts.push(format!("movetime={t}ms"));
    }
    if let Some(n) = limits.max_nodes {
        parts.push(format!("nodes={n}"));
    }
    if parts.is_empty() {
        "default".to_owned()
    } else {
        parts.join(" ")
    }
}

/// The line printed when a game finishes, e.g.
/// `Game 7/50: alphabeta vs random 1-0 (checkmate, 63 plies) [opening: Italian Game]`.
pub fn game_line(record: &GameRecord, total: u32) -> String {
    format!(
        "Game {}/{}: {} vs {} {} ({}, {} plies) [opening: {}]",
        record.number,
        total,
        record.white,
        record.black,
        record.result,
        record.termination.describe(),
        record.game.ply_count(),
        record.opening,
    )
}

/// cutechess-style score line from engine A's point of view:
/// `Score of A vs B: W - L - D  [score] N`.
pub fn score_line(a: &EngineSpec, b: &EngineSpec, wdl: &Wdl) -> String {
    format!(
        "Score of {a} vs {b}: {} - {} - {}  [{:.3}] {}",
        wdl.wins,
        wdl.losses,
        wdl.draws,
        wdl.score().unwrap_or(0.0),
        wdl.games()
    )
}

/// The final summary: score line, results by color, Elo difference with
/// its 95 % margin, LOS and draw ratio.
pub fn summary(config: &MatchConfig, records: &[GameRecord]) -> String {
    let wdl = tally(records);
    let count = |r: GameResult| records.iter().filter(|g| g.result == r).count();
    let pct = |v: Option<f64>| v.map_or("n/a".to_owned(), |v| format!("{:.1} %", 100.0 * v));
    let elo = wdl.elo().map_or("n/a".to_owned(), |e| e.to_string());
    format!(
        "{}\nResults by color: White wins {}, Black wins {}, Draws {}\n\
         Elo difference: {elo}\nLOS: {}\nDraw ratio: {}",
        score_line(&config.engine_a, &config.engine_b, &wdl),
        count(GameResult::WhiteWins),
        count(GameResult::BlackWins),
        count(GameResult::Draw),
        pct(wdl.los()),
        pct(wdl.draw_ratio()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openings;

    fn config() -> MatchConfig {
        MatchConfig {
            engine_a: EngineSpec::ALPHABETA,
            engine_b: EngineSpec::Random,
            limits_a: Limits::depth(1),
            limits_b: Limits::depth(1),
            games: 4,
            concurrency: 2,
            seed: 1,
            openings: openings::builtin(),
            max_plies: 400,
        }
    }

    #[test]
    fn openings_are_shared_by_pairs() {
        let c = config();
        let name = |n| c.opening_for(n).map(|o| o.name.clone());
        assert_eq!(name(1), name(2));
        assert_ne!(name(2), name(3));
        assert_eq!(name(3), name(4));
        assert_eq!(name(33), name(1));
        assert_eq!(c.opening_for(0), None);
    }

    #[test]
    fn colors_alternate_and_ply_cap_adjudicates() {
        let mut c = config();
        c.max_plies = 12;
        c.engine_a = EngineSpec::Random;
        let g1 = play_game(&c, 1).unwrap();
        let g2 = play_game(&c, 2).unwrap();
        assert!(g1.a_is_white && !g2.a_is_white);
        for g in [&g1, &g2] {
            assert_eq!(g.game.ply_count(), 12);
            assert_eq!(g.result, GameResult::Draw);
            assert_eq!(g.termination, Termination::MaxPlies);
            assert_eq!(g.termination.pgn_tag(), "adjudication");
        }
        // Same seed and game number: the same game.
        assert_eq!(play_game(&c, 1).unwrap().game, g1.game);
    }

    #[test]
    fn limits_labels() {
        assert_eq!(limits_label(&Limits::default()), "default");
        assert_eq!(
            limits_label(&Limits::for_level(3)),
            "depth=3 movetime=600ms"
        );
        assert_eq!(limits_label(&Limits::nodes(500)), "nodes=500");
    }
}
