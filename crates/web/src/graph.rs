//! The eval graph: the eval of every ply from White's point of view
//! (see [`crate::review`]), the shown ply, big swings and mistake marks.
//! The y axis spans ±10 pawns (mates on the edge) on the usual
//! winning-chances scale, so small advantages remain visible.
//! Click anywhere to jump to the nearest ply.
//!
//! Drawn in a `0 0 1000 200` view box stretched to the element
//! (`preserveAspectRatio="none"`); strokes and dots use
//! `vector-effect: non-scaling-stroke`, so they keep their size.

use chess_core::Color;
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::app::AppCtx;
use crate::review::{self, EVAL_CLAMP_CP, EvalPoint, Judgement, SideSummary};
use crate::thinking;

/// View-box width and height.
const W: f64 = 1000.0;
const H: f64 = 200.0;
/// Vertical padding so the edge (±10, mates) stays visible.
const PAD: f64 = 10.0;
/// The x axis spans at least this many plies, so short games do not
/// stretch.
const MIN_PLIES: usize = 40;

/// Plies spanned by the x axis for a series of `points` points.
fn span(points: usize) -> usize {
    points.saturating_sub(1).max(MIN_PLIES)
}

/// x of ply `ply`.
fn x_of(ply: usize, span: usize) -> f64 {
    ply as f64 / span as f64 * W
}

/// The winning-chances curve (as on lichess) used for the y axis, so
/// that the usual ±0..3 pawns stay readable next to ±10.
fn chances(cp: f64) -> f64 {
    2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0
}

/// y of an eval (White up): clamped to ±10 pawns, which sit on the edges;
/// in between, scaled by winning chances.
fn y_of(cp: i32) -> f64 {
    let edge = f64::from(EVAL_CLAMP_CP);
    let v = chances(f64::from(cp.clamp(-EVAL_CLAMP_CP, EVAL_CLAMP_CP))) / chances(edge);
    H / 2.0 - v * (H / 2.0 - PAD)
}

/// The ply nearest to a click at `fraction` (0..=1) of the width, clamped
/// to the plies that exist (`last`).
fn ply_at(fraction: f64, span: usize, last: usize) -> usize {
    let ply = (fraction.clamp(0.0, 1.0) * span as f64).round() as usize;
    ply.min(last)
}

/// The runs of consecutive plies with an eval, as `(ply, eval)` lists.
fn runs(series: &[Option<EvalPoint>]) -> Vec<Vec<(usize, EvalPoint)>> {
    let mut out: Vec<Vec<(usize, EvalPoint)>> = Vec::new();
    let mut current = Vec::new();
    for (ply, point) in series.iter().enumerate() {
        match point {
            Some(p) => current.push((ply, *p)),
            None if !current.is_empty() => out.push(core::mem::take(&mut current)),
            None => {}
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// The SVG path of the eval line and of the area between it and the
/// center line, for every run of the series.
fn paths(series: &[Option<EvalPoint>]) -> (String, String) {
    let span = span(series.len());
    let mut line = String::new();
    let mut area = String::new();
    for run in runs(series) {
        let pts: Vec<(f64, f64)> = run
            .iter()
            .map(|&(ply, p)| (x_of(ply, span), y_of(p.cp)))
            .collect();
        let Some((&(x0, _), &(xn, _))) = pts.first().zip(pts.last()) else {
            continue;
        };
        for (i, (x, y)) in pts.iter().enumerate() {
            line.push_str(&format!("{}{x:.1} {y:.1} ", if i == 0 { 'M' } else { 'L' }));
        }
        if let [(x, y)] = pts[..] {
            // A lone point: a zero-length segment, drawn as a dot by the
            // round line cap.
            line.push_str(&format!("L{x:.1} {y:.1} "));
        }
        area.push_str(&format!("M{x0:.1} {:.1} ", H / 2.0));
        for (x, y) in &pts {
            area.push_str(&format!("L{x:.1} {y:.1} "));
        }
        area.push_str(&format!("L{xn:.1} {:.1} Z ", H / 2.0));
    }
    (line.trim_end().to_owned(), area.trim_end().to_owned())
}

/// A dot on the graph.
#[derive(Clone, Debug, PartialEq)]
struct Dot {
    ply: usize,
    x: f64,
    y: f64,
    class: &'static str,
    title: String,
}

/// The swing rings and mistake dots. A mistake is drawn at the ply after
/// the move (where the eval dropped).
fn dots(
    series: &[Option<EvalPoint>],
    judgements: &[Option<Judgement>],
    sans: &[String],
    first: Color,
) -> Vec<Dot> {
    let span = span(series.len());
    let at = |ply: usize| series.get(ply).copied().flatten();
    let label = |mv: usize| {
        let number = (mv + usize::from(first == Color::Black)) / 2 + 1;
        let dots = if mv.is_multiple_of(2) == (first == Color::White) {
            "."
        } else {
            "..."
        };
        format!("{number}{dots} {}", sans.get(mv).map_or("", String::as_str))
    };
    let mut out: Vec<Dot> = review::swings(series)
        .into_iter()
        .filter_map(|ply| {
            let p = at(ply)?;
            Some(Dot {
                ply,
                x: x_of(ply, span),
                y: y_of(p.cp),
                class: "swing",
                title: format!("Big swing after {}", label(ply - 1)),
            })
        })
        .collect();
    out.extend(judgements.iter().enumerate().filter_map(|(mv, j)| {
        let j = (*j)?;
        let p = at(mv + 1)?;
        Some(Dot {
            ply: mv + 1,
            x: x_of(mv + 1, span),
            y: y_of(p.cp),
            class: j.name(),
            title: format!("{}{} ({})", label(mv), j.symbol(), j.name()),
        })
    }));
    out
}

/// One side's counts, e.g. `"1 inaccuracy · 0 mistakes · 2 blunders"`.
fn summary_text(s: SideSummary) -> String {
    let count = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    format!(
        "{} · {} · {}",
        count(s.inaccuracies, "inaccuracy", "inaccuracies"),
        count(s.mistakes, "mistake", "mistakes"),
        count(s.blunders, "blunder", "blunders")
    )
}

/// The eval graph and the per-side mistake summary.
#[component]
pub fn EvalGraph() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let (series, judgements, shown, sans) = (ctx.series, ctx.judgements, ctx.shown_ply, ctx.sans);
    let first = Memo::new(move |_| state.with(|s| s.game().start_position().side_to_move()));
    let geometry = Memo::new(move |_| series.with(|s| paths(s)));
    let marks = Memo::new(move |_| {
        series.with(|s| judgements.with(|j| sans.with(|sans| dots(s, j, sans, first.get()))))
    });
    // Fewer than two evals: nothing to draw a line through (random movers
    // until the analysis catches up, or a game just started).
    let sparse = Memo::new(move |_| series.with(|s| s.iter().flatten().count() < 2));
    let summary = Memo::new(move |_| judgements.with(|j| review::summarize(j, first.get())));
    let names = move |c: Color| state.with(|s| s.player(c).label());

    let on_click = move |ev: MouseEvent| {
        let Some(el) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };
        let rect = el.get_bounding_client_rect();
        if rect.width() <= 0.0 {
            return;
        }
        let fraction = (f64::from(ev.client_x()) - rect.left()) / rect.width();
        let (span, last) = series.with_untracked(|s| (span(s.len()), s.len().saturating_sub(1)));
        let ply = ply_at(fraction, span, last);
        state.update(|s| s.jump_to(ply));
    };
    let cursor_x = move || series.with(|s| x_of(shown.get(), span(s.len())));

    view! {
        <div class="graph">
            <div class="graph-head">
                <h2>"Evaluation"</h2>
                <span class="legend">
                    <span><span class="key swing"></span>"big swing"</span>
                    <span><span class="key inaccuracy"></span>"?! inaccuracy"</span>
                    <span><span class="key mistake"></span>"? mistake"</span>
                    <span><span class="key blunder"></span>"?? blunder"</span>
                </span>
            </div>
            <div class="graph-plot" on:click=on_click title="Click to jump to a move">
                <span class="axis top" aria-hidden="true">"+10"</span>
                <span class="axis bottom" aria-hidden="true">"−10"</span>
                <Show when=move || sparse.get()>
                    <span class="graph-empty">"No evaluations yet"</span>
                </Show>
                <svg
                    viewBox=format!("0 0 {W} {H}")
                    preserveAspectRatio="none"
                    role="img"
                    aria-label="Evaluation over the game, White's advantage up"
                >
                    <defs>
                        <clipPath id="graph-top">
                            <rect x="0" y="0" width=W height=H / 2.0 />
                        </clipPath>
                        <clipPath id="graph-bottom">
                            <rect x="0" y=H / 2.0 width=W height=H / 2.0 />
                        </clipPath>
                    </defs>
                    <path class="area white" clip-path="url(#graph-top)" d=move || geometry.get().1 />
                    <path class="area black" clip-path="url(#graph-bottom)" d=move || geometry.get().1 />
                    <line class="center" x1="0" y1=H / 2.0 x2=W y2=H / 2.0 />
                    <path class="eval-line" d=move || geometry.get().0 />
                    <line class="cursor" x1=cursor_x y1="0" x2=cursor_x y2=H />
                    <For
                        each=move || marks.get()
                        // Positions change as the game grows: key on them too.
                        key=|d| (d.ply, d.class, d.x.to_bits(), d.y.to_bits())
                        children=move |d| {
                            view! {
                                <line class=format!("dot {}", d.class) x1=d.x y1=d.y x2=d.x y2=d.y>
                                    <title>{d.title}</title>
                                </line>
                            }
                        }
                    />
                </svg>
            </div>
            <p class="graph-summary">
                {move || {
                    let s = summary.get();
                    [Color::White, Color::Black]
                        .map(|c| view! {
                            <span>
                                <strong>{thinking::side_name(c)}" · "{names(c)}</strong>
                                ": "{summary_text(s[c.index()])}
                            </span>
                        })
                        .collect_view()
                }}
            </p>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(cp: i32) -> Option<EvalPoint> {
        Some(EvalPoint { cp, mate: false })
    }

    #[test]
    fn scales() {
        assert_eq!(span(3), MIN_PLIES);
        assert_eq!(span(101), 100);
        assert_eq!(x_of(50, 100), 500.0);
        assert_eq!(y_of(0), 100.0);
        assert!((y_of(1000) - PAD).abs() < 1e-9);
        assert!((y_of(-5000) - (H - PAD)).abs() < 1e-9);
        // +1 pawn is well off the center line; symmetric for Black.
        assert!(y_of(100) < 85.0);
        assert!((y_of(100) + y_of(-100) - H).abs() < 1e-9);
        assert_eq!(ply_at(0.5, 100, 100), 50);
        assert_eq!(ply_at(0.504, 100, 100), 50);
        assert_eq!(ply_at(0.9, 40, 10), 10, "clamped to the last ply");
        assert_eq!(ply_at(-1.0, 40, 10), 0);
    }

    #[test]
    fn gaps_split_the_line() {
        let series = [pt(0), pt(100), None, pt(-100), None];
        assert_eq!(runs(&series).len(), 2);
        let (line, area) = paths(&series);
        let y = y_of(100);
        let y2 = y_of(-100);
        assert_eq!(
            line,
            format!("M0.0 100.0 L25.0 {y:.1} M75.0 {y2:.1} L75.0 {y2:.1}")
        );
        assert!(area.starts_with(&format!("M0.0 100.0 L0.0 100.0 L25.0 {y:.1} L25.0 100.0 Z")));
        assert_eq!(paths(&[None, None]), (String::new(), String::new()));
        // A lone point is drawn as a dot (a zero-length segment).
        let (line, _) = paths(&[None, pt(0), None]);
        assert_eq!(line, "M25.0 100.0 L25.0 100.0");
    }

    #[test]
    fn dots_mark_swings_and_mistakes() {
        let series = [pt(0), pt(-200), pt(-180)];
        let judgements = review::judgements(&series, Color::White);
        let sans = vec!["e4".to_owned(), "e5".to_owned()];
        let d = dots(&series, &judgements, &sans, Color::White);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].class, "swing");
        assert_eq!(d[0].ply, 1);
        assert_eq!(d[1].class, "mistake");
        assert_eq!(d[1].title, "1. e4? (mistake)");
        // Black starts: move 0 is "1... e5".
        let d = dots(&series, &judgements, &sans, Color::Black);
        assert_eq!(d[1].title, "1... e4? (mistake)");
    }

    #[test]
    fn summary_wording() {
        let s = SideSummary {
            inaccuracies: 2,
            mistakes: 1,
            blunders: 0,
        };
        assert_eq!(summary_text(s), "2 inaccuracies · 1 mistake · 0 blunders");
        let one = SideSummary {
            inaccuracies: 1,
            ..s
        };
        assert_eq!(summary_text(one), "1 inaccuracy · 1 mistake · 0 blunders");
    }
}
