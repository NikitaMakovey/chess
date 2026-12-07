//! PGN output: per-move comments, tags and in-order writing.
//!
//! Tags: the Seven Tag Roster (`Event "Arena match"`, `Site "arena"`, the
//! match date, `Round` = game number, `White`/`Black` = engine specs,
//! `Result`), then `TimeControl "-"` (there is no clock: limits are per
//! move), `WhiteLimits`/`BlackLimits` with each side's per-move limits
//! (e.g. `"depth=5 movetime=1000ms"`), `Opening`, `PlyCount` and
//! `Termination` (`normal`, `adjudication` or `rules infraction`).
//!
//! Each engine move carries a cutechess-cli style comment, score from the
//! mover's point of view in pawns (or `+M3`/`-M2`), depth and time, followed
//! by the engine's one-line summary: `{+0.35/8 0.21s; White is slightly
//! better ...}`. Opening (book) moves have no comment. An adjudication or
//! illegal-move note is appended to the last move's comment, as cutechess-cli
//! does.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use engine::Thought;

use crate::runner::{GameRecord, Termination, limits_label};

/// The comment for an engine move: `+0.35/8 0.21s; <summary>`.
pub fn move_comment(thought: &Thought, elapsed: Duration) -> String {
    let score = match thought.mate_in {
        Some(n) if n > 0 => format!("+M{n}"),
        Some(n) => format!("-M{}", -n),
        None => format!("{:+.2}", f64::from(thought.score_cp) / 100.0),
    };
    let head = format!("{score}/{} {:.2}s", thought.depth, elapsed.as_secs_f64());
    if thought.summary.is_empty() {
        head
    } else {
        format!("{head}; {}", thought.summary)
    }
}

/// The PGN text of a finished game, with all tags set.
pub fn render(record: &GameRecord, date: &str) -> String {
    let mut game = record.game.clone();
    let tags = [
        ("Event", "Arena match".to_owned()),
        ("Site", "arena".to_owned()),
        ("Date", date.to_owned()),
        ("Round", record.number.to_string()),
        ("White", record.white.to_string()),
        ("Black", record.black.to_string()),
        ("Result", record.result.as_pgn().to_owned()),
        ("TimeControl", "-".to_owned()),
        ("WhiteLimits", limits_label(&record.white_limits)),
        ("BlackLimits", limits_label(&record.black_limits)),
        ("Opening", record.opening.clone()),
        ("PlyCount", game.ply_count().to_string()),
        ("Termination", record.termination.pgn_tag().to_owned()),
    ];
    for (name, value) in tags {
        // Tag names above are valid, so this cannot fail.
        let _ = game.set_tag(name, &value);
    }
    let note = match record.termination {
        Termination::MaxPlies => Some(format!(
            "Draw by adjudication after {} plies",
            game.ply_count()
        )),
        Termination::IllegalMove => Some("Game lost by an illegal move".to_owned()),
        Termination::Rules(_) => None,
    };
    if let Some(note) = note {
        append_final_note(&mut game, note);
    }
    game.to_pgn()
}

/// Appends `note` to the last move's comment (cutechess-cli style:
/// `{+0.00/8 0.10s; ..., Draw by adjudication after 400 plies}`), or makes
/// it the game comment when no move was played.
fn append_final_note(game: &mut chess_core::Game, note: String) {
    let Some(last) = game.ply_count().checked_sub(1) else {
        game.set_game_comment(Some(note));
        return;
    };
    let text = match game.comment(last) {
        Some(c) if !c.is_empty() => format!("{c}, {note}"),
        _ => note,
    };
    // `last` is a played ply, so this cannot fail.
    let _ = game.set_comment(last, Some(text));
}

/// Writes games in game-number order, buffering those that finish early.
#[derive(Debug)]
pub struct OrderedWriter<W: Write> {
    out: W,
    next: u32,
    pending: BTreeMap<u32, String>,
}

impl<W: Write> OrderedWriter<W> {
    /// A writer whose first game is number 1.
    pub fn new(out: W) -> OrderedWriter<W> {
        OrderedWriter {
            out,
            next: 1,
            pending: BTreeMap::new(),
        }
    }

    /// Queues game `number`'s PGN text and writes every game that is now
    /// in sequence (games are separated by a blank line).
    pub fn push(&mut self, number: u32, pgn: String) -> io::Result<()> {
        self.pending.insert(number, pgn);
        while let Some(text) = self.pending.remove(&self.next) {
            if self.next > 1 {
                self.out.write_all(b"\n")?;
            }
            self.out.write_all(text.as_bytes())?;
            self.next += 1;
        }
        self.out.flush()
    }

    /// The underlying writer.
    pub fn into_inner(self) -> W {
        self.out
    }
}

/// Today's date (UTC) as `YYYY.MM.DD`.
pub fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}.{m:02}.{d:02}")
}

/// Proleptic Gregorian date for days since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = yoe + era * 400 + i64::from(m <= 2);
    // `m` is in 1..=12 and `d` in 1..=31, so the casts are lossless.
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thought(score_cp: i32, mate_in: Option<i32>, summary: &str) -> Thought {
        Thought {
            best_move: chess_core::Move::NULL,
            score_cp,
            mate_in,
            depth: 8,
            nodes: 0,
            time_ms: 0,
            eval_breakdown: Vec::new(),
            principal_variation: Vec::new(),
            candidates: Vec::new(),
            opponent_read: None,
            summary: summary.to_owned(),
        }
    }

    #[test]
    fn comments_in_cutechess_style() {
        let t = Duration::from_millis(210);
        assert_eq!(
            move_comment(&thought(35, None, "Equal"), t),
            "+0.35/8 0.21s; Equal"
        );
        assert_eq!(move_comment(&thought(-120, None, ""), t), "-1.20/8 0.21s");
        assert_eq!(move_comment(&thought(0, Some(3), ""), t), "+M3/8 0.21s");
        assert_eq!(move_comment(&thought(0, Some(-2), ""), t), "-M2/8 0.21s");
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(20_794), (2026, 12, 7));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        let today = today();
        assert_eq!(today.len(), 10);
        assert_eq!(&today[4..5], ".");
    }

    #[test]
    fn ordered_writer_buffers_out_of_order_games() {
        let mut w = OrderedWriter::new(Vec::new());
        w.push(2, "two\n".to_owned()).unwrap();
        assert!(w.out.is_empty());
        w.push(1, "one\n".to_owned()).unwrap();
        w.push(3, "three\n".to_owned()).unwrap();
        assert_eq!(
            String::from_utf8(w.into_inner()).unwrap(),
            "one\n\ntwo\n\nthree\n"
        );
    }
}
