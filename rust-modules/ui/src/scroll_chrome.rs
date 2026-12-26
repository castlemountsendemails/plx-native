//! **What a scrolled card page does with the chrome around it** — ONE rule for the pages that
//! scroll a long grid under the tucking top chrome (the Library, its Collections page, the
//! Watchlist): the chrome tucks away once the first row has gone, a fade of the page's ground takes
//! the top edge.
//!
//! **Home keeps its chrome and uses only the spatial half.** Its tab bar and profile chip are the
//! landing page's navigation, so Home owns no [`Handoff`] and never tucks ; its shelf headings ride the page under the shown chrome and fade by where they stand,
//! through [`clearance_under_shown_chrome`], the very rule a Handoff's [`clearance`](Handoff::clearance)
//! is at tuck 0. A page whose chrome DOES tuck owns the state below.
//!
//! **A clock, not the scroll's position.** [`Handoff`] is a small state a page owns and steps once
//! a frame. It used to be two pure functions of the scroll position, which made the handoff exactly
//! as fast as the exponential scroll spring happens to be: 5 frames to leave and 2 to return, 2 each
//! under key repeat. Now:
//!
//! - **The state is decided on the key frame, from the scroll TARGET** ([`Handoff::step`]): tucked
//!   once the target reaches [`TUCK_AT`] short of the first row's pitch, shown again once it falls
//!   to [`UNTUCK_AT`] short of it. The gap between the two is the hysteresis, so a target hovering
//!   at the threshold cannot flap the chrome. The scroll spring is no longer in the loop: it moves
//!   the page, the clock moves the chrome.
//! - **The chrome runs on one fixed clock**, the shared swap clock's two durations
//!   ([`OUT_MS`](crate::xfade::OUT_MS), [`IN_MS`](crate::xfade::IN_MS)): at 60 Hz 5 frames out and
//!   9 in, each starting on the key frame.
//! - **A reversal reverses from where the alpha is**: it is a value, not a phase, so a flip
//!   mid-way takes a chrome that is partway out back in without restarting a ramp.
//! - **A jump, a restore or a first arrival does not play it.** When the decision changes on a
//!   frame the scroll is already AT its target (`scroll.jump`: a saved viewport, a page arriving
//!   deep), the alpha snaps to its destination. Only a glide plays the clock.
//!
//! **Why the shared swap clock's constants and not [`crate::xfade::Xfade`] itself.** That fader
//! commits a content swap, so it parks one frame at the floor (`Hold`) and hands out a smoothstepped
//! alpha. The handoff has nothing to commit, so it shares the two durations and the millisecond ramp
//! and its alpha stays linear, with no hold.
//!
//! **A row that rides the page keeps out of the band the chrome is drawn in** ([`Handoff::clearance`]).
//! The chrome returns on the clock above, decided on the key frame, but a page's header row rides the
//! scroll spring, which is still gliding home for a dozen frames after the chrome is whole: the
//! profile chip was painted over the Watchlist's title, and over the Library's first pill, while the
//! row passed through y 62..122 (design review F3). The row cannot wait for the chrome (it rides the
//! page) and the chrome must not wait for the row (the clock above), so the row is faded by where it
//! stands: whole once its top is [`CLEARANCE_RAMP`] below the bottom edge of the chrome AS DRAWN
//! (the band's resting bottom, [`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM), less the lift
//! the tuck has put on it, [`chrome_lift`]), gone where it would touch it. The edge is a value
//! of the drawn chrome, not a state, so a page whose row is not scaled by the chrome's own alpha (the
//! Library's) meets no pop when the chrome finishes leaving: the edge has lifted off the row by then.
//! This is a spatial rule and not a second timeline: it has no clock, no state and no say in when
//! the chrome is shown.
//!
//! A resting page asks for no further frames ([`Handoff::step`] reports motion only while the alpha
//! is on its way). The pixels are [`crate::top_fade`]; this file
//! owns WHEN and WHAT.
//!
//! The module lives here, not in `plx_screens`, because a screen family may not name a sibling
//! module of the crate (`ci/check-deps.sh`, "sibling").
use plx_machine::machine::{Canon, LogicalState};

use crate::xfade::{IN_MS, OUT_MS};

/// How far short of the first row's pitch (`gone_at`) the scroll TARGET must have reached for the
/// page to tuck: past this the first row is on its way off the top, and the chrome starts to leave.
pub const TUCK_AT: f32 = 60.0;
/// How far short of the first row's pitch the target must have fallen to untuck. Further from the
/// pitch than [`TUCK_AT`], so the 60 px between them is the hysteresis.
pub const UNTUCK_AT: f32 = 120.0;

/// How far below the drawn chrome band a page-riding row has to stand to be whole: the air a header
/// row rests with under [`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM) (the row's top, `page_header::TOP`,
/// less the band's bottom), so the row is exactly whole at its rest and the ramp is the row's own
/// last 18 px of travel.
pub const CLEARANCE_RAMP: f32 = crate::page_header::TOP - crate::widgets::TOP_BAR_BOTTOM;

/// The page's chrome, as drawn, and the state that decides it: `tucked` is the DECIDED state (what
/// the chrome is heading for); `chrome` is what is drawn, 0..1 and linear in time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handoff {
    tucked: bool,
    chrome: f32,
}

impl Default for Handoff {
    fn default() -> Self {
        Self::new()
    }
}

impl Handoff {
    /// A page at rest at its top: the chrome shown.
    pub const fn new() -> Self {
        Handoff { tucked: false, chrome: 1.0 }
    }

    /// One frame, after the page has stepped its scroll spring. `dt` is the frame's, `pos` and
    /// `target` the scroll's position and where it is heading, `gone_at` the scroll at which
    /// whatever stands under the chrome at rest has scrolled off (the first row's pitch, since a
    /// scrolled grid rests a whole row down at the first rest).
    pub fn step(&mut self, dt: f32, pos: f32, target: f32, gone_at: f32) {
        let before = *self;
        let want = if self.tucked { target > untuck_below(gone_at) } else { target >= tuck_from(gone_at) };
        if want != self.tucked {
            self.tucked = want;
            // The scroll is already where it is going: a jump, a restore, a page arriving deep.
            // Nothing is gliding, so there is nothing to hand over.
            if (pos - target).abs() < 0.5 {
                self.chrome = if want { 0.0 } else { 1.0 };
                if *self != before {
                    plx_machine::idle::invalidate();
                }
                return;
            }
        }
        if self.tucked {
            self.chrome = (self.chrome - dt * 1000.0 / OUT_MS).max(0.0);
        } else {
            self.chrome = (self.chrome + dt * 1000.0 / IN_MS).min(1.0);
        }
        // A ms ramp is invisible to the spring instrumentation (`xfade`'s reasoning): say so while
        // the alpha is on its way, the frame it arrives included, and never once it has finished.
        if *self != before || !self.at_rest() {
            plx_machine::idle::invalidate();
        }
    }

    fn at_rest(&self) -> bool {
        self.chrome == if self.tucked { 0.0 } else { 1.0 }
    }

    /// How much of the top chrome is shown (0 gone .. 1 shown).
    pub fn chrome(&self) -> f32 {
        self.chrome
    }

    /// How far the top chrome is tucked (0 shown .. 1 gone): what the top fade follows.
    pub fn tuck(&self) -> f32 {
        1.0 - self.chrome
    }

    /// **How much of a page-riding row whose top stands at `top` (screen y) the drawn chrome leaves
    /// clear**, 0..1: 0 while the row's top is at or above the bottom edge of the chrome as it is
    /// drawn now, 1 from [`CLEARANCE_RAMP`] below it, a smoothstep between. The edge is the band's
    /// resting bottom ([`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM)) less the lift the tuck has put on it
    /// ([`chrome_lift`]): a shown chrome keeps a row out of y 0..130, a
    /// chrome that has left keeps it out of nothing. Pure in the chrome's drawn value and the row's
    /// place, so it is continuous under a reversal and under a jump. A page multiplies its header
    /// row's alpha by it (the Library's `draw_header`, the Watchlist's head).
    pub fn clearance(&self, top: f32) -> f32 {
        let edge = crate::widgets::TOP_BAR_BOTTOM - chrome_lift(self.tuck());
        let t = ((top - edge) / CLEARANCE_RAMP).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The alpha a header row wears when the page has put it `dy` px from its resting place (the
    /// section's own top, scroll included: `-scroll` for a row at the document's head): the chrome's
    /// own shown value, so a row that leaves with the chrome leaves on its clock, times what the
    /// drawn chrome leaves [`clear`](Self::clearance) at the row's top, `page_header::TOP + dy`.
    pub fn head_alpha(&self, dy: f32) -> f32 {
        self.chrome * self.clearance(crate::page_header::TOP + dy)
    }
}

/// **[`Handoff::clearance`] for a page whose chrome never tucks** (Home): how much of a page-riding
/// row whose top stands at `top` (screen y) the SHOWN chrome leaves clear, 0..1 — 0 while the top
/// is at or above the band's resting bottom ([`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM),
/// 130), 1 from [`CLEARANCE_RAMP`] below it, a smoothstep between. Pure in the row's place, so it
/// is continuous under a reversal and a jump, and it has no clock and no state: a heading that
/// rides up the page fades by where it stands and is gone before it reaches the chip.
pub fn clearance_under_shown_chrome(top: f32) -> f32 {
    Handoff::new().clearance(top)
}

/// The distance the top chrome rises at `tuck` (0 shown .. 1 gone): none at rest, the whole chrome
/// band ([`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM)) once fully tucked.
pub fn chrome_lift(tuck: f32) -> f32 {
    crate::widgets::TOP_BAR_BOTTOM * tuck.clamp(0.0, 1.0)
}

/// The scroll target from which the chrome tucks. `gone_at` is floored at the hysteresis span so a
/// page whose layout has not measured a pitch yet still rests untucked at scroll 0.
fn tuck_from(gone_at: f32) -> f32 {
    gone_at.max(UNTUCK_AT) - TUCK_AT
}

/// The scroll target at or below which a tucked chrome returns.
fn untuck_below(gone_at: f32) -> f32 {
    gone_at.max(UNTUCK_AT) - UNTUCK_AT
}

impl LogicalState for Handoff {
    fn write(&self, w: &mut Canon) {
        w.bool(self.tucked).f32(self.chrome);
    }

    fn probe(&self, out: &mut String) {
        out.push_str(&format!("handoff tucked={} chrome={}", self.tucked, self.chrome));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PITCH: f32 = 480.0;

    /// 60 Hz, the frame the pages tick at.
    const DT: f32 = 1.0 / 60.0;

    /// **The handoff is a clock, not the scroll's position**: a Down past the threshold and an Up
    /// back, with the REAL scroll spring a page owns stepped before the chrome as a page's tick does,
    /// each move the chrome on the key frame, take it through at least four partly transparent frames
    /// with a monotone alpha, and leave it at rest.
    #[test]
    fn the_handoff_runs_on_a_fixed_clock_each_way() {
        let _g = plx_base::testlock::serial();
        let mut spring = crate::Spring::at(0.0);
        let mut h = Handoff::new();
        for (target, from, to) in [(PITCH, 1.0, 0.0), (0.0, 0.0, 1.0)] {
            let leg: Vec<f32> = (0..150).map(|_| {
                spring.step(target, crate::consts::K_SCROLL, DT);
                h.step(DT, spring.pos, target, PITCH);
                h.chrome()
            }).collect();
            assert_ne!(leg[0], from, "to {to}: the chrome moves on the key frame");
            assert_eq!(leg.last(), Some(&to));
            assert!(leg.windows(2).all(|w| (w[1] - w[0]) * (to - from) >= 0.0), "to {to}: monotone: {leg:?}");
            assert!(leg.iter().filter(|a| **a > 0.0 && **a < 1.0).count() >= 4, "to {to}: a ramp, not a cut: {leg:?}");
        }
    }

    /// Did driving the handoff ask the frame gate for a repaint? Consumes the flag, so each call
    /// answers for the frames since the last one (`xfade`'s tests, same reason).
    fn asked_to_repaint() -> bool {
        plx_machine::idle::frame_begin(DT);
        plx_machine::idle::note_present(0);
        plx_machine::idle::should_present(0)
    }

    /// Run `frames` frames of a page whose scroll is `pos` and heads for `target`.
    fn run(h: &mut Handoff, frames: usize, pos: f32, target: f32) {
        for _ in 0..frames {
            h.step(DT, pos, target, PITCH);
        }
    }

    /// The clock at 60 Hz, pinned: the chrome is exactly 0 on the fifth frame out and exactly 1 on the
    /// ninth back in.
    #[test]
    fn the_sixty_hertz_clock_is_five_frames_out_and_nine_in() {
        let _g = plx_base::testlock::serial();
        let mut h = Handoff::new();
        run(&mut h, 4, 100.0, PITCH);
        assert!(h.chrome() > 0.0);
        run(&mut h, 1, 100.0, PITCH);
        assert_eq!(h.chrome(), 0.0);
        run(&mut h, 8, 100.0, 0.0);
        assert!(h.chrome() < 1.0);
        run(&mut h, 1, 100.0, 0.0);
        assert_eq!(h.chrome(), 1.0);
    }

    /// The target is flipped at every frame offset of a handoff in both directions (a reversal
    /// mid-ramp), at several frame times: the alpha never moves by more than one step of its ramp in a
    /// frame (the clock reverses from where it is; it never restarts or jumps) and settles at the
    /// decided state.
    #[test]
    fn a_reversal_at_any_frame_turns_the_chrome_round_where_it_stands() {
        let _g = plx_base::testlock::serial();
        for dt in [1.0 / 30.0, 1.0 / 50.0, DT, 1.0 / 120.0, 0.05, 0.003] {
            let step_cap = dt * 1000.0 / OUT_MS + 1e-5;
            for flip_at in 0..40 {
                for start_tucked in [false, true] {
                    let mut h = Handoff::new();
                    if start_tucked {
                        h.step(dt, PITCH, PITCH, PITCH); // a jump: lands tucked
                    }
                    let mut target = if start_tucked { 0.0 } else { PITCH };
                    let mut last = h.chrome();
                    for frame in 0..160 {
                        if frame > 0 && frame == flip_at {
                            target = PITCH - target;
                        }
                        h.step(dt, PITCH * 0.5, target, PITCH); // gliding: not at the target
                        let now = h.chrome();
                        assert!((0.0..=1.0).contains(&now) && (now - last).abs() <= step_cap, "dt {dt}, flip {flip_at}, frame {frame}: {last} -> {now}");
                        last = now;
                    }
                    assert_eq!(last, if target > 0.0 { 0.0 } else { 1.0 }, "dt {dt}, flip {flip_at}: settles at the decided state");
                }
            }
        }
    }

    /// **A target hovering at the threshold cannot flap the chrome**: it tucks at `gone_at - 60`
    /// and returns only at `gone_at - 120`, so a target wobbling inside the 60 px between never
    /// reverses the handoff.
    #[test]
    fn a_target_hovering_at_the_threshold_cannot_flap_the_chrome() {
        let _g = plx_base::testlock::serial();
        let (tuck_from, untuck_below) = (PITCH - TUCK_AT, PITCH - UNTUCK_AT);
        let mut h = Handoff::new();
        run(&mut h, 40, 1.0, tuck_from - 1.0);
        assert_eq!(h.chrome(), 1.0, "just short of the threshold: shown");
        run(&mut h, 40, 1.0, tuck_from);
        assert_eq!(h.chrome(), 0.0, "at the threshold: tucked");
        for wobble in [tuck_from - 1.0, tuck_from - 30.0, untuck_below + 1.0, tuck_from, tuck_from + 5.0, untuck_below + 0.5] {
            run(&mut h, 3, 1.0, wobble);
            assert_eq!(h.chrome(), 0.0, "target {wobble} is inside the hysteresis: still tucked");
        }
        run(&mut h, 40, 1.0, untuck_below);
        assert_eq!(h.chrome(), 1.0, "at the lower threshold: shown again");
        run(&mut h, 3, 1.0, tuck_from - 1.0);
        assert_eq!(h.chrome(), 1.0, "and the same wobble from below does not tuck");
    }

    /// A jump, a restore or a page that arrives deep (the scroll is already AT its target) lands
    /// on the decided state with no handoff played; a glide plays it.
    #[test]
    fn a_jump_lands_on_the_decided_state_and_only_a_glide_plays_the_handoff() {
        let _g = plx_base::testlock::serial();
        let mut jumped = Handoff::new();
        jumped.step(DT, PITCH * 3.0, PITCH * 3.0, PITCH);
        assert_eq!(jumped.chrome(), 0.0, "arrived deep: tucked on the first frame");
        jumped.step(DT, 0.0, 0.0, PITCH);
        assert_eq!(jumped.chrome(), 1.0, "jumped home: shown on the first frame");
        let mut glided = Handoff::new();
        glided.step(DT, 1.0, PITCH, PITCH);
        assert!(glided.chrome() > 0.0 && glided.chrome() < 1.0, "a glide starts the chrome out, not at its destination");
    }

    /// A running handoff asks for every frame of itself, in both directions; a page at rest asks
    /// for none (the clock integrates milliseconds, which the spring instrumentation cannot see).
    #[test]
    fn a_running_handoff_asks_for_every_frame_and_a_resting_page_asks_for_none() {
        let _g = plx_base::testlock::serial();
        asked_to_repaint(); // drain whatever the previous test left on the shared flag
        let mut h = Handoff::new();
        for f in 0..5 {
            h.step(DT, 1.0, PITCH, PITCH);
            assert!(asked_to_repaint(), "frame {f} of the Down handoff must repaint");
        }
        for f in 0..9 {
            h.step(DT, PITCH, 0.0, PITCH);
            assert!(asked_to_repaint(), "frame {f} of the Up handoff must repaint");
        }
        assert_eq!(h.chrome(), 1.0);
        for _ in 0..8 {
            h.step(DT, 0.0, 0.0, PITCH);
        }
        assert!(!asked_to_repaint(), "a resting page must not hold the panel awake");
        let mut tucked = Handoff::new();
        run(&mut tucked, 40, 1.0, PITCH);
        asked_to_repaint();
        run(&mut tucked, 8, PITCH, PITCH);
        assert!(!asked_to_repaint(), "nor a resting tucked page");
    }

    /// The same value is not the same state: the canonical encoding (hashed into the replay
    /// fixtures) sees the decided state, not just the alpha.
    #[test]
    fn the_decided_state_is_part_of_the_canonical_encoding() {
        let mut shown = Handoff::new();
        let mut a = Canon::new();
        shown.write(&mut a);
        shown.tucked = true;
        let mut b = Canon::new();
        shown.write(&mut b);
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn a_short_pitch_still_leaves_scroll_zero_untucked() {
        let _g = plx_base::testlock::serial();
        for pitch in [40.0, 0.0, 119.0] {
            let mut h = Handoff::new();
            for _ in 0..30 {
                h.step(DT, 0.0, 0.0, pitch);
            }
            assert_eq!(h.chrome(), 1.0, "pitch {pitch}");
        }
    }

    /// **A header row riding the page keeps out of the band the chrome is drawn in, and a chrome
    /// that is leaving takes the band with it.** The geometry (`clearance`): 0 where the row's top is
    /// at or above the drawn band's bottom edge, 1 [`CLEARANCE_RAMP`] below it, monotone between; the
    /// band is [`TOP_BAR_BOTTOM`](crate::widgets::TOP_BAR_BOTTOM) tall shown and nothing once gone; and a row at
    /// its rest (`page_header::TOP`) is whole under a shown chrome, so nothing at rest is dimmed.
    #[test]
    fn a_riding_row_is_clear_below_the_drawn_band_and_gone_inside_it() {
        let bottom = crate::widgets::TOP_BAR_BOTTOM;
        let shown = Handoff::new();
        assert_eq!(shown.clearance(bottom), 0.0, "touching the band is inside it");
        assert_eq!(shown.clearance(bottom - 40.0), 0.0);
        assert_eq!(shown.clearance(bottom + CLEARANCE_RAMP), 1.0);
        assert_eq!(shown.clearance(crate::page_header::TOP), 1.0, "the row at rest is whole under a shown chrome");
        let ramp: Vec<f32> = (0..=18).map(|i| shown.clearance(bottom + CLEARANCE_RAMP * i as f32 / 18.0)).collect();
        assert!(ramp.windows(2).all(|w| w[1] >= w[0]) && ramp.iter().any(|a| *a > 0.0 && *a < 1.0), "a ramp, not a cut: {ramp:?}");
        let mut gone = Handoff::new();
        gone.step(DT, 0.0, 2.0 * PITCH, PITCH);
        for _ in 0..30 { gone.step(DT, 2.0 * PITCH, 2.0 * PITCH, PITCH); }
        assert_eq!(gone.chrome(), 0.0);
        assert_eq!(gone.clearance(CLEARANCE_RAMP), 1.0, "a chrome that has gone keeps a row out of nothing");
        assert_eq!(gone.clearance(0.0), 0.0, "only the screen's own top edge");
    }

    /// **A page that keeps its chrome (Home) asks the same rule a shown Handoff answers.** A heading
    /// whose top is at or above the chrome's bottom edge is gone, one [`CLEARANCE_RAMP`] below it is
    /// whole, and the answer is exactly `Handoff::new().clearance` at every height, so there is one
    /// rule and Home holds no copy of it.
    #[test]
    fn a_page_that_keeps_its_chrome_asks_the_shown_handoffs_rule() {
        let bottom = crate::widgets::TOP_BAR_BOTTOM;
        assert_eq!(clearance_under_shown_chrome(bottom), 0.0);
        assert_eq!(clearance_under_shown_chrome(0.0), 0.0);
        assert_eq!(clearance_under_shown_chrome(bottom + CLEARANCE_RAMP), 1.0);
        assert_eq!(clearance_under_shown_chrome(crate::page_header::TOP), 1.0, "a row at its rest is whole");
        for i in 0..=40 {
            let top = bottom - 20.0 + i as f32 * 2.0;
            assert_eq!(clearance_under_shown_chrome(top), Handoff::new().clearance(top), "at {top}");
        }
    }

    /// **Up from a scrolled page, through the real scroll spring, never draws the row where the chrome
    /// is; Down never dims a row before the chrome that is leaving has lifted off it.** The Up leg is
    /// the F3 shape (the chrome whole by frame 8 while the row is still gliding home); the Down leg is
    /// what keeps the Library's header, which is not scaled by the chrome's own alpha, from popping when
    /// the chrome has finished leaving, and the Watchlist's from fading faster than its chrome.
    #[test]
    fn the_row_waits_for_its_place_on_the_way_up_and_is_never_dimmed_early_on_the_way_down() {
        let mut spring = crate::Spring::at(0.0);
        let mut h = Handoff::new();
        let mut down = Vec::new();
        for _ in 0..90 {
            spring.step(PITCH, crate::consts::K_SCROLL, DT);
            h.step(DT, spring.pos, PITCH, PITCH);
            down.push((h.chrome(), h.clearance(crate::page_header::TOP - spring.pos), crate::page_header::TOP - spring.pos));
        }
        assert!(down.iter().any(|f| f.0 > 0.0 && f.0 < 1.0), "premise: the chrome leaves over several frames");
        for (i, (chrome, clear, top)) in down.iter().enumerate().filter(|(_, f)| f.0 > 0.0) {
            assert_eq!(*clear, 1.0, "down frame {i}: the row is dimmed while the chrome (alpha {chrome:.2}) is still leaving, at y {top:.0}");
        }
        let mut up = Vec::new();
        for i in 0..90 {
            spring.step(0.0, crate::consts::K_SCROLL, DT);
            h.step(DT, spring.pos, 0.0, PITCH);
            let top = crate::page_header::TOP - spring.pos;
            up.push((i, h.chrome(), h.clearance(top), top));
        }
        let bottom = crate::widgets::TOP_BAR_BOTTOM;
        for (i, chrome, clear, top) in &up {
            assert!(*clear == 0.0 || *top >= bottom * chrome, "up frame {i}: the row is drawn ({clear:.2}) at y {top:.0} inside the chrome band (alpha {chrome:.2})");
        }
        let (shown_first, whole_first) = (up.iter().position(|f| f.2 > 0.0).unwrap(), up.iter().position(|f| f.2 == 1.0).unwrap());
        let chrome_whole = up.iter().position(|f| f.1 == 1.0).unwrap();
        assert!(shown_first > chrome_whole, "the row arrives after the chrome is whole ({shown_first} vs {chrome_whole}): the chrome did not wait");
        assert!(whole_first >= shown_first + 3, "and arrives over more than a pop ({shown_first}..{whole_first})");
        assert_eq!(up.last().unwrap().2, 1.0, "home, it is whole");
    }
}
