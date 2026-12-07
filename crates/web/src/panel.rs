//! The thinking panel: what the engine thought about the shown position
//! (see [`crate::thinking`] for the content and [`crate::model`] for which
//! thought is shown).

use engine::Thought;
use leptos::prelude::*;

use crate::app::{AppCtx, Mode};
use crate::model::{ANALYSIS_ENGINE, Status};
use crate::thinking::{self, ShownThought, Source};

/// Breakdown bars span at least this many centipawns each way, so small
/// terms do not look huge when every term is small.
const MIN_TERM_SCALE_CP: i32 = 100;

/// Centipawns as signed pawns with two decimals (`+0.35`, `-1.20`,
/// `0.00`).
fn pawns(cp: i32) -> String {
    if cp == 0 {
        "0.00".to_owned()
    } else {
        format!("{:+.2}", f64::from(cp) / 100.0)
    }
}

/// The thinking panel.
#[component]
pub fn ThinkingPanel() -> impl IntoView {
    let ctx = AppCtx::get();
    let shown = ctx.shown;
    move || match shown.get() {
        Some(st) => thought_view(st).into_any(),
        None => empty_view(ctx).into_any(),
    }
}

/// The panel when there is no thinking for the shown ply.
fn empty_view(ctx: AppCtx) -> impl IntoView {
    let (status, live, ply, total, side) = ctx.state.with(|s| {
        (
            s.status(),
            s.is_live(),
            s.shown_ply(),
            s.game().ply_count(),
            s.game().position().side_to_move(),
        )
    });
    let analysing = ctx.analysis.with(|a| a.running);
    let text = if live && status == Status::AiToMove && ctx.mode.get() == Mode::Watch {
        if ctx
            .watch
            .with(|w| w.is_running() || w.phase() != crate::watch::Phase::Idle)
        {
            format!("{} is starting to think…", thinking::side_name(side))
        } else {
            format!(
                "Paused. Press Play, or Step to let {} think and play one move.",
                thinking::side_name(side)
            )
        }
    } else if ply == total && status.is_over() {
        "The game is over: no move was played from this position.".to_owned()
    } else if analysing {
        "Analysing this position…".to_owned()
    } else {
        "No thinking was recorded for this position.".to_owned()
    };
    view! {
        <section class="thinking empty" aria-label="Thinking">
            <p>{text}</p>
        </section>
    }
}

/// The panel for one thought.
fn thought_view(st: ShownThought) -> impl IntoView {
    let side = st.side();
    let t = &st.thought;
    let heading = st.heading();
    let badge = match st.source {
        Source::Live => Some(("live", "Live")),
        Source::Analysis => Some(("analysis", "Analysis")),
        Source::Played | Source::Decided => None,
    };
    let has_eval = !(t.depth == 0 && t.mate_in.is_none());
    let score = if has_eval {
        thinking::score_text(t.score_cp, t.mate_in, side)
    } else {
        "–".to_owned()
    };
    let verdict = if has_eval {
        thinking::verdict(t, side)
    } else {
        "No evaluation (random mover)".to_owned()
    };
    let share = thinking::white_share(t, side);
    let pv = thinking::line_san(&st.position, &t.principal_variation);
    let candidates = thinking::candidate_rows(&st.position, t);
    // MCTS rows show visit shares (proven mates keep their score).
    let column_note = if candidates.iter().any(|c| c.score.ends_with('%')) {
        "(% = share of the MCTS visits; scores from White's view)"
    } else {
        "(scores from White's view)"
    };
    let live = st.source == Source::Live;
    let summary = t.summary.clone();
    let analysis_score = st.analysis_score.clone();
    // The big score and the candidate scores are from White's view; the
    // engine's own words (summary, reasons, about the opponent) speak for
    // the side to move. Say so when that is Black.
    let pov_note = (side == chess_core::Color::Black).then_some(
        "Scores are from White's view; numbers in the engine's own words are from Black's view.",
    );
    let breakdown = breakdown_view(t);
    let opponent_read = t.opponent_read.clone().unwrap_or_else(|| "–".to_owned());
    let (depth, nodes, time) = (
        t.depth,
        thinking::format_count(t.nodes),
        thinking::format_ms(t.time_ms),
    );
    let nps = thinking::nps(t.nodes, t.time_ms)
        .map(|n| format!("{}/s", thinking::format_count(n)))
        .unwrap_or_else(|| "–".to_owned());

    view! {
        <section class="thinking" aria-label="Thinking">
            <header class="thinking-head">
                <h2>{heading}</h2>
                {badge.map(|(class, label)| view! {
                    <span class=format!("badge {class}")>{label}</span>
                })}
            </header>
            {(!summary.is_empty()).then(|| view! { <p class="summary">{summary}</p> })}
            {pov_note.map(|note| view! { <p class="pov-note">{note}</p> })}

            <div class="eval">
                <span class="eval-score" title="From White's view">{score}</span>
                <span class="eval-verdict">{verdict}</span>
            </div>
            {analysis_score.map(|score| view! {
                <p class="eval-analysis">
                    {format!("Review analysis · {}: {score}", ANALYSIS_ENGINE.label())}
                </p>
            })}
            <div
                class="eval-bar"
                role="img"
                aria-label=format!("Eval bar: White {:.0}%", share * 100.0)
            >
                <div class="eval-bar-white" style=format!("width: {:.1}%", share * 100.0)></div>
            </div>

            {breakdown}

            <h3>"Candidates " <span class="muted small">{column_note}</span></h3>
            {if candidates.is_empty() {
                let note = if live {
                    "Listed when the search finishes."
                } else {
                    "No candidates (a single legal move, or no search)."
                };
                view! { <p class="muted">{note}</p> }.into_any()
            } else {
                view! {
                    <ul class="candidates">
                        {candidates
                            .into_iter()
                            .map(|c| {
                                let (mark, class, label) = if c.chosen {
                                    ("✔", "chosen", "chosen")
                                } else {
                                    ("✗", "rejected", "rejected")
                                };
                                view! {
                                    <li class=class>
                                        <span class="cand-mark" aria-label=label>{mark}</span>
                                        <span class="cand-san">{c.san}</span>
                                        <span class="cand-score" title=c.score_title>{c.score}</span>
                                        <span class="cand-reason">{c.reason}</span>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
                .into_any()
            }}

            <h3>"Expected line"</h3>
            <p class="pv">{if pv.is_empty() { "–".to_owned() } else { pv }}</p>

            <h3>"About the opponent"</h3>
            <p class="opponent-read">{opponent_read}</p>

            <dl class="stats">
                <div><dt>"Depth"</dt><dd>{depth}</dd></div>
                <div><dt>"Nodes"</dt><dd>{nodes}</dd></div>
                <div><dt>"Time"</dt><dd>{time}</dd></div>
                <div><dt>"Speed"</dt><dd>{nps}</dd></div>
            </dl>
        </section>
    }
}

/// One diverging bar per evaluation term: White's advantage to the right,
/// Black's to the left, scaled to the largest term.
fn breakdown_view(t: &Thought) -> impl IntoView + use<> {
    if t.eval_breakdown.is_empty() {
        return None;
    }
    let scale = t
        .eval_breakdown
        .iter()
        .map(|term| (term.white - term.black).abs())
        .max()
        .unwrap_or(0)
        .max(MIN_TERM_SCALE_CP);
    let rows = t
        .eval_breakdown
        .iter()
        .map(|term| {
            let net = term.white - term.black;
            let width = f64::from(net.abs()) / f64::from(scale) * 50.0;
            let (class, style) = if net >= 0 {
                ("term-fill white", format!("left: 50%; width: {width:.1}%"))
            } else {
                ("term-fill black", format!("right: 50%; width: {width:.1}%"))
            };
            let net_class = match net {
                n if n > 0 => "term-net pos",
                n if n < 0 => "term-net neg",
                _ => "term-net",
            };
            let title = format!(
                "{}: White {}, Black {} (net {} for White)",
                term.name,
                pawns(term.white),
                pawns(term.black),
                pawns(net)
            );
            view! {
                <li title=title.clone() aria-label=title>
                    <span class="term-name">{term.name.clone()}</span>
                    <span class="term-bar" aria-hidden="true">
                        <span class=class style=style></span>
                    </span>
                    <span class=net_class>{pawns(net)}</span>
                </li>
            }
        })
        .collect_view();
    Some(view! {
        <h3>"Evaluation breakdown " <span class="muted small">"(static, White − Black)"</span></h3>
        <ul class="breakdown">{rows}</ul>
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawn_formatting() {
        assert_eq!(pawns(0), "0.00");
        assert_eq!(pawns(35), "+0.35");
        assert_eq!(pawns(-120), "-1.20");
    }
}
