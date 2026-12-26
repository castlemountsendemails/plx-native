//! **R12, scrolling**: how the Library, its Collections page, the Recommended page and the
//! Watchlist put their header row away as a long grid scrolls under the keys, where a focused row
//! rests, and what Up reaches first while the header is away.
//!
//! Key-driven on a real `Dispatcher<AppHost>` (`bridge_test_support::World`): the tuck is read from
//! the screen on top (`World::tuck`), so a screen that stopped tucking, or tucked at the wrong
//! scroll, fails here and not on the television.

use super::*;
use super::test_support::World;
use plx_screens::library::RecommendedScreen;

/// Where focus is, coarsely: enough to state what an Up reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At { Grid(usize), Header, Nav }

fn at(r: &World) -> Option<At> {
    if r.on_nav() { Some(At::Nav) }
    else if r.on_header() { Some(At::Header) }
    else { r.grid_cell().map(|(row, _)| At::Grid(row)) }
}

/// The scroll target of the Recommended page on top.
fn recommended_target(r: &World) -> f32 {
    r.d.top_screen().and_then(|screen| screen.as_any()).and_then(|any| any.downcast_ref::<RecommendedScreen>())
        .expect("the Recommended page is on top").probe_scroll_target()
}

fn near(a: f32, b: f32) -> bool { (a - b).abs() < 0.5 }

/// Up into the header (the page arrives in its first poster), Down from it into the grid, then
/// `rows` more: settled on row `rows`.
fn down_to_row(r: &mut World, rows: usize) {
    r.climb_into_header();
    r.press(Key::Down);
    assert_eq!(at(r), Some(At::Grid(0)), "premise: Down from the header enters the grid's first row");
    for row in 1..=rows {
        r.press(Key::Down);
        assert_eq!(at(r), Some(At::Grid(row)), "premise: Down #{row} moved one row");
    }
}

#[test]
fn down_tucks_the_chrome_and_each_row_rests_on_the_first_rows_line() {
    let mut r = World::movies_library("route-scroll-down", true);
    assert!(near(r.tuck(), 0.0), "the chrome is shown on arrival");
    assert_eq!(at(&r), Some(At::Grid(0)), "the page arrives in its first row");
    r.climb_into_header();
    r.press(Key::Down);
    assert_eq!(at(&r), Some(At::Grid(0)));
    let (y, first, _) = r.library().probe_rest_line(r.d.focus()).expect("a card is focused");
    assert!(near(y, first) && near(r.tuck(), 0.0), "the first row rests where it is drawn at scroll 0 ({y} vs {first}) with the chrome shown");
    for row in 1..=6 {
        r.press(Key::Down);
        r.frames(60);
        assert_eq!(at(&r), Some(At::Grid(row)), "Down moves one row");
        let (y, first, unsettled) = r.library().probe_rest_line(r.d.focus()).expect("a card is focused");
        assert!(unsettled.abs() < 0.5, "row {row}: the scroll spring has arrived ({unsettled} short)");
        assert!(near(y, first), "row {row} rests on the first row's line: poster top {y}, first row's {first}");
        assert!(y >= 120.0, "row {row} rests at {y}, under the 120 settle line");
        assert!(near(r.tuck(), 1.0), "row {row}: the chrome is tucked once the first row has gone (tuck {})", r.tuck());
    }
}

#[test]
fn up_from_a_tucked_row_walks_the_rows_first_then_the_header_and_stops_there() {
    let mut r = World::movies_library("route-scroll-up", true);
    down_to_row(&mut r, 5);
    assert!(near(r.tuck(), 1.0), "premise: tucked on row 5");
    // What scrolls first: the rows. Each Up moves one row and the page follows it, the chrome
    // staying tucked until row 0, where the page is back at scroll 0.
    let mut seen = Vec::new();
    for _ in 0..8 {
        r.press(Key::Up);
        seen.push((at(&r), r.tuck() > 0.99));
    }
    assert_eq!(seen, vec![
        (Some(At::Grid(4)), true), (Some(At::Grid(3)), true), (Some(At::Grid(2)), true), (Some(At::Grid(1)), true),
        (Some(At::Grid(0)), false), (Some(At::Header), false), (Some(At::Header), false), (Some(At::Header), false),
    ], "Up walks the rows, then reaches the header and stops; the chrome is shown again by row 0");
    assert!(near(r.library().probe_scroll_target(), 0.0));
}

#[test]
fn the_collections_page_tucks_like_the_grid() {
    let mut r = World::collections("route-scroll-collections", true);
    r.press(Key::Down);
    for _ in 0..3 { r.press(Key::Down); }
    assert!(r.grid_cell().is_some_and(|(row, _)| row >= 2), "premise: three Downs moved down the grid, {:?}", r.grid_cell());
    assert!(near(r.tuck(), 1.0), "the Collections page tucks the chrome like the grid (it is the same screen), tuck {}", r.tuck());
}

#[test]
fn the_recommended_page_scrolls_but_never_tucks_the_chrome() {
    let mut r = World::recommended("route-scroll-recommended");
    for _ in 0..8 { r.press(Key::Down); }
    assert!(recommended_target(&r) > 0.5, "premise: eight Downs scrolled the shelves");
    assert!(near(r.tuck(), 0.0), "the Recommended page keeps its header row, tuck {}", r.tuck());
}

#[test]
fn the_watchlist_tucks_once_its_first_row_has_gone() {
    let mut r = World::watchlist("route-scroll-watchlist");
    for _ in 0..8 { r.press(Key::Down); }
    assert!(near(r.tuck(), 1.0), "the Watchlist tucks the chrome once its first row has gone, tuck {}", r.tuck());
}

/// The chip's stop on the last presented hit map: its rect and clip, or `None` when the bar registered none.
fn chip_stop(r: &World) -> Option<(plx_ui::Rect, plx_ui::Rect)> {
    r.d.last_stops().iter().find(|s| s.key.elem == plx_ui::widgets::TAB_KEY_CHIP).map(|s| (s.rect, s.clip))
}

fn a_click_opens_the_account_menu_only_on_the_profile_item(name: &str, mount: fn() -> World, deep: fn(&mut World)) {
    use plx_ui::dispatch::Rig;
    for scrolled in [false, true] {
        let mut r = mount();
        if scrolled {
            deep(&mut r);
            assert!(r.scroll_target() > 0.5, "{name}: premise: the page is scrolled");
        }
        r.present_bar();
        let (rect, clip) = chip_stop(&r).unwrap_or_else(|| panic!("{name} (scrolled {scrolled}): the rail registers the profile item"));
        let drawn = r.bridge.bar_member_rect(plx_ui::widgets::TAB_KEY_CHIP);
        assert_eq!(Some(rect), drawn, "{name} (scrolled {scrolled}): the stop is where the item is drawn");
        let seen = rect.intersect(clip);
        assert_eq!((seen.w, seen.h), (rect.w, rect.h), "{name} (scrolled {scrolled}): the whole item is on screen");
        r.click(rect.x + rect.w + 4.0, rect.cy());
        assert!(!super::account_menu_up(&r.d), "{name} (scrolled {scrolled}): a click beside the item opens no menu");
        r.present_bar();
        r.click(rect.cx(), rect.cy());
        assert!(super::account_menu_up(&r.d), "{name} (scrolled {scrolled}): a click on the item opens the account menu");
    }
}

#[test]
fn a_click_on_the_profile_item_opens_the_account_menu_wherever_the_library_is_scrolled() {
    a_click_opens_the_account_menu_only_on_the_profile_item("library", || World::movies_library("route-chip-click-library", true), |r| down_to_row(r, 8));
}

#[test]
fn a_click_on_the_profile_item_opens_the_account_menu_wherever_the_collections_is_scrolled() {
    a_click_opens_the_account_menu_only_on_the_profile_item("collections", || World::collections("route-chip-click-collections", true), |r| down_to_row(r, 8));
}

#[test]
fn a_click_on_the_profile_item_opens_the_account_menu_wherever_the_watchlist_is_scrolled() {
    a_click_opens_the_account_menu_only_on_the_profile_item("watchlist", || World::watchlist("route-chip-click-watchlist"), |r| for _ in 0..8 { r.press(Key::Down); });
}
