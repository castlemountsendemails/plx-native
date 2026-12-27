//! Home's first shelf keeps the offset it is drawn at while focus leaves it and comes back.

use super::*;
use plx_ui::screen::Focusable;
use super::test_support::World;

const RETURN_FRAMES: u32 = 45;

/// The x the card at `(row, col)` is DRAWN at (its centre: the focus pop grows it about that), if the
/// page places it.
fn card_cx(w: &World, row: usize, col: usize) -> f32 {
    w.bridge.with_home(&w.d, |home, cx, _| {
        let key = home.dev_focus_key::<AppHost>(row, col, cx).expect("the shelf holds the card");
        Focusable::<AppHost>::place(home, &key.elem, cx, At::Drawn).expect("the page places the card").rect.cx()
    }).expect("Home is on top")
}

/// Where focus stands on the shelves, `(shelf, card)`.
fn grid_at(w: &World) -> Option<(usize, usize)> {
    w.bridge.with_home(&w.d, |home, cx, focus| home.grid_position::<AppHost>(focus, cx)).flatten()
}

/// The first shelf walked Right to its eighth card: the shelf holds an offset, and its third card
/// stands where the first one would at rest. Returns that card's drawn centre x.
fn walked_first_shelf(mut w: World) -> (World, f32) {
    for _ in 0..7 {
        w.press(Key::Right);
    }
    assert_eq!(grid_at(&w), Some((0, 7)), "premise: the walk Right reached the eighth card");
    // the scroll spring's tail is long: grade against the offset it LANDS at, not a few pixels short of it
    w.frames(150);
    let rest = card_cx(&w, 0, 2);
    let first = card_cx(&w, 0, 0);
    assert!(first < rest - 400.0, "premise: the shelf holds an offset, so its first card is off to the left of the third ({first} vs {rest})");
    (w, rest)
}

/// Play `key` and `frames` more, grading every frame: the third card of the first shelf is drawn
/// within half a pixel of where it rested. Says what drifted, if anything did.
fn third_card_drift(w: &mut World, key: Key, frames: u32, rest: f32, what: &str) -> Option<String> {
    let mut worst = (0.0f32, 0);
    w.tap(key, 0);
    for n in 0..=frames {
        let off = (card_cx(w, 0, 2) - rest).abs();
        if off > worst.0 {
            worst = (off, n);
        }
        w.step(vec![]);
    }
    (worst.0 > 0.5).then(|| format!("{what}: the first shelf's third card was drawn {:.1} px from where it rested (frame {} of {frames})", worst.0, worst.1))
}

#[test]
fn a_shelf_keeps_its_drawn_offset_when_back_takes_focus_to_the_rail() {
    let (mut w, rest) = walked_first_shelf(World::home_deck("hh-offset-back", 12));
    let mut problems: Vec<String> = Vec::new();
    problems.extend(third_card_drift(&mut w, Key::Back, 60, rest, "BACK to the rail"));
    assert_eq!(w.elem(), Some(plx_screens::home::STRIP_HOME_ELEM), "premise: BACK reached the rail's Home item");
    problems.extend(third_card_drift(&mut w, Key::Right, RETURN_FRAMES, rest, "Right from the rail"));
    if grid_at(&w) != Some((0, 7)) {
        problems.push(format!("Right from the rail landed on {:?}, not the eighth card, which focus left", grid_at(&w)));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
