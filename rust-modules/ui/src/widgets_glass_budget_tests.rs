//! The faded glass face, the dynamic glass refresh cadence, and which files may name the blur path.

use super::*;
#[allow(unused_imports)]
use super::test_support::*;

/// A fade takes the whole FACE, and the two rim weights are the half that matters.
///
/// `fs_glass.frag` writes `max(u_tint.a * cov, rimw)`: the rim is deliberately allowed to exceed
/// its own surface's coverage, so that a 1px line survives its antialiased edge. Fade only the
/// tint and the consequence is a bright empty hairline capsule. At full strength it is the face to
/// the bit.
#[test]
fn a_faded_face_fades_its_rim_with_its_scrim_and_rests_on_the_face_itself() {
    let face = plx_gfx::gfx::GlassFace {
        scrim_top: [0.0, 0.0, 0.0, 0.40],
        scrim_bot: [0.0, 0.0, 0.0, 0.52],
        rim: [1.0, 1.0, 1.0, 0.14],
        rim_lit: [1.0, 1.0, 1.0, 0.28],
        rim_w: 1.0,
    };
    let rest = chip_face(face, 1.0);
    for (a, b) in [
        (rest.scrim_top, face.scrim_top),
        (rest.scrim_bot, face.scrim_bot),
        (rest.rim, face.rim),
        (rest.rim_lit, face.rim_lit),
    ] {
        assert_eq!(a, b, "at full strength the face is unchanged");
    }
    let half = chip_face(face, 0.5);
    assert_eq!(half.scrim_top[3], 0.20, "the scrim fades");
    assert_eq!(half.rim[3], 0.07, "…and so does the perimeter");
    assert_eq!(
        half.rim_lit[3], 0.14,
        "…and the lit edge, which the tint alone cannot reach"
    );
    assert_eq!(
        half.rim[..3],
        face.rim[..3],
        "the lamp's COLOUR does not move; its weight does"
    );
    assert_eq!(
        half.rim_w, face.rim_w,
        "one design-system pixel, at every point of the fade"
    );
}

/// The shipped default, asserted in ONE place so moving it is a one-line decision with a
/// measurement behind it rather than a cascade through the cadence tests.
#[test]
fn the_shipped_cadence_is_every_changed_present() {
    use crate::frame::backdrop::{decide,Request,Damage,Z,canvas};
    assert!(decide(Request {z:Z::CHROME,rect:canvas(),valid:true}, &[],
        &[Damage {z:Z::PAGE,rect:canvas()}]).refresh);
    assert!(!decide(Request {z:Z::CHROME,rect:canvas(),valid:true}, &[], &[]).refresh);
}

/// **Every glass policy COMPOSITES**, and the axis that let one not to is gone.
///
/// This test used to assert the source-dim arithmetic — `Glass::DYNAMIC.source_rgb(0.5) == 0.75`
/// and so on — for a preset nothing outside this module ever constructed. The mechanism was
/// measured against the item menu over one checker ground and rejected (`e75b5e49`): dimming the
/// page going INTO the backdrop destroys the modulation the frost is layered over, so the panel
/// arrives flat. What is worth pinning now is that no policy can reintroduce it by accident —
/// a material carries no private scheduling policy.
#[test]
fn live_glass_carries_no_private_source_policy() {
    // Scheduling is owned by the layer walk, never an independently phased widget clock.
    assert_eq!(
        std::mem::size_of::<Glass>(),
        0,
        "a second axis on Glass would show up here first"
    );
}

/// **Glass over the blur chain is chrome only; no popover or screen names the blur path.** Every
/// panel's ground goes through `panel_ground`, which draws `popover_glass` (DS6) for a
/// `Ground::Menu` ONLY — glass on the frozen ground, which reads no framebuffer — and stands a
/// `Ground::Sheet` on the latched underlay field (directly, or through `Popover::panel`), as a menu
/// does too with no latched field. The blur chain's users are the dev tile
/// band in `widgets.rs`, the standing hold hint's capsule (`hold_hint.rs`: a non-interactive
/// standing note, budgeted by
/// `hold_hint::tests::the_capsules_own_blur_region_fits_the_budget_and_never_meets_the_top_band`),
/// plus the frame mechanism and the dev load dial.
///
/// A source grep, because the failure it guards is a call that COMPILES: `Glass` and
/// `Painter::backdrop_blur` stay reachable for the chrome, so a panel that reached for them again
/// would draw, look plausible on a still page, and put the ~11% of a frame's GPU the migration
/// removed straight back.
#[test]
fn no_popover_panel_uses_the_blur_path_and_every_one_stands_on_the_field() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // The blur path's legitimate users: chrome, the frame plan, the dev dial, the API itself, and
    // a fixture that names it in a string.
    const CHROME: &[&str] = &[
        "ui/src/widgets.rs",
        // the standing hold hint: one `Glass::DYNAMIC_BACKDROP.backdrop` call, region-budgeted
        "ui/src/hold_hint.rs",
        "ui/src/frame/glass.rs",
        "ui/src/frame/backdrop_tests.rs",
        "ui/src/glassload.rs",
        "ui/src/lib.rs",
        "ui/src/fixture.rs",
        "ui/src/widgets_glass_budget_tests.rs",
    ];
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).expect("read src dir") {
            let p = e.expect("dir entry").path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&root.join("ui/src"), &mut files);
    walk(&root.join("appkit/src"), &mut files);
    walk(&root.join("screens/src"), &mut files);
    let mut offenders = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if CHROME.contains(&rel.as_str()) {
            continue;
        }
        let src = std::fs::read_to_string(f).expect("read source");
        for (n, line) in src.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            if ["Glass::", "GlassState", "backdrop_blur(", ".backdrop("]
                .iter()
                .any(|pat| code.contains(pat))
            {
                offenders.push(format!("{rel}:{}: {code}", n + 1));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "the blur path is chrome-only — a panel's ground is `widgets::panel_ground`:\n{}",
        offenders.join("\n")
    );

    // …and the glass scope is exactly the MENUS (owner decision, wave 2 review): Sort & Filter, the
    // account menu and the item hold menu name `Ground::Menu`; every other panel (alerts, About,
    // Tracks, the person bio, the Also-available sheet, the decision alert) names `Ground::Sheet`.
    // The player's "…" menu stands over the video plane and draws no `panel_ground` at all.
    let ground_of = |rel: &str| {
        let src = std::fs::read_to_string(root.join(rel)).expect("read panel source");
        assert!(
            src.contains("panel_ground(") || src.contains("pop.panel(") || src.contains("popover.panel("),
            "{rel} must draw its ground through `panel_ground` (or `Popover::panel`)"
        );
        let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        (code.contains("Ground::Menu"), code.contains("Ground::Sheet"))
    };
    for rel in ["screens/src/item_menu.rs", "screens/src/account_menu.rs", "screens/src/library/menu.rs"] {
        assert_eq!(ground_of(rel), (true, false), "{rel} is a MENU: `Ground::Menu` and nothing else");
    }
    for rel in [
        "screens/src/alt_sources.rs",
        "screens/src/about_panel.rs",
        "screens/src/tracks_panel.rs",
        "screens/src/person_bio.rs",
        "ui/src/decision_alert.rs",
    ] {
        assert_eq!(ground_of(rel), (false, true), "{rel} is a SHEET: `Ground::Sheet` and nothing else");
    }
}
