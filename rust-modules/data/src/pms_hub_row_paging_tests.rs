//! A hub row on the shared sliding window (`stores::paging`): the ledger a listing that will not hold
//! falls back to, and (further down) the preview rule that puts a non-recent row on the listing
//! behind its key.

use super::*;
use super::test_support::*;
use crate::stores::paging::{self, unpaged_line};

type Container = plx_plex::plex::MediaContainer;

fn item(key: usize) -> serde_json::Value {
    serde_json::json!({"ratingKey": key.to_string(), "type": "movie", "title": "Movie", "thumb": "/poster"})
}

fn container(offset: usize, total: usize, keys: impl Iterator<Item = usize>) -> Container {
    serde_json::from_value(serde_json::json!({"offset": offset, "totalSize": total,
        "Metadata": keys.map(item).collect::<Vec<_>>()})).unwrap()
}

/// A listing of `len` rows that is a different permutation on every request, so no position holds.
fn reshuffling(len: usize) -> impl FnMut(usize, usize) -> Option<Container> {
    let mut request = 0;
    move |start, size| {
        request += 1;
        let key = |p: usize| (p * 7 + request * 13) % len;
        Some(container(start, len, (start..(start + size).min(len)).map(key)))
    }
}

/// The batch read the ledger re-materialises through: one row per key asked for, in request order.
fn batch(known: impl Fn(&str) -> bool + 'static) -> impl FnMut(&[String]) -> Option<Container> {
    move |keys| {
        let rows = keys.iter().filter(|key| known(key)).map(|key| item(key.parse().unwrap())).collect::<Vec<_>>();
        Some(serde_json::from_value(serde_json::json!({"Metadata": rows})).unwrap())
    }
}


fn rows_of(keys: impl Iterator<Item = usize>) -> Vec<paging::Row> {
    keys.enumerate().map(|(position, key)| (position, row(0, &key.to_string()))).collect()
}

fn keys_of(rows: &[paging::Row]) -> Vec<String> {
    rows.iter().map(|(_, item)| item.rk.clone()).collect()
}

fn ask(before: bool) -> paging::Ask<'static> {
    paging::Ask { start: 0, before, hidden: &[] }
}

fn active(rows: &[paging::Row], next: usize) -> paging::Ledger {
    paging::Ledger { active: true, ..paging::Ledger::from_rows(rows, next) }
}

fn info_of(rows: &[paging::Row], total: usize) -> paging::PageInfo {
    paging::PageInfo { offset: 0, end: rows.len(), total, more: true, unstable: false }
}

#[test]
fn ledger_keys_are_integers_unless_they_are_not() {
    assert_eq!(paging::LedgerKey::new("4096"), paging::LedgerKey::Num(4096));
    assert_eq!(paging::LedgerKey::new("4096").text(), "4096");
    assert_eq!(paging::LedgerKey::new("007").text(), "007", "a key that is not canonical stays text");
    assert_eq!(paging::LedgerKey::new("abc-1").text(), "abc-1");
}

#[test]
fn a_listing_that_reshuffles_on_every_request_shows_every_item_exactly_once() {
    let _guard = plx_base::testlock::serial();
    let len = 100;
    let mut listing = reshuffling(len);
    let first = listing(0, 24).unwrap();
    let mut rows: Vec<paging::Row> = first.metadata.iter().enumerate()
        .map(|(position, m)| (position, std::sync::Arc::new(parse_item(m, sid(0))))).collect();
    let mut ledger = active(&rows, 24);
    let mut info = info_of(&rows, len);
    let mut seen: std::collections::HashSet<String> = keys_of(&rows).into_iter().collect();
    assert_eq!(seen.len(), 24);
    let mut previous: std::collections::HashSet<String> = seen.clone();
    for _ in 0..200 {
        if !info.more { break; }
        let (next, next_info) = paging::ledger_window(sid(0), &ask(false), (&rows, info), &mut ledger,
            &mut listing, batch(|_| true)).unwrap();
        assert!(next.len() <= 24, "the row never holds more than its window");
        for key in keys_of(&next) {
            if !previous.contains(&key) { assert!(seen.insert(key.clone()), "{key} was shown a second time"); }
        }
        previous = keys_of(&next).into_iter().collect();
        rows = next;
        info = next_info;
    }
    assert!(!info.more, "the walk ends");
    assert_eq!(seen.len(), len, "every item was reached");
}

#[test]
fn moving_back_from_the_ledger_returns_the_same_cards_in_the_same_order() {
    let _guard = plx_base::testlock::serial();
    let len = 100;
    let listing = |start: usize, size: usize| Some(container(start, len, start..(start + size).min(len)));
    let mut rows = rows_of(0..24);
    let mut ledger = active(&rows, 24);
    let mut info = info_of(&rows, len);
    let mut forward = vec![keys_of(&rows)];
    while info.more {
        let (next, next_info) = paging::ledger_window(sid(0), &ask(false), (&rows, info), &mut ledger,
            listing, batch(|_| true)).unwrap();
        forward.push(keys_of(&next));
        rows = next;
        info = next_info;
    }
    assert_eq!(forward.last().unwrap().last().unwrap(), "99");
    let mut batches = 0;
    let mut counting = batch(|_| true);
    for expected in forward.iter().rev().skip(1) {
        let (previous, previous_info) = paging::ledger_window(sid(0), &ask(true), (&rows, info), &mut ledger,
            |_, _| panic!("moving back reads the ledger, not the listing"),
            |keys| { batches += 1; counting(keys) }).unwrap();
        assert_eq!(&keys_of(&previous), expected);
        assert_eq!(previous.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
            (previous_info.offset..previous_info.end).collect::<Vec<_>>(), "positions are ledger indices");
        rows = previous;
        info = previous_info;
    }
    assert!(batches > 0);
    assert_eq!(info.offset, 0);
}

#[test]
fn a_server_that_ignores_paging_is_read_once_and_only_the_window_is_kept() {
    let _guard = plx_base::testlock::serial();
    let len = 60;
    let mut reads = 0;
    // Every read answers with the whole listing from its first row, whatever was asked.
    let mut ignoring = |_: usize, _: usize| { reads += 1; Some(container(0, len, 0..len)) };
    let mut rows = rows_of(0..24);
    let mut ledger = active(&rows, 24);
    let mut info = info_of(&rows, len);
    let mut shown = std::collections::BTreeSet::new();
    shown.extend(keys_of(&rows));
    while info.more {
        let (next, next_info) = paging::ledger_window(sid(0), &ask(false), (&rows, info), &mut ledger,
            &mut ignoring, batch(|_| true)).unwrap();
        assert!(next.len() <= 24);
        shown.extend(keys_of(&next));
        rows = next;
        info = next_info;
    }
    assert_eq!(shown.len(), len);
    assert_eq!(reads, 1, "its keys came from that one response");
    assert_eq!(ledger.keys.len(), len);
}

#[test]
fn a_key_the_server_no_longer_returns_is_dropped_and_the_window_closes_over_it() {
    let _guard = plx_base::testlock::serial();
    let all = rows_of(0..48);
    let window: Vec<paging::Row> = all[24..48].iter().cloned().collect();
    let mut ledger = active(&all, 48);
    let info = paging::PageInfo { offset: 24, end: 48, total: 48, more: false, unstable: false };
    let (rows, _) = paging::ledger_window(sid(0), &ask(true), (&window, info), &mut ledger,
        |_, _| panic!("moving back reads the ledger"), batch(|key| key != "20")).unwrap();
    let expected: Vec<String> = [11usize].into_iter().chain(12..20).chain(21..36).map(|k| k.to_string()).collect();
    assert_eq!(keys_of(&rows), expected, "key 20 is gone and one more is read to fill the window");
    assert!(ledger.position("20").is_none());
    let focused = rows.iter().find(|(_, item)| item.rk == "30").unwrap();
    assert_eq!(Some(focused.0), ledger.position("30"), "the card the user is on keeps its identity and its index");
    assert_eq!(ledger.keys.len(), 47);
}

#[test]
fn noting_a_window_keeps_the_ledger_in_row_order() {
    let mut ledger = paging::Ledger::default();
    ledger.note(&rows_of(10..14));
    ledger.note(&rows_of(12..16));
    ledger.note(&rows_of(8..12));
    let keys: Vec<String> = ledger.keys.iter().map(paging::LedgerKey::text).collect();
    assert_eq!(keys, (8..16).map(|k| k.to_string()).collect::<Vec<_>>());
}

// ---- the frame-thread side of an ask does not scale with the ledger -----------------------------

/// What an ask costs the frame thread is structural: the row state a worker is handed carries the
/// row's OWN ledger (shared storage, counted references), however long it is. A copy would make the
/// ask O(keys) on the frame thread; `Keys::shares` is false for a copy.
#[test]
fn the_row_state_handed_to_a_worker_shares_the_ledger_it_does_not_copy_it() {
    for known in [600, 20_000] {
        let held = paging::RowState { ledger: Some(active(&rows_of(0..known), known)), ..Default::default() };
        let sent = held.clone();
        let (held, sent) = (held.ledger.unwrap(), sent.ledger.unwrap());
        assert!(sent.keys.shares(&held.keys), "{known} keys: the worker carries the row's own ledger");
        assert_eq!(held.keys.index_len(), known, "and every key has its position");
    }
}

/// A worker that changes its clone takes its own copy; the row's ledger is not touched, and the
/// position of every key stays right through a middle insert, a drop and an append.
#[test]
fn changing_a_shared_ledger_copies_it_for_the_changer_and_keeps_positions_right() {
    let key = |n: usize| paging::LedgerKey::new(&n.to_string());
    let held = paging::Ledger::from_rows(&rows_of(0..1000), 1000);
    let mut worker = held.clone();
    assert!(worker.keys.shares(&held.keys));
    worker.note(&rows_of([5usize, 1000, 1001, 6].into_iter()));
    worker.keys.retain(|k| *k != key(3));
    worker.keys.push(key(2000));
    assert!(!worker.keys.shares(&held.keys), "the changer holds its own copy");
    assert_eq!(held.keys.len(), 1000, "and the row's ledger is untouched");
    for (at, k) in worker.keys.iter().enumerate() {
        assert_eq!(worker.keys.position_of(k), Some(at));
    }
    assert_eq!(worker.keys.index_len(), worker.keys.len());
    assert_eq!(worker.position("1000"), Some(5), "a new key lands beside the known row it sat next to");
}

/// Bytes the ledger costs per 10 000 keys: the keys, and the index beside them.
#[test]
fn a_ledger_costs_sixteen_bytes_a_key_and_an_index_entry() {
    assert_eq!(std::mem::size_of::<paging::LedgerKey>(), 16);
    let ledger = paging::Ledger::from_rows(&rows_of(0..10_000), 10_000);
    assert_eq!(ledger.keys.index_len(), 10_000);
}

// ---- a deck page the system would not start ------------------------------------------------------

#[test]
fn a_launch_the_system_refused_is_not_a_failed_page() {
    let _guard = plx_base::testlock::serial();
    let mut owner = paged_deck(9, 100);
    let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &mut |_| false);
    for round in 0..6 {
        let source = &mut owner.state.srcs[0];
        assert!(!source.fetching);
        assert_eq!(source.retry_n, 0, "refusal {round}: a refused spawn is not one of the three failures");
        assert!(source.page.is_some(), "the page is still wanted");
        assert!(source.retry_s > 0.0, "but it backs off rather than spin");
        // The pump's retry: the same ask again, refused again.
        source.retry_s = 0.0;
        let _ = kick_with(owner.state.hub_gen, &owner.adapter, source, |_| false);
    }
    reset(&mut owner.state, &owner.adapter);
    plx_plex::plex::reset_servers_for_test();
}

// ---- the preview rule ----------------------------------------------------------------------------

fn preview_window(keys: &[usize], total: usize) -> Window {
    Window {
        items: keys.iter().map(|key| row(0, &key.to_string())).collect(),
        positions: (0..keys.len()).collect(),
        end: keys.len(),
        total,
        more: true,
        row: paging::preview_state("movie.genre", "/hubs/sections/1/genre/7"),
        ..Default::default()
    }
}

/// One ask against a window, the way the worker makes it.
fn move_row(window: &Window, before: bool, list: impl FnMut(usize, usize) -> Option<Container>,
    many: impl FnMut(&[String]) -> Option<Container>) -> Window {
    let start = if before { window.offset } else { window.end.max(window.offset + window.items.len()) };
    let (rows, info, row) = paging::read_row(sid(0), &paging::Ask { start, before, hidden: &[] },
        Some((window.rows(), window.info())), window.row.clone(), 0, list, many).unwrap();
    Window::of(rows, info, row)
}

fn walk_forward(mut shelf: Window, mut list: impl FnMut(usize, usize) -> Option<Container>) -> (Window, Vec<Vec<String>>) {
    let mut windows = vec![shelf.keys()];
    for _ in 0..400 {
        if !shelf.more { break; }
        let next = move_row(&shelf, false, &mut list, batch(|_| true));
        assert!(next.items.len() <= 24);
        if next.more && next.offset == shelf.offset && next.end <= shelf.end { shelf = next; break; }
        windows.push(next.keys());
        shelf = next;
    }
    (shelf, windows)
}

fn assert_each_once(windows: &[Vec<String>], expected: usize) {
    let mut seen = std::collections::HashSet::new();
    let mut previous = std::collections::HashSet::new();
    for window in windows {
        for key in window {
            if !previous.contains(key) { assert!(seen.insert(key.clone()), "{key} was shown twice"); }
        }
        previous = window.iter().cloned().collect();
    }
    assert_eq!(seen.len(), expected, "every item was reached");
}

#[test]
fn a_500_card_row_whose_listing_starts_with_its_preview_walks_to_its_end_and_back() {
    let _guard = plx_base::testlock::serial();
    let len = 500;
    let listing = |start: usize, size: usize| Some(container(start, len, start..(start + size).min(len)));
    let first = preview_window(&(0..12).collect::<Vec<_>>(), len);
    let (end, windows) = walk_forward(first, listing);
    assert_eq!(end.row.mode, paging::RowMode::Head, "the listing's head is the preview");
    assert!(end.row.ledger.as_ref().is_some_and(|ledger| !ledger.active), "a stable listing never needs its ledger");
    assert_each_once(&windows, len);
    assert_eq!(end.keys().last().unwrap(), "499");
    assert!(!end.more);
    let mut shelf = end;
    for expected in windows.iter().rev().skip(1) {
        shelf = move_row(&shelf, true, listing, batch(|_| true));
        assert_eq!(shelf.keys(), *expected);
    }
    assert_eq!(shelf.offset, 0);
    assert_eq!(shelf.keys()[0], "0");
}

#[test]
fn a_random_hub_in_sample_mode_shows_every_item_exactly_once() {
    let _guard = plx_base::testlock::serial();
    let len = 100;
    let sample = [37, 5, 88, 61, 2, 99, 14, 70, 23, 46, 80, 9];
    let listing = |start: usize, size: usize| Some(container(start, len, start..(start + size).min(len)));
    let first = preview_window(&sample, len);
    let (end, windows) = walk_forward(first, listing);
    assert_eq!(end.row.mode, paging::RowMode::Sample(sample.iter().map(usize::to_string).collect()),
        "the preview's keys are kept");
    assert_each_once(&windows, len);
    assert_eq!(windows[1][..12], sample.iter().map(usize::to_string).collect::<Vec<_>>()[..],
        "the preview is the head of the row");
    assert!(!end.more);
    assert_eq!(end.total, len, "the count the heading shows is the listing's, not the row's longer one");
    // And back to the start: the window's first twelve are the preview again, read by key.
    let mut shelf = end;
    for _ in 0..windows.len() {
        if shelf.offset == 0 { break; }
        shelf = move_row(&shelf, true, listing, batch(|_| true));
        assert!(shelf.items.len() <= 24);
    }
    assert_eq!(shelf.offset, 0);
    assert_eq!(shelf.keys()[..12], sample.iter().map(usize::to_string).collect::<Vec<_>>()[..]);
}

#[test]
fn a_row_with_a_key_the_pager_does_not_admit_keeps_its_preview_and_says_so_once() {
    let _guard = plx_base::testlock::serial();
    let kind = "test.unadmitted.hub";
    let key = "/playlists/9/items";
    assert!(!plx_plex::plex::is_pageable_hub_key(key));
    let line = unpaged_line(kind, key).expect("the first sighting is logged");
    assert!(line.contains(kind) && line.contains(key));
    assert!(unpaged_line(kind, key).is_none(), "and only the first");
}
