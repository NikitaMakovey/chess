//! Watch mode's pacing: play/pause, single steps and the speed, as a pure
//! state machine the app drives (unit-tested natively).
//!
//! The driver (see `AppCtx` in [`crate::app`]) asks
//! [`WatchControl::wants_search`] after every event and, if true, starts a
//! search for the side to move and reports [`WatchControl::search_started`].
//! When the search is done it calls [`WatchControl::search_done`], which
//! returns how long to hold the move so that moves are at least the
//! [`Speed`]'s delay apart, then [`WatchControl::move_played`].
//!
//! **Pause** stops new searches; a search that is already running is not
//! interrupted: its move is still played (pause takes effect after the
//! current move, the usual behaviour of GUIs that do not stop engines
//! mid-move). **Step** (while paused) lets exactly one more move be
//! searched and played.

use core::fmt;
use core::str::FromStr;

use serde::{Deserialize, Serialize};

/// The minimum delay between two moves in Watch mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    /// 2 s between moves.
    Slow,
    /// 0.8 s between moves.
    #[default]
    Normal,
    /// No delay: each move is played as soon as it is found.
    Fast,
}

impl Speed {
    /// All speeds, slowest first.
    pub const ALL: [Speed; 3] = [Speed::Slow, Speed::Normal, Speed::Fast];

    /// The minimum time between two moves, in milliseconds.
    pub fn delay_ms(self) -> u64 {
        match self {
            Speed::Slow => 2000,
            Speed::Normal => 800,
            Speed::Fast => 0,
        }
    }

    /// The value used in the speed `<select>`.
    pub fn as_str(self) -> &'static str {
        match self {
            Speed::Slow => "slow",
            Speed::Normal => "normal",
            Speed::Fast => "fast",
        }
    }

    /// A label for the speed `<select>`, e.g. `"Slow (2 s)"`.
    pub fn label(self) -> &'static str {
        match self {
            Speed::Slow => "Slow (2 s)",
            Speed::Normal => "Normal (0.8 s)",
            Speed::Fast => "Fast",
        }
    }
}

impl fmt::Display for Speed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Speed {
    type Err = ();

    fn from_str(s: &str) -> Result<Speed, ()> {
        Speed::ALL.into_iter().find(|v| v.as_str() == s).ok_or(())
    }
}

/// What the watched game is doing right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No search is running and no move is waiting.
    #[default]
    Idle,
    /// The side to move's engine is searching.
    Thinking,
    /// The move was found and waits for the speed's delay.
    Holding,
}

/// Play/pause, step and speed for Watch mode.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WatchControl {
    running: bool,
    /// One move was requested while paused.
    step: bool,
    phase: Phase,
    speed: Speed,
    /// When the last move was played (milliseconds, any clock).
    last_move_ms: Option<f64>,
}

impl WatchControl {
    /// A paused control at `speed`.
    pub fn new(speed: Speed) -> WatchControl {
        WatchControl {
            speed,
            ..WatchControl::default()
        }
    }

    /// True while playing (not paused).
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// The current phase.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The current speed.
    pub fn speed(&self) -> Speed {
        self.speed
    }

    /// Changes the speed (from the next move on).
    pub fn set_speed(&mut self, speed: Speed) {
        self.speed = speed;
    }

    /// Plays: moves follow each other at the speed's pace.
    pub fn play(&mut self) {
        self.running = true;
    }

    /// Pauses after the current move, if one is being searched.
    pub fn pause(&mut self) {
        self.running = false;
        self.step = false;
    }

    /// While paused and idle, lets one more move be searched and played.
    /// Ignored while playing or while a move is already on its way.
    pub fn step(&mut self) {
        if !self.running && self.phase == Phase::Idle {
            self.step = true;
        }
    }

    /// True if the driver should start a search now. `can_move` is false
    /// when the game is over or stopped by an error.
    pub fn wants_search(&self, can_move: bool) -> bool {
        can_move && self.phase == Phase::Idle && (self.running || self.step)
    }

    /// The driver started a search.
    pub fn search_started(&mut self) {
        self.phase = Phase::Thinking;
        self.step = false;
    }

    /// The search finished at `now_ms`; returns how long (milliseconds) to
    /// hold its move before playing it, so moves are at least the speed's
    /// delay apart.
    pub fn search_done(&mut self, now_ms: f64) -> u64 {
        self.phase = Phase::Holding;
        let Some(last) = self.last_move_ms else {
            return 0;
        };
        let elapsed = (now_ms - last).max(0.0) as u64;
        self.speed.delay_ms().saturating_sub(elapsed)
    }

    /// The held move was played at `now_ms`.
    pub fn move_played(&mut self, now_ms: f64) {
        self.phase = Phase::Idle;
        self.last_move_ms = Some(now_ms);
    }

    /// The search failed: back to idle and paused.
    pub fn failed(&mut self) {
        self.phase = Phase::Idle;
        self.running = false;
        self.step = false;
    }

    /// A new game: idle, nothing pending; keeps playing/paused and speed.
    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.step = false;
        self.last_move_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds() {
        assert_eq!(Speed::default(), Speed::Normal);
        for s in Speed::ALL {
            assert_eq!(s.to_string().parse::<Speed>(), Ok(s));
        }
        assert!("warp".parse::<Speed>().is_err());
        assert_eq!(Speed::Slow.delay_ms(), 2000);
        assert_eq!(Speed::Fast.delay_ms(), 0);
        assert_eq!(Speed::Normal.label(), "Normal (0.8 s)");
    }

    #[test]
    fn play_cycle_with_delay() {
        let mut w = WatchControl::new(Speed::Normal);
        assert!(!w.wants_search(true), "starts paused");
        w.play();
        assert!(w.wants_search(true));
        assert!(!w.wants_search(false), "game over");
        w.search_started();
        assert_eq!(w.phase(), Phase::Thinking);
        assert!(!w.wants_search(true), "one search at a time");
        // The first move is played at once.
        assert_eq!(w.search_done(1000.0), 0);
        assert_eq!(w.phase(), Phase::Holding);
        assert!(!w.wants_search(true));
        w.move_played(1000.0);
        assert!(w.wants_search(true));
        // A search that took 300 ms waits 500 ms more.
        w.search_started();
        assert_eq!(w.search_done(1300.0), 500);
        w.move_played(1800.0);
        // A slow search does not wait.
        w.search_started();
        assert_eq!(w.search_done(5000.0), 0);
        w.move_played(5000.0);
        w.set_speed(Speed::Slow);
        w.search_started();
        assert_eq!(w.search_done(5100.0), 1900);
        assert_eq!(w.speed(), Speed::Slow);
    }

    #[test]
    fn pause_lets_the_current_move_finish() {
        let mut w = WatchControl::new(Speed::Fast);
        w.play();
        w.search_started();
        w.pause();
        assert!(!w.is_running());
        // The running search still completes and its move is played.
        assert_eq!(w.search_done(10.0), 0);
        w.move_played(10.0);
        assert!(!w.wants_search(true));
        w.play();
        assert!(w.wants_search(true));
    }

    #[test]
    fn step_plays_exactly_one_move() {
        let mut w = WatchControl::new(Speed::Fast);
        w.step();
        assert!(w.wants_search(true));
        w.search_started();
        // Steps while a move is on its way are ignored.
        w.step();
        w.search_done(0.0);
        w.step();
        w.move_played(0.0);
        assert!(!w.wants_search(true), "only one step");
        // Steps while playing are ignored too.
        w.play();
        w.step();
        w.pause();
        assert!(!w.wants_search(true));
        // A step that cannot run (game over) stays pending until a pause.
        w.step();
        assert!(!w.wants_search(false));
        w.pause();
        assert!(!w.wants_search(true));
    }

    #[test]
    fn failure_and_reset() {
        let mut w = WatchControl::new(Speed::Normal);
        w.play();
        w.search_started();
        w.failed();
        assert!(!w.is_running());
        assert_eq!(w.phase(), Phase::Idle);
        w.play();
        w.search_started();
        w.search_done(0.0);
        w.move_played(0.0);
        w.search_started();
        w.reset();
        assert_eq!(w.phase(), Phase::Idle);
        assert!(w.is_running(), "a new game keeps playing");
        // No previous move after a reset: no delay.
        w.search_started();
        assert_eq!(w.search_done(1.0), 0);
    }
}
