//! Evaluations over a game and the post-game review: the eval series the
//! graph draws, big swings, and mistake classification for both sides.
//! Pure functions over a [`GameState`], unit-tested natively.
//!
//! * The eval at ply N (the position after N plies) is the score of the
//!   thinking stored for that ply ([`GameState::eval_thought_at`]: the
//!   analysis of that position if there is one, else the thought that
//!   chose move N + 1), converted to White's point of view and clamped to
//!   ±[`EVAL_CLAMP_CP`]; mates clamp to the edge. A Play-mode review
//!   analyses every position with one engine and depth, so both sides'
//!   moves are judged with the same yardstick, never by comparing a deep
//!   eval with a shallow one. In Watch mode the eval is the engines' own
//!   (positions the random mover played from are analysed). The
//!   final position of a finished game is valued from its outcome
//!   (checkmate: the edge; a draw: 0). Plies without data are `None`.
//! * A *swing* at ply N: the eval changed by at least [`SWING_CP`] from
//!   ply N − 1, or crossed into or out of a mate score.
//! * A move's *loss* is the eval before minus the eval after, both from
//!   the mover's point of view. The usual thresholds classify it:
//!   inaccuracy ≥ 0.5, mistake ≥ 1.0, blunder ≥ 3.0 pawns.

use chess_core::{Color, GameResult, OutcomeReason};
use engine::Thought;

use crate::model::{GameState, Status, has_score};

/// Evals are clamped to ±10 pawns (centipawns); mates sit on the edge.
pub const EVAL_CLAMP_CP: i32 = 1000;
/// An eval change between consecutive plies of at least this much
/// (centipawns) is a big swing.
pub const SWING_CP: i32 = 150;
/// Loss thresholds (centipawns, mover's point of view).
const INACCURACY_CP: i32 = 50;
const MISTAKE_CP: i32 = 100;
const BLUNDER_CP: i32 = 300;

/// The value of one position, from White's point of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvalPoint {
    /// Centipawns, clamped to ±[`EVAL_CLAMP_CP`] (a mate is at the edge).
    pub cp: i32,
    /// True for a forced mate (either side) or a checkmate on the board.
    pub mate: bool,
}

impl EvalPoint {
    /// The eval from `color`'s point of view.
    pub fn for_side(self, color: Color) -> i32 {
        match color {
            Color::White => self.cp,
            Color::Black => -self.cp,
        }
    }
}

/// The eval of `thought`, searched with `side` to move, from White's
/// point of view. `None` for a thought without a search score (the random
/// mover reports depth 0).
pub fn thought_eval(thought: &Thought, side: Color) -> Option<EvalPoint> {
    let (cp, mate) = match thought.mate_in {
        // Positive: the side to move mates; 0 or negative: it is mated.
        Some(n) if n > 0 => (EVAL_CLAMP_CP, true),
        Some(_) => (-EVAL_CLAMP_CP, true),
        None if !has_score(thought) => return None,
        None => (thought.score_cp.clamp(-EVAL_CLAMP_CP, EVAL_CLAMP_CP), false),
    };
    let cp = match side {
        Color::White => cp,
        Color::Black => -cp,
    };
    Some(EvalPoint { cp, mate })
}

/// The eval of every ply `0..=ply_count()` (see the module docs).
pub fn eval_series(state: &GameState) -> Vec<Option<EvalPoint>> {
    let plies = state.game().ply_count();
    let mut series: Vec<Option<EvalPoint>> = (0..plies)
        .map(|ply| {
            state
                .eval_thought_at(ply)
                .and_then(|t| thought_eval(t, state.mover(ply)))
        })
        .collect();
    let last = match state.status() {
        Status::Over(outcome) => Some(match (outcome.reason, outcome.result) {
            (OutcomeReason::Checkmate, GameResult::WhiteWins) => EvalPoint {
                cp: EVAL_CLAMP_CP,
                mate: true,
            },
            (OutcomeReason::Checkmate, _) => EvalPoint {
                cp: -EVAL_CLAMP_CP,
                mate: true,
            },
            _ => EvalPoint { cp: 0, mate: false },
        }),
        _ => state
            .eval_thought_at(plies)
            .and_then(|t| thought_eval(t, state.mover(plies))),
    };
    series.push(last);
    series
}

/// The plies where the eval swings (see the module docs); a ply next to a
/// gap is never a swing.
pub fn swings(series: &[Option<EvalPoint>]) -> Vec<usize> {
    series
        .windows(2)
        .enumerate()
        .filter_map(|(i, pair)| match pair {
            [Some(a), Some(b)] if (b.cp - a.cp).abs() >= SWING_CP || a.mate != b.mate => {
                Some(i + 1)
            }
            _ => None,
        })
        .collect()
}

/// How bad a move was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Judgement {
    /// Lost at least 0.5 pawns (`?!`).
    Inaccuracy,
    /// Lost at least 1.0 pawn (`?`).
    Mistake,
    /// Lost at least 3.0 pawns (`??`).
    Blunder,
}

impl Judgement {
    /// The annotation symbol: `?!`, `?` or `??`.
    pub fn symbol(self) -> &'static str {
        match self {
            Judgement::Inaccuracy => "?!",
            Judgement::Mistake => "?",
            Judgement::Blunder => "??",
        }
    }

    /// A lowercase name, also used as a CSS class.
    pub fn name(self) -> &'static str {
        match self {
            Judgement::Inaccuracy => "inaccuracy",
            Judgement::Mistake => "mistake",
            Judgement::Blunder => "blunder",
        }
    }
}

/// Classifies a move by the eval it lost (centipawns, mover's view).
pub fn classify(loss_cp: i32) -> Option<Judgement> {
    match loss_cp {
        l if l >= BLUNDER_CP => Some(Judgement::Blunder),
        l if l >= MISTAKE_CP => Some(Judgement::Mistake),
        l if l >= INACCURACY_CP => Some(Judgement::Inaccuracy),
        _ => None,
    }
}

/// One judgement per played move (`series.len() - 1` entries): move `i`
/// goes from ply `i` to ply `i + 1` and is played by `first` when `i` is
/// even. `None` where the move is fine or an eval is missing.
pub fn judgements(series: &[Option<EvalPoint>], first: Color) -> Vec<Option<Judgement>> {
    series
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let mover = if i % 2 == 0 { first } else { !first };
            match pair {
                [Some(before), Some(after)] => {
                    classify(before.for_side(mover) - after.for_side(mover))
                }
                _ => None,
            }
        })
        .collect()
}

/// How many inaccuracies, mistakes and blunders one side made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideSummary {
    /// `?!` moves.
    pub inaccuracies: u32,
    /// `?` moves.
    pub mistakes: u32,
    /// `??` moves.
    pub blunders: u32,
}

/// Per-side counts (indexed by [`Color::index`]) of `judgements` (as
/// returned by [`judgements`] for a game whose first mover is `first`).
pub fn summarize(judgements: &[Option<Judgement>], first: Color) -> [SideSummary; 2] {
    let mut out = [SideSummary::default(); 2];
    for (i, j) in judgements.iter().enumerate() {
        let mover = if i % 2 == 0 { first } else { !first };
        let side = &mut out[mover.index()];
        match j {
            Some(Judgement::Inaccuracy) => side.inaccuracies += 1,
            Some(Judgement::Mistake) => side.mistakes += 1,
            Some(Judgement::Blunder) => side.blunders += 1,
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Opponent;
    use chess_core::Move;
    use engine::EngineSpec;

    fn thought(best: Move, score_cp: i32, mate_in: Option<i32>) -> Thought {
        Thought {
            best_move: best,
            score_cp,
            mate_in,
            depth: 3,
            nodes: 10,
            time_ms: 1,
            eval_breakdown: Vec::new(),
            principal_variation: vec![best],
            candidates: Vec::new(),
            opponent_read: None,
            summary: String::new(),
        }
    }

    fn pt(cp: i32) -> Option<EvalPoint> {
        Some(EvalPoint { cp, mate: false })
    }

    fn ab() -> Opponent {
        Opponent {
            engine: EngineSpec::ALPHABETA,
            level: 2,
        }
    }

    #[test]
    fn thought_eval_is_white_pov_and_clamped() {
        let t = thought(Move::NULL, 120, None);
        assert_eq!(thought_eval(&t, Color::White), pt(120));
        assert_eq!(thought_eval(&t, Color::Black), pt(-120));
        let big = thought(Move::NULL, 5000, None);
        assert_eq!(thought_eval(&big, Color::Black), pt(-1000));
        let mates = thought(Move::NULL, 31_990, Some(3));
        assert_eq!(
            thought_eval(&mates, Color::Black),
            Some(EvalPoint {
                cp: -1000,
                mate: true
            })
        );
        let mated = thought(Move::NULL, -31_990, Some(-2));
        assert_eq!(
            thought_eval(&mated, Color::Black),
            Some(EvalPoint {
                cp: 1000,
                mate: true
            })
        );
        let mut random = thought(Move::NULL, 0, None);
        random.depth = 0;
        assert_eq!(thought_eval(&random, Color::White), None);
    }

    #[test]
    fn series_uses_stored_thoughts_and_the_outcome() {
        let mut s = GameState::watch(ab(), ab(), 1);
        // Fool's mate, with made-up thoughts: White's evals then Black's.
        let plan = [("f3", -30), ("e5", 40), ("g4", -80), ("Qh4#", 31_999)];
        for (san, score) in plan {
            let mv = chess_core::parse_san(s.game().position(), san).unwrap();
            let mate = (score > 30_000).then_some(1);
            s.apply_ai_move(thought(mv, score, mate)).unwrap();
        }
        let series = eval_series(&s);
        assert_eq!(series.len(), 5);
        assert_eq!(series[0], pt(-30));
        assert_eq!(series[1], pt(-40)); // Black's +0.40 is White's -0.40
        assert_eq!(series[2], pt(-80));
        assert_eq!(
            series[3],
            Some(EvalPoint {
                cp: -1000,
                mate: true
            })
        );
        // Checkmate on the board: Black won.
        assert_eq!(series[4], series[3]);
        assert_eq!(swings(&series), vec![3]);
        let js = judgements(&series, Color::White);
        assert_eq!(js.len(), 4);
        // g4 lost 9.2 pawns (from -0.8 to mated).
        assert_eq!(js, vec![None, None, Some(Judgement::Blunder), None]);
    }

    #[test]
    fn series_has_gaps_and_draws_are_zero() {
        let mut s = GameState::new(Color::White, ab(), 1);
        s.try_move("e2".parse().unwrap(), "e4".parse().unwrap());
        let mv = s.game().position().parse_uci("e7e5").unwrap();
        s.apply_ai_move(thought(mv, 20, None)).unwrap();
        let series = eval_series(&s);
        // The human's move has no thought; the live end has none yet.
        assert_eq!(series, vec![None, pt(-20), None]);
        assert!(swings(&series).is_empty());
        assert_eq!(judgements(&series, Color::White), vec![None, None]);
        s.set_analysis(0, thought(Move::NULL, 30, None));
        assert_eq!(eval_series(&s)[0], pt(30));

        let mut draw = GameState::watch(ab(), ab(), 1);
        draw.apply_ai_move(thought(
            draw.game().position().parse_uci("g1f3").unwrap(),
            10,
            None,
        ))
        .unwrap();
        for uci in ["g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8"] {
            let mv = draw.game().position().parse_uci(uci).unwrap();
            draw.apply_ai_move(thought(mv, 10, None)).unwrap();
        }
        assert!(draw.status().is_over());
        assert_eq!(eval_series(&draw).last(), Some(&pt(0)));
    }

    #[test]
    fn a_review_judges_every_move_with_the_analysis() {
        // The human (White) plays a fine move between a deep analysis eval
        // (+0.30) and the shallow engine's own eval of the reply (it thinks
        // Black is +4.00 up). Mixing the two would call 1. e4 a mistake.
        let mut s = GameState::new(Color::White, ab(), 1);
        s.try_move("e2".parse().unwrap(), "e4".parse().unwrap());
        let e5 = s.game().position().parse_uci("e7e5").unwrap();
        s.apply_ai_move(thought(e5, 400, None)).unwrap();
        s.set_analysis(0, thought(Move::NULL, 30, None));
        let series = eval_series(&s);
        assert_eq!(series[1], pt(-400), "before the review: the engine's eval");
        assert_eq!(
            judgements(&series, Color::White)[0],
            Some(Judgement::Blunder)
        );
        // The review analyses every position, the engine's too.
        assert_eq!(
            s.analysis_targets(crate::model::AnalysisScope::AllPositions),
            vec![1]
        );
        s.set_analysis(1, thought(Move::NULL, -25, None));
        let series = eval_series(&s);
        assert_eq!(series[..2], [pt(30), pt(25)]);
        assert_eq!(judgements(&series, Color::White)[0], None);
        // The panel still shows what the engine thought when it played.
        assert_eq!(s.thought_at(1).map(|(t, _)| t.score_cp), Some(400));
    }

    #[test]
    fn random_mover_positions_are_analysed() {
        let random = Opponent {
            engine: EngineSpec::Random,
            level: 1,
        };
        let mut s = GameState::watch(ab(), random, 1);
        let e4 = s.game().position().parse_uci("e2e4").unwrap();
        s.apply_ai_move(thought(e4, 20, None)).unwrap();
        let mut r = thought(s.game().position().parse_uci("f7f6").unwrap(), 0, None);
        r.depth = 0;
        s.apply_ai_move(r).unwrap();
        // No score at ply 1: a gap, and neither move can be judged.
        assert_eq!(eval_series(&s)[1], None);
        let scope = crate::model::AnalysisScope::Unscored;
        assert_eq!(s.analysis_targets(scope), vec![1]);
        s.set_analysis(1, thought(Move::NULL, -90, None));
        assert!(s.analysis_targets(scope).is_empty());
        assert_eq!(eval_series(&s)[1], pt(90));
        // The panel shows the analysis instead of the scoreless thought.
        assert_eq!(
            s.thought_at(1).map(|(_, src)| src),
            Some(crate::model::ThoughtSource::Analysis)
        );
    }

    #[test]
    fn swing_detection() {
        let series = [pt(0), pt(149), None, pt(500), pt(340), pt(350)];
        // 0 -> 149 is under the threshold; gaps break pairs; 500 -> 340 is
        // a 1.6 swing.
        assert_eq!(swings(&series), vec![4]);
        let mate = Some(EvalPoint {
            cp: 1000,
            mate: true,
        });
        assert_eq!(swings(&[pt(950), mate, mate, pt(1000)]), vec![1, 3]);
    }

    #[test]
    fn classification_thresholds() {
        assert_eq!(classify(-500), None);
        assert_eq!(classify(49), None);
        assert_eq!(classify(50), Some(Judgement::Inaccuracy));
        assert_eq!(classify(99), Some(Judgement::Inaccuracy));
        assert_eq!(classify(100), Some(Judgement::Mistake));
        assert_eq!(classify(299), Some(Judgement::Mistake));
        assert_eq!(classify(300), Some(Judgement::Blunder));
        assert_eq!(Judgement::Inaccuracy.symbol(), "?!");
        assert_eq!(Judgement::Mistake.symbol(), "?");
        assert_eq!(Judgement::Blunder.symbol(), "??");
        assert_eq!(Judgement::Blunder.name(), "blunder");
    }

    #[test]
    fn judgements_use_the_movers_point_of_view() {
        // White: 0.3 -> -0.4 (lost 0.7: ?!). Black: -0.4 -> 0.8 (Black lost
        // 1.2: ?). White: 0.8 -> 1.0 (gained). Black: 1.0 -> mate for White
        // (clamped to +10: lost 9: ??). Then a gap.
        let mate = Some(EvalPoint {
            cp: 1000,
            mate: true,
        });
        let series = [pt(30), pt(-40), pt(80), pt(100), mate, None];
        let js = judgements(&series, Color::White);
        assert_eq!(
            js,
            vec![
                Some(Judgement::Inaccuracy),
                Some(Judgement::Mistake),
                None,
                Some(Judgement::Blunder),
                None
            ]
        );
        let sum = summarize(&js, Color::White);
        assert_eq!(
            sum[Color::White.index()],
            SideSummary {
                inaccuracies: 1,
                mistakes: 0,
                blunders: 0
            }
        );
        assert_eq!(
            sum[Color::Black.index()],
            SideSummary {
                inaccuracies: 0,
                mistakes: 1,
                blunders: 1
            }
        );
        // A game starting with Black to move: move 0 is Black's.
        let js = judgements(&[pt(0), pt(200)], Color::Black);
        assert_eq!(js, vec![Some(Judgement::Mistake)]);
        assert_eq!(summarize(&js, Color::Black)[1].mistakes, 1);
    }
}
