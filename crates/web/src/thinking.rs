//! What the thinking panel and the board arrows show for one [`Thought`]:
//! scores from White's point of view, SAN lines with move numbers, the
//! candidate list and the arrows. Pure functions (unit-tested natively);
//! all SAN is computed with `chess-core` from the position the thought was
//! made in, replaying moves and stopping at the first illegal one.

use chess_core::{Color, Move, Position, Square, to_san};
use engine::{MATE, Thought};

use crate::model::{ANALYSIS_ENGINE, GameState, Status, ThoughtSource, has_score};
use crate::review::{EVAL_CLAMP_CP, thought_eval};

/// Search scores at or beyond this magnitude are mates (the engine's own
/// bound: `MATE` minus its maximum search ply, 128).
const MATE_BOUND: i32 = MATE - 128;

/// Score buckets (centipawns, absolute) for [`verdict`]; the same as the
/// engine's summaries use.
const EQUAL: i32 = 25;
const SLIGHTLY: i32 = 75;
const BETTER: i32 = 200;

/// `"White"` or `"Black"`.
pub fn side_name(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

/// Mate distance in moves for a raw search score from the side to move's
/// view (positive: the side to move mates), or `None` for a normal score.
fn mate_in(score: i32) -> Option<i32> {
    if score >= MATE_BOUND {
        Some((MATE - score + 1) / 2)
    } else if score <= -MATE_BOUND {
        Some(-(MATE + score + 1) / 2)
    } else {
        None
    }
}

/// A score from White's point of view: pawns with a sign and two
/// decimals (`+0.35`, `-1.20`, `0.00`) or a mate (`M3` White mates, `-M3`
/// Black mates). `score_cp` and `mate` (moves, positive if the side to
/// move mates) are from the view of `side` to move.
pub fn score_text(score_cp: i32, mate: Option<i32>, side: Color) -> String {
    let flip = |v: i32| if side == Color::White { v } else { -v };
    match mate {
        // Mated on the board (0) counts as being mated.
        Some(n) => {
            let white_mates = flip(if n > 0 { 1 } else { -1 }) > 0;
            let sign = if white_mates { "" } else { "-" };
            format!("{sign}M{}", n.abs())
        }
        None => {
            let cp = flip(score_cp);
            if cp == 0 {
                "0.00".to_owned()
            } else {
                format!("{:+.2}", f64::from(cp) / 100.0)
            }
        }
    }
}

/// [`score_text`] for a raw search score (as in [`engine::Candidate`]),
/// detecting mate scores.
pub fn raw_score_text(score_cp: i32, side: Color) -> String {
    score_text(score_cp, mate_in(score_cp), side)
}

/// Who is better, in words, for a thought made with `side` to move.
pub fn verdict(thought: &Thought, side: Color) -> String {
    if let Some(n) = thought.mate_in {
        let winner = if n > 0 { side } else { !side };
        return if n == 0 {
            format!("{} is checkmated", side_name(side))
        } else {
            format!("{} mates in {}", side_name(winner), n.abs())
        };
    }
    let cp = match side {
        Color::White => thought.score_cp,
        Color::Black => -thought.score_cp,
    };
    let leader = side_name(if cp > 0 { Color::White } else { Color::Black });
    match cp.abs() {
        a if a <= EQUAL => "The position is equal".to_owned(),
        a if a <= SLIGHTLY => format!("{leader} is slightly better"),
        a if a <= BETTER => format!("{leader} is better"),
        _ => format!("{leader} is winning"),
    }
}

/// White's share of the eval bar (`0.0..=1.0`), from the usual
/// winning-chances curve `2 / (1 + e^(-0.00368208 cp)) - 1` (as on
/// lichess); mates fill the bar.
pub fn white_share(thought: &Thought, side: Color) -> f64 {
    let Some(point) = thought_eval(thought, side) else {
        return 0.5;
    };
    if point.mate {
        return if point.cp > 0 { 1.0 } else { 0.0 };
    }
    let cp = f64::from(point.cp.clamp(-EVAL_CLAMP_CP, EVAL_CLAMP_CP));
    let chances = 2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0;
    (0.5 + chances / 2.0).clamp(0.0, 1.0)
}

/// The move-number prefix for a move from `pos`: `"12."` for White,
/// `"12..."` for Black.
pub fn move_number(pos: &Position) -> String {
    let n = pos.fullmove_number();
    match pos.side_to_move() {
        Color::White => format!("{n}."),
        Color::Black => format!("{n}..."),
    }
}

/// `mv` from `pos` with its move number, e.g. `"12. Nf3"` or `"12... Nc6"`.
pub fn numbered_san(pos: &Position, mv: Move) -> String {
    format!("{} {}", move_number(pos), to_san(pos, mv))
}

/// The longest legal prefix of `moves` from `pos`.
fn legal_prefix(pos: &Position, moves: &[Move]) -> Vec<Move> {
    let mut pos = *pos;
    let mut out = Vec::with_capacity(moves.len());
    for &mv in moves {
        if mv.is_null() || !pos.is_legal(mv) {
            break;
        }
        pos.make_move(mv);
        out.push(mv);
    }
    out
}

/// A line in SAN with move numbers, e.g. `"12. Nf3 Nc6 13. Bb5"` or
/// `"12... Nc6 13. Bb5"`; stops at the first illegal move.
pub fn line_san(pos: &Position, moves: &[Move]) -> String {
    let mut pos = *pos;
    let mut parts = Vec::with_capacity(moves.len() + moves.len() / 2 + 1);
    for (i, mv) in legal_prefix(&pos, moves).into_iter().enumerate() {
        if i == 0 || pos.side_to_move() == Color::White {
            parts.push(move_number(&pos));
        }
        parts.push(to_san(&pos, mv));
        pos.make_move(mv);
    }
    parts.join(" ")
}

/// One row of the candidate list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateRow {
    /// True for the move the engine chose.
    pub chosen: bool,
    /// The move in SAN.
    pub san: String,
    /// Its score from White's point of view ([`score_text`]), or for an
    /// MCTS candidate that is not a proven mate its share of the visits
    /// (`44%`): MCTS ranks its moves by visits, not by score.
    pub score: String,
    /// What [`score`](Self::score) shows (a tooltip).
    pub score_title: &'static str,
    /// The engine's explanation.
    pub reason: String,
}

/// The thought's candidates (chosen move first) in `pos`, skipping any
/// move that is not legal there.
pub fn candidate_rows(pos: &Position, thought: &Thought) -> Vec<CandidateRow> {
    let side = pos.side_to_move();
    thought
        .candidates
        .iter()
        .filter(|c| !c.mv.is_null() && pos.is_legal(c.mv))
        .map(|c| {
            let share = visit_share(&c.reason).filter(|_| mate_in(c.score_cp).is_none());
            let (score, score_title) = match share {
                Some(p) => (format!("{p}%"), "share of the MCTS visits"),
                None => (raw_score_text(c.score_cp, side), "score (White's view)"),
            };
            CandidateRow {
                chosen: c.mv == thought.best_move,
                san: to_san(pos, c.mv),
                score,
                score_title,
                reason: c.reason.clone(),
            }
        })
        .collect()
}

/// The visit share of an MCTS candidate, read from its reason
/// (`"Nf3: 412 visits (41%), win rate 56%; ..."`).
fn visit_share(reason: &str) -> Option<u32> {
    let (_, rest) = reason.split_once(" visits (")?;
    let (share, _) = rest.split_once("%)")?;
    share.parse().ok()
}

/// How an arrow is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArrowKind {
    /// The side to move's best move (solid, in that side's accent color).
    Best(Color),
    /// The opponent's expected reply, i.e. its threat (dashed).
    Threat,
}

/// An arrow on the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Arrow {
    /// Start square.
    pub from: Square,
    /// End square.
    pub to: Square,
    /// Style.
    pub kind: ArrowKind,
}

/// The arrows for `thought` in `pos`: the first move of the principal
/// variation (or the best move) and the opponent's expected reply (the
/// second PV move), if legal.
pub fn arrows(pos: &Position, thought: &Thought) -> Vec<Arrow> {
    let line = if thought.principal_variation.is_empty() {
        legal_prefix(pos, &[thought.best_move])
    } else {
        legal_prefix(pos, &thought.principal_variation)
    };
    let side = pos.side_to_move();
    line.iter()
        .take(2)
        .enumerate()
        .map(|(i, mv)| Arrow {
            from: mv.from(),
            to: mv.to(),
            kind: if i == 0 {
                ArrowKind::Best(side)
            } else {
                ArrowKind::Threat
            },
        })
        .collect()
}

/// Where the thinking shown in the panel comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The engine to move is searching now (streamed per depth).
    Live,
    /// Watch mode: the engine to move has finished its search; its move
    /// waits for the speed's delay.
    Decided,
    /// The engine that played the move from this position.
    Played,
    /// The post-game analysis pass.
    Analysis,
}

/// The thinking for the ply the board shows (see the
/// [model docs](crate::model) for what "viewing ply N" means).
#[derive(Clone, Debug, PartialEq)]
pub struct ShownThought {
    /// The thought.
    pub thought: Thought,
    /// The position it was made in (the shown position).
    pub position: Position,
    /// Where it comes from.
    pub source: Source,
    /// The engine that thought, e.g. `"alphabeta (level 5)"`.
    pub engine: String,
    /// The move actually played from this position, if any.
    pub played: Option<Move>,
    /// In a review, the analysis engine's score for this position (from
    /// White's view, [`score_text`]) when the panel shows the playing
    /// engine's own thought: the eval graph and the marks use it.
    pub analysis_score: Option<String>,
}

impl ShownThought {
    /// The side that was to move.
    pub fn side(&self) -> Color {
        self.position.side_to_move()
    }

    /// The panel heading, e.g. `"White · alphabeta (level 5) is thinking
    /// about move 12"`, `"White · alphabeta (level 5): thought before 12.
    /// Nf3"`, `"White · alphabeta (level 5) chose 12. Nf3 (playing
    /// shortly)"` or `"Analysis · alphabeta (level 5): before 12. Nf3"`.
    pub fn heading(&self) -> String {
        let side = side_name(self.side());
        let played = self
            .played
            .map(|mv| numbered_san(&self.position, mv))
            .unwrap_or_default();
        match self.source {
            Source::Live => format!(
                "{side} · {} is thinking about move {}",
                self.engine,
                self.position.fullmove_number()
            ),
            Source::Decided => {
                let chosen = legal_prefix(&self.position, &[self.thought.best_move])
                    .first()
                    .map(|&mv| numbered_san(&self.position, mv))
                    .unwrap_or_default();
                format!("{side} · {} chose {chosen} (playing shortly)", self.engine)
            }
            Source::Played => format!("{side} · {}: thought before {played}", self.engine),
            Source::Analysis => format!("Analysis · {}: before {played}", self.engine),
        }
    }
}

/// The thinking to show for the shown ply of `state`: at the live end of
/// a game an engine is to move in, `live` (its streaming thought, if any
/// arrived yet, or its final thought when `decided`: the search is done
/// and the move waits for Watch mode's delay); otherwise the stored
/// thought for that ply ([`GameState::thought_at`]).
pub fn shown_thought(
    state: &GameState,
    live: Option<&Thought>,
    decided: bool,
) -> Option<ShownThought> {
    let ply = state.shown_ply();
    let position = state.shown_position();
    let side = position.side_to_move();
    let engine_label = |source: Source| match source {
        Source::Analysis => ANALYSIS_ENGINE.label(),
        _ => state
            .engine(side)
            .map_or_else(|| "Human".to_owned(), |o| o.label()),
    };
    if state.is_live() && state.status() == Status::AiToMove {
        let thought = live?.clone();
        let source = if decided {
            Source::Decided
        } else {
            Source::Live
        };
        return Some(ShownThought {
            thought,
            position,
            source,
            engine: engine_label(source),
            played: None,
            analysis_score: None,
        });
    }
    let (thought, source) = state.thought_at(ply)?;
    let source = match source {
        ThoughtSource::Played => Source::Played,
        ThoughtSource::Analysis => Source::Analysis,
    };
    let analysis_score = match source {
        Source::Played => state
            .analysis_at(ply)
            .filter(|a| has_score(a))
            .map(|a| score_text(a.score_cp, a.mate_in, side)),
        _ => None,
    };
    Some(ShownThought {
        thought: thought.clone(),
        position,
        source,
        engine: engine_label(source),
        played: state.game().moves().get(ply).map(|gm| gm.mv),
        analysis_score,
    })
}

/// A node count in short form: `950`, `12.3k`, `4.56M`.
pub fn format_count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

/// Nodes per second (`None` when no time was measured).
pub fn nps(nodes: u64, time_ms: u64) -> Option<u64> {
    (time_ms > 0).then(|| nodes.saturating_mul(1000) / time_ms)
}

/// Milliseconds as `"850 ms"` or `"1.25 s"`.
pub fn format_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{AlphaBeta, Candidate, Engine, Limits};

    fn bare(best: Move, score_cp: i32, mate_in: Option<i32>, depth: u8) -> Thought {
        Thought {
            best_move: best,
            score_cp,
            mate_in,
            depth,
            nodes: 0,
            time_ms: 0,
            eval_breakdown: Vec::new(),
            principal_variation: Vec::new(),
            candidates: Vec::new(),
            opponent_read: None,
            summary: String::new(),
        }
    }

    #[test]
    fn scores_from_whites_view() {
        assert_eq!(score_text(35, None, Color::White), "+0.35");
        assert_eq!(score_text(35, None, Color::Black), "-0.35");
        assert_eq!(score_text(0, None, Color::Black), "0.00");
        assert_eq!(score_text(-120, None, Color::Black), "+1.20");
        assert_eq!(score_text(0, Some(3), Color::White), "M3");
        assert_eq!(score_text(0, Some(3), Color::Black), "-M3");
        assert_eq!(score_text(0, Some(-2), Color::White), "-M2");
        assert_eq!(score_text(0, Some(-2), Color::Black), "M2");
        assert_eq!(raw_score_text(MATE - 5, Color::White), "M3");
        assert_eq!(raw_score_text(-(MATE - 4), Color::White), "-M2");
        assert_eq!(raw_score_text(-(MATE - 1), Color::Black), "M1");
        assert_eq!(raw_score_text(250, Color::Black), "-2.50");
    }

    #[test]
    fn verdicts_and_bar() {
        let t = |cp| bare(Move::NULL, cp, None, 5);
        assert_eq!(verdict(&t(20), Color::White), "The position is equal");
        assert_eq!(verdict(&t(60), Color::Black), "Black is slightly better");
        assert_eq!(verdict(&t(-150), Color::Black), "White is better");
        assert_eq!(verdict(&t(900), Color::White), "White is winning");
        let mate = bare(Move::NULL, 0, Some(2), 5);
        assert_eq!(verdict(&mate, Color::Black), "Black mates in 2");
        let mated = bare(Move::NULL, 0, Some(-1), 5);
        assert_eq!(verdict(&mated, Color::Black), "White mates in 1");
        assert!((white_share(&t(0), Color::White) - 0.5).abs() < 1e-9);
        assert!(white_share(&t(300), Color::White) > 0.7);
        assert!(white_share(&t(300), Color::Black) < 0.3);
        assert_eq!(white_share(&mate, Color::Black), 0.0);
        assert_eq!(white_share(&mated, Color::Black), 1.0);
        // No search score (random mover): a neutral bar.
        assert_eq!(
            white_share(&bare(Move::NULL, 0, None, 0), Color::White),
            0.5
        );
    }

    #[test]
    fn lines_with_move_numbers() {
        let start = Position::startpos();
        let mv = |pos: &Position, uci: &str| pos.parse_uci(uci).unwrap();
        let e4 = mv(&start, "e2e4");
        let after = start.with_move(e4);
        let e5 = mv(&after, "e7e5");
        let nf3 = mv(&after.with_move(e5), "g1f3");
        assert_eq!(line_san(&start, &[e4, e5, nf3]), "1. e4 e5 2. Nf3");
        assert_eq!(line_san(&after, &[e5, nf3]), "1... e5 2. Nf3");
        // Stops at the first illegal move (e4 again is not legal).
        assert_eq!(line_san(&start, &[e4, e4, e5]), "1. e4");
        assert_eq!(line_san(&start, &[Move::NULL]), "");
        assert_eq!(numbered_san(&after, e5), "1... e5");
        assert_eq!(move_number(&start), "1.");
    }

    #[test]
    fn candidates_and_arrows_from_a_real_search() {
        let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        let t = AlphaBeta::new().think(&pos, Limits::depth(3), &mut |_| {});
        let rows = candidate_rows(&pos, &t);
        assert!(rows.len() > 1);
        assert!(rows[0].chosen);
        assert_eq!(rows[0].san, "Rd8#");
        assert_eq!(rows[0].score, "M1");
        assert!(rows[1..].iter().all(|r| !r.chosen));
        let a = arrows(&pos, &t);
        assert_eq!(
            a[0],
            Arrow {
                from: "d1".parse().unwrap(),
                to: "d8".parse().unwrap(),
                kind: ArrowKind::Best(Color::White)
            }
        );
        // Mate: no reply.
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn mcts_candidates_show_their_visit_share() {
        let pos = Position::startpos();
        let t = engine::Mcts::new().think(&pos, Limits::nodes(500), &mut |_| {});
        let rows = candidate_rows(&pos, &t);
        assert!(rows.len() > 1);
        for (row, c) in rows.iter().zip(&t.candidates) {
            assert!(row.score.ends_with('%'), "{row:?}");
            assert_eq!(row.score_title, "share of the MCTS visits");
            assert!(c.reason.contains(&format!("({})", row.score)), "{row:?}");
        }
        // A proven mate keeps its mate score.
        let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        let t = engine::Mcts::new().think(&pos, Limits::nodes(500), &mut |_| {});
        assert_eq!(candidate_rows(&pos, &t)[0].score, "M1");
        assert_eq!(visit_share("e4: 3 visits (44%), win rate 5%"), Some(44));
        assert_eq!(visit_share("wins a pawn"), None);
    }

    #[test]
    fn arrows_show_the_expected_reply_and_skip_illegal_moves() {
        let start = Position::startpos();
        let e4 = start.parse_uci("e2e4").unwrap();
        let e5 = start.with_move(e4).parse_uci("e7e5").unwrap();
        let mut t = bare(e4, 30, None, 4);
        t.principal_variation = vec![e4, e5, e4];
        let a = arrows(&start, &t);
        assert_eq!(a.len(), 2);
        assert_eq!(a[1].kind, ArrowKind::Threat);
        assert_eq!(a[1].from, "e7".parse().unwrap());
        // A PV from another position yields nothing.
        t.principal_variation = vec![e5];
        assert!(arrows(&start, &t).is_empty());
        // No PV: the best move alone.
        t.principal_variation.clear();
        assert_eq!(arrows(&start, &t).len(), 1);
        // Illegal candidates are left out.
        t.candidates = vec![Candidate {
            mv: e5,
            score_cp: 0,
            reason: String::new(),
        }];
        assert!(candidate_rows(&start, &t).is_empty());
    }

    #[test]
    fn shown_thought_follows_the_view() {
        use crate::model::Opponent;
        use engine::EngineSpec;
        let ab = |level| Opponent {
            engine: EngineSpec::ALPHABETA,
            level,
        };
        let mut s = GameState::watch(ab(2), ab(3), 1);
        let e4 = s.game().position().parse_uci("e2e4").unwrap();
        let mut t = bare(e4, 30, None, 2);
        t.principal_variation = vec![e4];
        let live = bare(Move::NULL, 10, None, 1);
        // Live end, engine to move: the streamed thought (none yet: None).
        assert_eq!(shown_thought(&s, None, false), None);
        let st = shown_thought(&s, Some(&live), false).unwrap();
        assert_eq!(st.source, Source::Live);
        assert_eq!(
            st.heading(),
            "White · alphabeta (level 2) is thinking about move 1"
        );
        // The search is done and the move waits for the delay.
        let st = shown_thought(&s, Some(&t), true).unwrap();
        assert_eq!(st.source, Source::Decided);
        assert_eq!(
            st.heading(),
            "White · alphabeta (level 2) chose 1. e4 (playing shortly)"
        );
        s.apply_ai_move(t.clone()).unwrap();
        // Viewing ply 0: the thought that chose 1. e4.
        s.jump_to(0);
        let st = shown_thought(&s, Some(&live), false).unwrap();
        assert_eq!(st.source, Source::Played);
        assert_eq!(st.thought, t);
        assert_eq!(st.played, Some(e4));
        assert_eq!(
            st.heading(),
            "White · alphabeta (level 2): thought before 1. e4"
        );
        assert_eq!(st.analysis_score, None);
        // A review's analysis of an engine position is shown alongside.
        s.set_analysis(0, bare(e4, 45, None, 5));
        let st = shown_thought(&s, None, false).unwrap();
        assert_eq!(st.source, Source::Played);
        assert_eq!(st.analysis_score.as_deref(), Some("+0.45"));
        // Analysis of a human move.
        let mut p = GameState::new(Color::White, ab(3), 1);
        p.try_move("e2".parse().unwrap(), "e4".parse().unwrap());
        p.set_analysis(0, t.clone());
        p.jump_to(0);
        let st = shown_thought(&p, None, false).unwrap();
        assert_eq!(st.source, Source::Analysis);
        assert_eq!(st.heading(), "Analysis · alphabeta (level 5): before 1. e4");
        // Live end, the engine (Black) to move: its streamed thought.
        p.back_to_live();
        let st = shown_thought(&p, Some(&live), false).unwrap();
        assert_eq!(st.source, Source::Live);
        assert_eq!(st.engine, "alphabeta (level 3)");
        // At the start, the human (White) is to move: nothing to show.
        let h = GameState::new(Color::White, ab(3), 1);
        assert_eq!(shown_thought(&h, Some(&live), false), None);
    }

    #[test]
    fn stats_formatting() {
        assert_eq!(format_count(950), "950");
        assert_eq!(format_count(12_345), "12.3k");
        assert_eq!(format_count(4_560_000), "4.56M");
        assert_eq!(nps(5000, 250), Some(20_000));
        assert_eq!(nps(5000, 0), None);
        assert_eq!(format_ms(850), "850 ms");
        assert_eq!(format_ms(1250), "1.25 s");
    }
}
