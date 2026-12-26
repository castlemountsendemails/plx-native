use super::*;

const GROUND: [f32; 3] = [0.2, 0.3, 0.4];

/// The fade's alpha at each strip edge, top to bottom, with the strips checked to abut as it goes.
fn edge_alphas() -> Vec<(f32, f32)> {
    let mut edges: Vec<(f32, f32)> = Vec::new();
    for (y, h, top, bottom) in fade_strips(GROUND) {
        assert_eq!(&top[..3], &GROUND, "the ground colour at the top edge of the strip at {y}");
        assert_eq!(&bottom[..3], &GROUND, "and at its bottom edge: no grey band through black");
        match edges.last() {
            Some(&(prev_y, prev_a)) => assert_eq!((prev_y, prev_a), (y, top[3]), "strips abut and share their stop"),
            None => edges.push((y, top[3])),
        }
        edges.push((y + h, bottom[3]));
    }
    edges
}

#[test]
fn the_fade_runs_from_opaque_ground_to_clear_in_the_ground_colour() {
    let edges = edge_alphas();
    assert_eq!(edges.first(), Some(&(0.0, 1.0)), "opaque at the very edge");
    assert_eq!(edges.last(), Some(&(FADE_H, 0.0)), "clear at FADE_H down, and nothing drawn past it");
    assert_eq!(FADE_H, 72.0);
    assert!(edges.windows(2).all(|w| w[1].1 <= w[0].1), "it only ever falls");
}

/// **The ramp is eased, not linear**: a straight line from opaque to clear breaks slope at its end,
/// and over saturated art that break reads as a bright band. The first and last strips fall by less
/// than half a linear step, the middle ones by more.
#[test]
fn the_fade_eases_in_and_out_instead_of_ending_in_a_slope_break() {
    let edges = edge_alphas();
    let linear = FADE_STEP / FADE_H;
    let drops: Vec<f32> = edges.windows(2).map(|w| w[0].1 - w[1].1).collect();
    assert_eq!(drops.len(), 12);
    assert!(drops[0] < linear * 0.5 && drops[11] < linear * 0.5, "ends are flat: {drops:?}");
    assert!(drops[5] > linear * 1.3 && drops[6] > linear * 1.3, "the middle is steeper than a line: {drops:?}");
    for (y, a) in &edges {
        let t = y / FADE_H;
        let exact = 1.0 - t * t * (3.0 - 2.0 * t);
        assert!((a - exact).abs() < 1e-6, "the stop at {y} is the smoothstep exactly");
    }
}

#[test]
fn the_fade_paints_abutting_gradient_strips_across_the_page() {
    use crate::popover_glass::tests::declared_all;
    let _g = plx_base::testlock::serial();
    let all = declared_all(|| draw_top_fade(Painter::root(), 1920.0, GROUND, 1.0));
    let rects: Vec<[f32; 4]> = all.iter().filter(|p| p.kind() == "rect").map(|p| p.placed()).collect();
    assert_eq!(rects.len(), 12, "twelve strips of {FADE_STEP}");
    assert!(rects.iter().all(|r| r[0] == 0.0 && r[2] == 1920.0), "each the page's width");
    assert_eq!(rects[0][1], 0.0);
    assert!(rects.windows(2).all(|w| w[1][1] == w[0][1] + w[0][3]), "abutting, no seam");
    let last = rects[11];
    assert_eq!(last[1] + last[3], FADE_H);
}

#[test]
fn a_zero_tuck_draws_nothing() {
    use crate::popover_glass::tests::declared_all;
    let _g = plx_base::testlock::serial();
    let all = declared_all(|| draw_top_fade(Painter::root(), 1920.0, GROUND, 0.0));
    assert!(all.is_empty());
}
