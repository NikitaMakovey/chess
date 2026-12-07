//! The SVG board (click-click and drag-and-drop with pointer events, and
//! the thinking arrows) and the promotion picker.
//!
//! The board is drawn in a `0 0 800 800` view box, 100 units per square.

use chess_core::{Piece, PieceKind, Square};
use leptos::ev::PointerEvent;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::app::AppCtx;
use crate::model::{Action, GameState};
use crate::pieces;
use crate::thinking::{self, Arrow, ArrowKind};

/// Size of one square in view-box units.
const SQ: f64 = 100.0;
/// Pointer travel (view-box units) before a press becomes a drag.
const DRAG_THRESHOLD: f64 = 8.0;
/// Width of the ring around the selected square (view-box units).
const SELECTED_RING: f64 = 9.0;

/// Arrow geometry (view-box units): shaft widths, head length and width.
const BEST_SHAFT: f64 = 15.0;
const THREAT_SHAFT: f64 = 10.0;
const HEAD_LEN: f64 = 34.0;
const HEAD_WIDTH: f64 = 42.0;
/// The tip stops this far before the target square's center.
const TIP_INSET: f64 = 14.0;

/// The shaft (line end points) and head (triangle points) of an arrow
/// between the centers of `from` and `to`.
fn arrow_geometry(arrow: Arrow, flipped: bool) -> ((f64, f64, f64, f64), String) {
    let center = |sq| {
        let (x, y) = square_origin(sq, flipped);
        (x + SQ / 2.0, y + SQ / 2.0)
    };
    let ((x1, y1), (x2, y2)) = (center(arrow.from), center(arrow.to));
    let len = (x2 - x1).hypot(y2 - y1).max(1.0);
    let (ux, uy) = ((x2 - x1) / len, (y2 - y1) / len);
    let (tx, ty) = (x2 - ux * TIP_INSET, y2 - uy * TIP_INSET);
    let (bx, by) = (tx - ux * HEAD_LEN, ty - uy * HEAD_LEN);
    let (px, py) = (-uy * HEAD_WIDTH / 2.0, ux * HEAD_WIDTH / 2.0);
    let head = format!(
        "{tx:.1},{ty:.1} {:.1},{:.1} {:.1},{:.1}",
        bx + px,
        by + py,
        bx - px,
        by - py
    );
    // The shaft starts a little off the piece's center and ends inside the
    // head.
    let start = 18.0_f64.min(len / 4.0);
    (
        (
            x1 + ux * start,
            y1 + uy * start,
            bx + ux * 2.0,
            by + uy * 2.0,
        ),
        head,
    )
}

/// A piece being pressed or dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    from: Square,
    piece: Piece,
    was_selected: bool,
    /// Pointer position in view-box units.
    x: f64,
    y: f64,
    start_x: f64,
    start_y: f64,
    /// True once the pointer moved past [`DRAG_THRESHOLD`].
    active: bool,
}

/// True for light squares (a1 is dark).
fn is_light(sq: Square) -> bool {
    (sq.file() + sq.rank()) % 2 == 1
}

/// Top-left corner (view-box units) of `sq` on the screen.
fn square_origin(sq: Square, flipped: bool) -> (f64, f64) {
    let (col, row) = if flipped {
        (7 - sq.file(), sq.rank())
    } else {
        (sq.file(), 7 - sq.rank())
    };
    (f64::from(col) * SQ, f64::from(row) * SQ)
}

/// The square under view-box point `(x, y)`, if on the board.
fn square_at(x: f64, y: f64, flipped: bool) -> Option<Square> {
    if !(0.0..8.0 * SQ).contains(&x) || !(0.0..8.0 * SQ).contains(&y) {
        return None;
    }
    let (col, row) = ((x / SQ) as u8, (y / SQ) as u8);
    let (file, rank) = if flipped {
        (7 - col, row)
    } else {
        (col, 7 - row)
    };
    Square::from_file_rank(file, rank)
}

/// The pointer position of `ev` in view-box units of the board element
/// that handles it.
fn pointer_point(ev: &PointerEvent) -> Option<(f64, f64)> {
    let el = ev.current_target()?.dyn_into::<web_sys::Element>().ok()?;
    let rect = el.get_bounding_client_rect();
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let x = (f64::from(ev.client_x()) - rect.left()) / rect.width() * 8.0 * SQ;
    let y = (f64::from(ev.client_y()) - rect.top()) / rect.height() * 8.0 * SQ;
    Some((x, y))
}

/// The chess board.
#[component]
pub fn Board() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    let flipped = ctx.flipped;
    let drag = RwSignal::new(None::<Drag>);

    let position = Memo::new(move |_| state.with(GameState::shown_position));
    let pieces = Memo::new(move |_| {
        let pos = position.get();
        Square::all()
            .filter_map(|sq| pos.piece_at(sq).map(|p| (sq, p)))
            .collect::<Vec<_>>()
    });
    let last_move = Memo::new(move |_| state.with(GameState::shown_last_move));
    let check = Memo::new(move |_| state.with(GameState::shown_check_square));
    let selected = Memo::new(move |_| state.with(GameState::selected));
    let targets = Memo::new(move |_| {
        state.with(|s| {
            let pos = s.shown_position();
            s.selected_targets()
                .iter()
                .map(|sq| (sq, pos.piece_at(sq).is_some()))
                .collect::<Vec<_>>()
        })
    });
    let interactive = Memo::new(move |_| state.with(GameState::can_move));
    let human = Memo::new(move |_| state.with(GameState::human));
    // Arrows only where the thinking is shown (Watch mode and review),
    // never as hints during a Play game.
    let arrows = Memo::new(move |_| {
        ctx.shown.with(|shown| {
            shown
                .as_ref()
                .map(|st| thinking::arrows(&st.position, &st.thought))
                .unwrap_or_default()
        })
    });

    let on_down = move |ev: PointerEvent| {
        if !ev.is_primary() || ev.button() != 0 {
            return;
        }
        let Some((x, y)) = pointer_point(&ev) else {
            return;
        };
        let flip = flipped.get_untracked();
        let Some(sq) = square_at(x, y, flip) else {
            return;
        };
        ev.prevent_default();
        let action = state.try_update(|s| s.press(sq)).unwrap_or(Action::None);
        if let Action::Selected {
            square,
            was_selected,
        } = action
        {
            let Some(piece) = position.get_untracked().piece_at(square) else {
                return;
            };
            if let Some(el) = ev
                .current_target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            {
                // Keep receiving moves/ups even outside the board.
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
            drag.set(Some(Drag {
                from: square,
                piece,
                was_selected,
                x,
                y,
                start_x: x,
                start_y: y,
                active: false,
            }));
        }
        ctx.after(action);
    };
    let on_move = move |ev: PointerEvent| {
        if drag.with_untracked(Option::is_none) {
            return;
        }
        let Some((x, y)) = pointer_point(&ev) else {
            return;
        };
        drag.update(|d| {
            if let Some(d) = d {
                d.x = x;
                d.y = y;
                d.active |= (x - d.start_x).hypot(y - d.start_y) > DRAG_THRESHOLD;
            }
        });
    };
    let on_up = move |ev: PointerEvent| {
        let Some(d) = drag.get_untracked() else {
            return;
        };
        drag.set(None);
        let to = pointer_point(&ev).and_then(|(x, y)| square_at(x, y, flipped.get_untracked()));
        let action = state
            .try_update(|s| s.release(d.from, to, d.active, d.was_selected))
            .unwrap_or(Action::None);
        ctx.after(action);
    };
    let on_cancel = move |_: PointerEvent| drag.set(None);

    // Static squares.
    let squares = Square::all()
        .map(|sq| {
            let class = if is_light(sq) { "sq light" } else { "sq dark" };
            view! {
                <rect
                    class=class
                    x=move || square_origin(sq, flipped.get()).0
                    y=move || square_origin(sq, flipped.get()).1
                    width=SQ
                    height=SQ
                />
            }
        })
        .collect_view();

    // Coordinates: files along the bottom edge, ranks along the left edge.
    let coords = (0..8u8)
        .map(|i| {
            let file_label = move || {
                let file = if flipped.get() { 7 - i } else { i };
                char::from(b'a' + file).to_string()
            };
            let rank_label = move || {
                let rank = if flipped.get() { i + 1 } else { 8 - i };
                rank.to_string()
            };
            // Bottom row square of column i is dark when i is even.
            let file_class = if i % 2 == 0 {
                "coord on-dark"
            } else {
                "coord on-light"
            };
            let rank_class = if i % 2 == 0 {
                "coord on-light"
            } else {
                "coord on-dark"
            };
            let edge = f64::from(i) * SQ;
            view! {
                <text class=file_class x=edge + SQ - 6.0 y=8.0 * SQ - 7.0 text-anchor="end">
                    {file_label}
                </text>
                <text class=rank_class x=6.0 y=edge + 20.0>
                    {rank_label}
                </text>
            }
        })
        .collect_view();

    let highlight = move |sq: Square, class: &'static str| {
        let (x, y) = square_origin(sq, flipped.get());
        // Highlights are tinted per square color so they stay clear on both.
        let tone = if is_light(sq) { "on-light" } else { "on-dark" };
        view! { <rect class=format!("{class} {tone}") x=x y=y width=SQ height=SQ /> }
    };

    view! {
        <svg
            class="board"
            class:interactive=move || interactive.get()
            class:history=move || !state.with(GameState::is_live)
            viewBox="0 0 800 800"
            role="img"
            aria-label=move || {
                let side = if flipped.get() { "Black" } else { "White" };
                format!("Chess board, {side} at the bottom")
            }
            on:pointerdown=on_down
            on:pointermove=on_move
            on:pointerup=on_up
            on:pointercancel=on_cancel
            on:lostpointercapture=on_cancel
        >
            <defs>
                <radialGradient id="check-glow">
                    <stop offset="0%" stop-color="var(--check)" stop-opacity="0.95" />
                    <stop offset="45%" stop-color="var(--check)" stop-opacity="0.55" />
                    <stop offset="100%" stop-color="var(--check)" stop-opacity="0" />
                </radialGradient>
            </defs>
            <g class="squares">{squares}</g>
            <g class="highlights">
                {move || last_move.get().map(|m| view! {
                    {highlight(m.from(), "hl last")}
                    {highlight(m.to(), "hl last")}
                })}
                {move || selected.get().map(|sq| {
                    // A ring inside the square, so the selection never looks
                    // like the (filled) last-move highlight.
                    let (x, y) = square_origin(sq, flipped.get());
                    let tone = if is_light(sq) { "on-light" } else { "on-dark" };
                    let inset = SELECTED_RING / 2.0;
                    view! {
                        <rect
                            class=format!("hl selected {tone}")
                            x=x + inset
                            y=y + inset
                            width=SQ - SELECTED_RING
                            height=SQ - SELECTED_RING
                            stroke-width=SELECTED_RING
                        />
                    }
                })}
                {move || check.get().map(|sq| highlight(sq, "hl check"))}
                {move || {
                    drag.get()
                        .filter(|d| d.active)
                        .and_then(|d| square_at(d.x, d.y, flipped.get()))
                        .filter(|sq| targets.with(|t| t.iter().any(|(t, _)| t == sq)))
                        .map(|sq| highlight(sq, "hl hover"))
                }}
            </g>
            <g class="coords" aria-hidden="true">{coords}</g>
            <g class="pieces">
                <For
                    each=move || pieces.get()
                    key=|&(sq, p)| (sq.index(), p.to_char())
                    children=move |(sq, piece)| {
                        let dragging = move || {
                            drag.with(|d| d.is_some_and(|d| d.active && d.from == sq))
                        };
                        view! {
                            <image
                                class="piece"
                                class:own=move || Some(piece.color) == human.get()
                                class:lifted=dragging
                                href=pieces::href(piece)
                                x=move || square_origin(sq, flipped.get()).0
                                y=move || square_origin(sq, flipped.get()).1
                                width=SQ
                                height=SQ
                            />
                        }
                    }
                />
            </g>
            <g class="targets" aria-hidden="true">
                <For
                    each=move || targets.get()
                    key=|&(sq, capture)| (sq.index(), capture)
                    children=move |(sq, capture)| {
                        let cx = move || square_origin(sq, flipped.get()).0 + SQ / 2.0;
                        let cy = move || square_origin(sq, flipped.get()).1 + SQ / 2.0;
                        if capture {
                            view! { <circle class="target capture" cx=cx cy=cy r=44 /> }
                                .into_any()
                        } else {
                            view! { <circle class="target" cx=cx cy=cy r=15 /> }.into_any()
                        }
                    }
                />
            </g>
            <g class="arrows" aria-hidden="true">
                <For
                    each=move || arrows.get()
                    key=|a| *a
                    children=move |arrow| {
                        let class = match arrow.kind {
                            ArrowKind::Best(chess_core::Color::White) => "arrow best white",
                            ArrowKind::Best(chess_core::Color::Black) => "arrow best black",
                            ArrowKind::Threat => "arrow threat",
                        };
                        let shaft = if arrow.kind == ArrowKind::Threat {
                            THREAT_SHAFT
                        } else {
                            BEST_SHAFT
                        };
                        let geometry = move || arrow_geometry(arrow, flipped.get());
                        view! {
                            <g class=class>
                                <line
                                    x1=move || geometry().0.0
                                    y1=move || geometry().0.1
                                    x2=move || geometry().0.2
                                    y2=move || geometry().0.3
                                    stroke-width=shaft
                                />
                                <polygon points=move || geometry().1 />
                            </g>
                        }
                    }
                />
            </g>
            {move || drag.get().filter(|d| d.active).map(|d| view! {
                <image
                    class="piece dragged"
                    href=pieces::href(d.piece)
                    x=d.x - SQ / 2.0
                    y=d.y - SQ / 2.0
                    width=SQ
                    height=SQ
                />
            })}
        </svg>
    }
}

/// The four promotion choices over the board while a promotion waits.
#[component]
pub fn PromotionPicker() -> impl IntoView {
    let ctx = AppCtx::get();
    let state = ctx.state;
    move || {
        let (pending, color) = state.with(|s| (s.promotion(), s.game().position().side_to_move()));
        pending?;
        let choices = [
            (PieceKind::Queen, "Queen"),
            (PieceKind::Rook, "Rook"),
            (PieceKind::Bishop, "Bishop"),
            (PieceKind::Knight, "Knight"),
        ]
        .map(|(kind, name)| {
            // The first choice (Queen) takes the focus when the dialog opens.
            let focus_ref = NodeRef::<leptos::html::Button>::new();
            if kind == PieceKind::Queen {
                focus_ref.on_load(|el| {
                    let _ = el.focus();
                });
            }
            view! {
                <button
                    type="button"
                    node_ref=focus_ref
                    class="promo-choice"
                    aria-label=format!("Promote to {name}")
                    title=name
                    on:click=move |_| {
                        let action = state
                            .try_update(|s| s.choose_promotion(kind))
                            .unwrap_or(Action::None);
                        ctx.after(action);
                    }
                >
                    <img src=pieces::href(Piece::new(color, kind)) alt="" />
                </button>
            }
        });
        Some(view! {
            <div class="promo-backdrop" on:click=move |_| state.update(GameState::cancel_promotion)>
                <div
                    class="promo"
                    role="dialog"
                    aria-modal="true"
                    aria-label="Choose a promotion piece"
                    on:click=|ev| ev.stop_propagation()
                >
                    <p>"Promote to"</p>
                    <div class="promo-choices">{choices.into_iter().collect_view()}</div>
                    <button
                        type="button"
                        class="ghost"
                        on:click=move |_| state.update(GameState::cancel_promotion)
                    >
                        "Cancel"
                    </button>
                </div>
            </div>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_geometry_round_trips() {
        for flipped in [false, true] {
            for sq in Square::all() {
                let (x, y) = square_origin(sq, flipped);
                assert_eq!(square_at(x + 50.0, y + 50.0, flipped), Some(sq));
            }
        }
        assert_eq!(square_origin(Square::A1, false), (0.0, 700.0));
        assert_eq!(square_origin(Square::A1, true), (700.0, 0.0));
        assert_eq!(square_at(-1.0, 10.0, false), None);
        assert_eq!(square_at(10.0, 800.0, false), None);
    }

    #[test]
    fn arrow_points_from_center_to_target_and_follows_flip() {
        let arrow = Arrow {
            from: "e2".parse().unwrap(),
            to: "e4".parse().unwrap(),
            kind: ArrowKind::Threat,
        };
        let ((x1, y1, x2, y2), head) = arrow_geometry(arrow, false);
        // e2's center is (450, 650); e4's is (450, 450).
        assert_eq!(x1, 450.0);
        assert!(y1 < 650.0 && y1 > 600.0);
        assert_eq!(x2, 450.0);
        assert!(y2 > 450.0 + TIP_INSET + HEAD_LEN - 3.0);
        assert!(head.starts_with(&format!("450.0,{:.1}", 450.0 + TIP_INSET)));
        let ((fx1, fy1, ..), _) = arrow_geometry(arrow, true);
        // Flipped: e2 is at (350, 150) and the arrow points down.
        assert_eq!(fx1, 350.0);
        assert!(fy1 > 150.0);
    }
}
