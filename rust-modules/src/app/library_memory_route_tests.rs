//! **R15, what the Library remembers and what it lends** (`routes.md`), key-driven on a real
//! `Dispatcher<AppHost>` over a real store.
//!
//! The Collections page is a LOAN of the section's one store query (the Browse store holds one query
//! per section): it asks for the collections when it opens, the Library repays the loan when it is
//! the top page again, and a switch to another library finds the query back on films, so the
//! Collections page of the library switched to asks again for ITS collections.
//!
//! **A library switched back to**: A, scrolled deep (tile (8, 4)), switched to B from the rail and
//! back to A, shows A where it was left, with focus on that tile. Each library's grid is its own
//! focus group, so the engine's remembered element is the library's own, and the page keeps each
//! library's scroll (`LibraryScreen::viewports`). A library not visited before opens on its first
//! row, and a DOWN from the header is the page's round trip (`PageRegions::CONTENT_HEAD_SEAT`: the
//! cell the last UP left from), which `down_from_the_header_returns_to_the_cell_up_left_from` pins.
//! Driven with `FocusGrid` for the deep tile, then keys.

use super::*;
use super::test_support::{World, FILM_CLUB};
use plx_data::browse::LibraryType;

/// What the store's one query is listing now: its type, and the section key it belongs to.
fn listed(w: &World) -> (LibraryType, Option<i64>) {
    let snapshot = w.bridge.stores.browse.borrow_mut().listing_snapshot();
    let view = snapshot.view();
    (view.library_type(), view.id().map(|id| id.section))
}

#[test]
fn the_collections_page_repays_its_loan_on_back_and_asks_again_for_the_library_switched_to() {
    let mut w = World::collections("r15-collections-loan", true);
    let movies = w.bridge.directory.view().sections()[0].key;
    let film_club = w.bridge.directory.view().sections()[FILM_CLUB].key;
    assert_eq!(listed(&w), (LibraryType::Collections, Some(movies)), "premise: the page asked for Movies' collections");

    // BACK leaves the page (a first press returns its scroll to the top, a second pops it).
    for _ in 0..3 {
        if w.on(&AppArg::Library) { break; }
        w.press(Key::Back);
    }
    w.frames(60);
    assert!(w.on(&AppArg::Library), "premise: BACK returned to the grid");
    // The repaid loan is a requery of the section's films; the server's answer lands.
    w.bridge.stores.browse.borrow_mut().seed_items_for_test(120);
    w.frames(60);
    assert_eq!(listed(&w), (LibraryType::Primary, Some(movies)), "the grid on top again puts the query back on films");

    w.walk_rail_to(plx_ui::widgets::tab_key_library(FILM_CLUB));
    w.press(Key::Ok);
    w.frames(60);
    w.bridge.stores.browse.borrow_mut().seed_items_for_test(120);
    w.frames(60);
    assert_eq!(listed(&w), (LibraryType::Primary, Some(film_club)), "premise: the switch landed on Film Club's films");

    // Its Collections page asks for ITS collections, not the ones the first library was lent.
    w.open_from_header(8, AppArg::LibraryCollections { section: FILM_CLUB as u32 });
    w.frames(60);
    assert_eq!(listed(&w), (LibraryType::Collections, Some(film_club)), "the page asked again, for the library switched to");
}

/// OK on the rail item of the library at `index` of the directory.
fn select(w: &mut World, index: usize) {
    w.walk_rail_to(plx_ui::widgets::tab_key_library(index));
    w.press(Key::Ok);
}

/// The server answers the library just switched to: its films and its (no) shelves, then the
/// page's fades play out.
fn answer(w: &mut World, index: usize) {
    w.frames(60);
    w.bridge.stores.browse.borrow_mut().seed_items_for_test(120);
    w.bridge.stores.browse.borrow_mut().seed_shelves_for_test(index, &[], 4);
    w.frames(90);
}

#[test]
fn a_library_switched_back_to_opens_on_the_tile_and_scroll_it_was_left_at() {
    let mut w = World::movies_library("r15-switch-memory", true);
    w.frames(30);
    Bridge::library_command(&mut w.d, plx_screens::registry::LibraryCmd::FocusGrid { row: 8, col: 4 });
    w.frames(80);
    assert_eq!(w.grid_cell(), Some((8, 4)), "premise: focus is on a deep tile");
    let deep = w.scroll_target();
    assert!(deep > 1000.0, "premise: the page is scrolled deep ({deep})");
    // The walk to the rail leaves the grid from the row's first tile, which is then the one to return to.
    w.walk_rail_to(plx_ui::widgets::tab_key_library(FILM_CLUB));
    w.press(Key::Ok);
    answer(&mut w, FILM_CLUB);
    assert_eq!(listed(&w).1, Some(w.bridge.directory.view().sections()[FILM_CLUB].key), "premise: Film Club is listed");
    assert_eq!(w.grid_cell(), Some((0, 0)), "a library not visited before opens on its first tile");
    assert_eq!(w.scroll_target(), 0.0, "at the top of the page");

    select(&mut w, 0);
    answer(&mut w, 0);
    assert_eq!(listed(&w).1, Some(w.bridge.directory.view().sections()[0].key), "premise: Movies is listed again");
    assert_eq!(w.grid_cell(), Some((8, 0)), "the library opens on the tile it was left at");
    assert!(near(w.scroll_target(), deep), "at the scroll it was left at ({} vs {deep})", w.scroll_target());
}

fn near(a: f32, b: f32) -> bool { (a - b).abs() < 0.5 }

#[test]
fn down_from_the_header_returns_to_the_cell_up_left_from() {
    // `PageRegions::CONTENT_HEAD_SEAT` (routes.md R3): a DOWN into the card grid lands on the cell
    // the last UP left from, the page's one round trip. The tile under the control is the answer
    // only when nothing is remembered (`navigation_tests`).
    let mut w = World::movies_library("r15-square", true);
    w.frames(30);
    w.climb_into_header();
    assert!(w.on_header(), "premise: Up from the arrival tile reaches the header");
    w.press(Key::Down);
    for key in [Key::Right, Key::Right, Key::Down, Key::Down, Key::Down] { w.press(key); }
    assert_eq!(w.grid_cell(), Some((3, 2)), "premise: the walk reached a tile off the first column");
    for _ in 0..3 { w.press(Key::Up); }
    assert_eq!(w.grid_cell(), Some((0, 2)), "premise: Up walked back to the first row");
    w.press(Key::Up);
    assert!(w.on_header(), "premise: Up from the first row reaches the header");
    w.press(Key::Down);
    assert_eq!(w.grid_cell(), Some((0, 2)), "Down from the header returns to the cell Up left from");
}
