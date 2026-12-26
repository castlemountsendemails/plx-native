//! **The top fade**: a fade of the page's own ground colour at the top edge of a scrolled long page,
//! so rows leave under it instead of being cut off.
//!
//! Its alpha falls along a smoothstep, not a straight line: a linear ramp breaks slope where it
//! ends, and over saturated poster art that break reads as a bright band at y 72. The UI has no
//! gradient primitive with an eased ramp; [`Painter::rect`] is the two-stop gradient, so the ease is
//! laid the way the hero scrim and the skeleton do it: abutting [`FADE_STEP`] px strips whose stops
//! are the curve at their edges ([`fade_strips`]); the chord error is at most about half a percent of
//! alpha.
//!
//! Pure geometry and colour live here and are tested without a frame; the choice of WHEN to show it
//! (`scroll_chrome`) is owned by the Library (and its Collections page) and the Watchlist.
use crate::{Painter, Rect};

/// Height of the fade at the page's top edge, painted in the ambient ground colour, never black.
pub const FADE_H: f32 = 72.0;
/// Height of one strip of the fade: the knots the smoothstep is sampled at. 72 is twelve of them.
pub const FADE_STEP: f32 = 6.0;

/// The ground's alpha `y` px down the page's top edge: `1 - smoothstep(y / FADE_H)`, opaque at the
/// very edge and clear at [`FADE_H`], with no slope at either end.
fn fade_alpha(y: f32) -> f32 {
    let t = (y / FADE_H).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The fade as abutting strips, top to bottom: `(y, h, top stop, bottom stop)`, every stop the
/// ground colour at [`fade_alpha`] of the strip's edge.
fn fade_strips(ground: [f32; 3]) -> impl Iterator<Item = (f32, f32, [f32; 4], [f32; 4])> {
    let colour = move |y: f32| [ground[0], ground[1], ground[2], fade_alpha(y)];
    (0..(FADE_H / FADE_STEP) as usize).map(move |k| {
        let y = k as f32 * FADE_STEP;
        (y, FADE_STEP, colour(y), colour(y + FADE_STEP))
    })
}

/// The top-edge fade over a `width` wide page, at `alpha` (the tuck: 0 draws nothing).
pub fn draw_top_fade(p: Painter, width: f32, ground: [f32; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let p = p.alpha(alpha);
    for (y, h, top, bottom) in fade_strips(ground) {
        p.rect(Rect::new(0.0, y, width, h), 0.0, top, bottom, 0.0);
    }
}

#[cfg(test)]
#[path = "top_fade_tests.rs"]
mod tests;
