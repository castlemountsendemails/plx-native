//! `held_keys`: the cards Home shows (layer-2 L2-5), which a re-read of the page asks the server
//! about.

use super::*;
use crate::stores::HeldKeys;

#[test]
fn held_keys_are_the_continue_watching_cards_shown() {
    let _guard = plx_base::testlock::serial();
    let mut state = PmsState::default();
    seed_continue_window_for_test(&mut state, &Arc::new(PmsAdapter::default()), 30, true);
    let shown: HeldKeys = (0..MAX_SHELF_ITEMS).map(|i| (ServerId::from_raw(0), i.to_string())).collect();
    assert_eq!(held_keys(&state), shown, "exactly the Continue Watching cards shown, in order");
}

#[test]
fn an_empty_home_holds_nothing() {
    assert!(held_keys(&PmsState::default()).is_empty());
}

#[test]
fn source_ids_are_the_sources_in_display_order() {
    let _guard = plx_base::testlock::serial();
    let mut state = PmsState::default();
    seed_continue_window_for_test(&mut state, &Arc::new(PmsAdapter::default()), 3, false);
    assert_eq!(source_ids(&state), vec![ServerId::from_raw(0)]);
    assert!(source_ids(&PmsState::default()).is_empty());
}
