//! **R15, the Library switch**, key-driven on a real `Dispatcher<AppHost>` over a real store.

use super::*;
use super::test_support::{World, FILM_CLUB};
use super::test_support::tick;

/// The section the STORE holds as current: the truth the page's published snapshot follows a frame
/// later.
fn store_current(r: &World) -> Option<usize> {
    let mut snapshot = plx_data::stores::browse::DirectorySnapshot::default();
    r.bridge.stores.browse.borrow_mut().capture_directory(&mut snapshot);
    snapshot.view().current()
}

#[test]
fn the_rails_active_item_stays_on_the_library_that_was_switched_to_once_the_switch_settles() {
    use plx_ui::widgets::tab_key_library;
    let mut r = World::movies_library("route-active-after-switch", true);
    let film_club = tab_key_library(FILM_CLUB);
    let active = |r: &World| r.d.nav.tabs.strip_selected;
    assert_eq!(active(&r), Some(tab_key_library(0)), "premise: Movies is the active item");

    r.walk_rail_to(film_club);
    assert_eq!(active(&r), Some(tab_key_library(0)), "focus alone never moves the active item");
    assert_eq!(store_current(&r), Some(0));

    r.step(script_key(Key::Ok, tick(r.frame + 1)));
    let mut landed_at = None;
    for frame in 0..90 {
        let (item, store, published) = (active(&r), store_current(&r), r.bridge.browse_directory().current());
        if landed_at.is_none() && item == Some(film_club) { landed_at = Some(frame); }
        if landed_at.is_some() {
            assert_eq!(item, Some(film_club), "frame {frame}: the active item went back to {item:x?} after landing on Film Club (store {store:?}, published {published:?})");
        }
        r.step(vec![]);
    }
    assert!(landed_at.is_some(), "the OK moved the active item");
    assert_eq!(store_current(&r), Some(FILM_CLUB), "premise: the switch settled and the store followed");
    assert_eq!(r.bridge.browse_directory().current(), Some(FILM_CLUB), "the page's snapshot followed the store");
    assert_eq!(active(&r), Some(film_club), "the active item rests on the library that was switched to");
}
