//! The Continue Watching row through the Home store: servers' lanes merged into one row that pages
//! past its preview, a server that fails, and the edits the deck takes locally.

use super::*;
use super::test_support::*;

type Container = plx_plex::plex::MediaContainer;

/// One server's Continue Watching listing, newest first: `(rating key, last viewed)`.
struct Listing {
    items: Vec<(String, i64)>,
}

impl Listing {
    fn new(slot: u16, viewed: impl Iterator<Item = i64>) -> Listing {
        Listing { items: viewed.enumerate().map(|(i, v)| (format!("s{slot}-{i}"), v)).collect() }
    }

    fn page(&self, start: usize, size: usize) -> Option<Container> {
        let metadata: Vec<_> = self.items.iter().skip(start).take(size).map(|(key, viewed)| serde_json::json!({
            "ratingKey": key, "type": "movie", "title": "Movie", "thumb": "/poster", "lastViewedAt": viewed}))
            .collect();
        serde_json::from_value(serde_json::json!({"offset": start, "totalSize": self.items.len(),
            "Metadata": metadata})).ok()
    }

    /// The source a refresh would build from this listing: the preview, then the lookahead page.
    fn source(&self, slot: u16) -> Src {
        let preview = self.page(0, 12).unwrap();
        let hub = serde_json::json!({"hubIdentifier": "continueWatching", "more": self.items.len() > 12,
            "Metadata": preview.metadata.iter().map(|m| serde_json::json!({
                "ratingKey": m.rating_key, "type": "movie", "title": "Movie", "thumb": "/poster",
                "lastViewedAt": m.last_viewed_at})).collect::<Vec<_>>(), "totalSize": self.items.len()});
        let cw: Container = serde_json::from_value(serde_json::json!({"Hub": [hub]})).unwrap();
        let mut build = project(&Container::default(), &cw, sid(slot));
        with_lookahead(&mut build, sid(slot), |start, size| self.page(start, size));
        src(slot, "", HubState::Ready, Some(build))
    }
}

fn deck_owner(listings: &[&Listing]) -> Owner {
    deck_owner_at(listings, &(0..listings.len() as i32).map(|i| 9 + i).collect::<Vec<_>>())
}

/// [`deck_owner`] with each server registered at the loopback port given for it.
fn deck_owner_at(listings: &[&Listing], ports: &[i32]) -> Owner {
    plx_plex::plex::reset_servers_for_test();
    let mut srcs = Vec::new();
    for (i, listing) in listings.iter().enumerate() {
        let slot = plx_plex::plex::register_for_test(&format!("deck-{i}"), "127.0.0.1", ports[i], "synthetic", "fixture").raw();
        srcs.push(listing.source(slot));
    }
    settle_deck(&mut srcs, false);
    let mut owner = Owner::default();
    seed(&mut owner.state, srcs);
    owner
}

fn expected(listings: &[&Listing]) -> Vec<String> {
    let mut all: Vec<(i64, usize, usize, String)> = Vec::new();
    for (i, listing) in listings.iter().enumerate() {
        for (at, (key, viewed)) in listing.items.iter().enumerate() { all.push((-viewed, i, at, key.clone())); }
    }
    all.sort();
    all.into_iter().map(|item| item.3).collect()
}

/// Asks for a move and answers each request the way its worker would. `fail` is the listing index
/// whose server does not answer.
fn move_deck(owner: &mut Owner, listings: &[&Listing], before: bool, fail: Option<usize>) {
    let mut held = Vec::new();
    let _ = request_deck_page(&mut owner.state, &owner.adapter, before, &BrowseScope::standalone(),
        &mut |request| { held.push(request); true });
    for request in held {
        let at = owner.state.srcs.iter().position(|s| s.sid == request.sid).unwrap();
        let listing = listings[at];
        let build = if fail == Some(at) { None } else {
            let (mut lane, hidden) = request.lane.clone().unwrap();
            let read = if before {
                deck::read_behind(request.sid, &mut lane, deck::PAGE, &hidden, |s, n| listing.page(s, n), |_| None)
            } else {
                deck::read_ahead(request.sid, &mut lane, deck::PAGE, &hidden, |s, n| listing.page(s, n))
            };
            read.ok().map(|()| SourceBuild { lane, ..SourceBuild::default() })
        };
        let landing = request.complete(build);
        let landing = record::decode(record::encode(&landing), |_| plx_plex::plex::client_for(landing.sid)).unwrap();
        let _ = super::land(&mut owner.state, &owner.adapter, &landing);
    }
}

#[test]
fn the_row_reaches_every_in_progress_item_of_every_server_and_comes_back() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..40).map(|i| 9000 - i * 20));
    let b = Listing::new(1, (0..30).map(|i| 8990 - i * 20));
    let listings = [&a, &b];
    let mut owner = deck_owner(&listings);
    let want = expected(&listings);
    assert_eq!(rks(&owner.state, 0), want[..24].to_vec());
    let mut shown = rks(&owner.state, 0);
    for _ in 0..20 {
        move_deck(&mut owner, &listings, false, None);
        let window = rks(&owner.state, 0);
        assert!(window.len() <= MAX_SHELF_ITEMS);
        for key in window { if !shown.contains(&key) { shown.push(key); } }
    }
    assert_eq!(shown, want, "every item, in the order of a full sort, once");
    assert!(!hubs(&owner.state)[0].more, "nothing after the last card");
    for _ in 0..20 { move_deck(&mut owner, &listings, true, None); }
    assert_eq!(rks(&owner.state, 0), want[..24].to_vec());
    assert_eq!(hubs(&owner.state)[0].offset, 0);
    plx_plex::plex::reset_servers_for_test();
}

/// The deck's page ask rides `HubsCmd::Page` like any Home row's, so it is refused the same way when
/// it names a window the deck has since moved, and honoured from the window that stands.
#[test]
fn a_deck_ask_computed_from_a_window_the_deck_has_since_moved_is_refused() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let b = Listing::new(1, (0..60).map(|i| 8990 - i * 20));
    let listings = [&a, &b];
    let mut owner = deck_owner(&listings);
    let cmd = |seen: u32| Some(crate::stores::hubs::HubsCmd::Page { sid: sid(0), id: DECK_ID.into(), key: String::new(),
        before: false, seen });
    let seen = hubs_snapshot(&owner.state).view().generation;
    move_deck(&mut owner, &listings, false, None);
    let moved = rks(&owner.state, 0);
    let now = hubs_snapshot(&owner.state).view().generation;
    assert_ne!(seen, now, "the landing published a new window");
    let mut launched = 0;
    let _ = controlled_work(&mut owner.state, &owner.adapter, cmd(seen), 0.0, &mut |_| { launched += 1; true });
    assert_eq!(launched, 0, "the ask names a window the deck no longer holds");
    assert!(owner.state.deck_ask.is_none());
    assert_eq!(rks(&owner.state, 0), moved);
    let _ = controlled_work(&mut owner.state, &owner.adapter, cmd(now), 0.0, &mut |_| { launched += 1; true });
    assert!(launched > 0, "from the window that stands it is honoured");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_server_that_does_not_answer_does_not_stop_the_others() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let b = Listing::new(1, (0..60).map(|i| 8990 - i * 20));
    let listings = [&a, &b];
    let mut owner = deck_owner(&listings);
    move_deck(&mut owner, &listings, false, None);
    let held = rks(&owner.state, 0);
    move_deck(&mut owner, &listings, false, Some(1));
    assert!(owner.state.deck_ask.is_none(), "the move ran without waiting for the server in retry");
    let window = rks(&owner.state, 0);
    assert_ne!(window, held, "the deck moved");
    assert!(window.iter().any(|key| key.starts_with("s0-") && !held.contains(key)), "the healthy server's cards came in");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_card_removed_from_the_deck_leaves_the_window_and_the_next_page_repeats_nothing() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    move_deck(&mut owner, &listings, false, None);
    let gone = rks(&owner.state, 0)[3].clone();
    let sid0 = owner.state.srcs[0].sid;
    assert!(edit_item(&mut owner.state, &ViewAt::leaf(sid0, &gone), ViewEdit::LeftDeck));
    assert!(!rks(&owner.state, 0).contains(&gone));
    // The server drops it too, as `removeFromContinueWatching` does.
    let a = Listing { items: a.items.iter().filter(|(key, _)| *key != gone).cloned().collect() };
    let listings = [&a];
    let mut shown = rks(&owner.state, 0);
    for _ in 0..10 {
        let held = rks(&owner.state, 0);
        move_deck(&mut owner, &listings, false, None);
        for key in rks(&owner.state, 0) {
            if !held.contains(&key) { assert!(!shown.contains(&key), "{key} came back"); shown.push(key); }
        }
    }
    assert!(shown.iter().all(|key| *key != gone));
    assert_eq!(shown.len(), 59 - 12, "everything past the first page, once");
    plx_plex::plex::reset_servers_for_test();
}

/// Moves forward until a move has to read, and returns that read's requests with their worker
/// answers, not yet landed. The moves before it are answered and landed in full.
fn read_in_flight(owner: &mut Owner, listings: &[&Listing]) -> Vec<(HubRequest, Option<SourceBuild>)> {
    let mut held = Vec::new();
    for _ in 0..10 {
        let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &BrowseScope::standalone(),
            &mut |request| { held.push(request); true });
        if !held.is_empty() { break; }
    }
    assert!(!held.is_empty(), "no move needed a read");
    held.into_iter().map(|request| {
        let at = owner.state.srcs.iter().position(|s| s.sid == request.sid).unwrap();
        let (mut lane, hidden) = request.lane.clone().unwrap();
        let listing = listings[at];
        deck::read_ahead(request.sid, &mut lane, deck::PAGE, &hidden, |s, n| listing.page(s, n)).unwrap();
        (request, Some(SourceBuild { lane, ..SourceBuild::default() }))
    }).collect()
}

fn land_all(owner: &mut Owner, answers: Vec<(HubRequest, Option<SourceBuild>)>) {
    for (request, build) in answers {
        let _ = super::land(&mut owner.state, &owner.adapter, &request.complete(build));
    }
}

#[test]
fn a_card_removed_while_a_deck_page_is_in_flight_does_not_come_back_when_it_lands() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let answers = read_in_flight(&mut owner, &listings);
    let gone = rks(&owner.state, 0).pop().unwrap();
    let sid0 = owner.state.srcs[0].sid;
    owner.state.ledger.record(&ViewAt::leaf(sid0, &gone), ViewEdit::LeftDeck);
    assert!(edit_item(&mut owner.state, &ViewAt::leaf(sid0, &gone), ViewEdit::LeftDeck));
    assert!(answers[0].1.as_ref().unwrap().lane.rows.iter().any(|row| row.m.rk == gone), "the read holds the card");
    land_all(&mut owner, answers);
    let lane = &owner.state.srcs[0].last.as_ref().unwrap().lane;
    assert!(lane.rows.iter().all(|row| row.m.rk != gone), "the landing put the removed card back in the lane");
    assert!(!rks(&owner.state, 0).contains(&gone), "the removed card is back in the row");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_card_marked_watched_while_a_deck_page_is_in_flight_stays_watched_when_it_lands() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let answers = read_in_flight(&mut owner, &listings);
    let marked = rks(&owner.state, 0).pop().unwrap();
    let sid0 = owner.state.srcs[0].sid;
    owner.state.ledger.record(&ViewAt::leaf(sid0, &marked), ViewEdit::Watched(true));
    assert!(edit_item(&mut owner.state, &ViewAt::leaf(sid0, &marked), ViewEdit::Watched(true)));
    land_all(&mut owner, answers);
    let lane = &owner.state.srcs[0].last.as_ref().unwrap().lane;
    assert!(lane.rows.iter().any(|row| row.m.rk == marked), "the landed lane holds the card");
    assert!(lane.rows.iter().filter(|row| row.m.rk == marked).all(|row| row.m.watched), "the landing undid the mark");
    plx_plex::plex::reset_servers_for_test();
}

/// A plain-HTTP server on a loopback port that answers Continue Watching (the hub and its listing)
/// from a listing, and `/hubs` with one Recently Added row of three movies. Stops when dropped.
struct Loopback {
    port: i32,
    /// Continue Watching listing pages served.
    hits: Arc<std::sync::atomic::AtomicUsize>,
    /// Reads of the Recently Added row's own listing.
    rows: Arc<std::sync::atomic::AtomicUsize>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Loopback {
    fn serve(listing: &Listing) -> Option<Loopback> {
        use std::io::{Read, Write};
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        listener.set_nonblocking(true).ok()?;
        let port = i32::from(listener.local_addr().ok()?.port());
        let items = listing.items.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let quit = Arc::clone(&stop);
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let served = Arc::clone(&hits);
        let rows = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let row_reads = Arc::clone(&rows);
        let thread = std::thread::spawn(move || {
            while !quit.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                };
                let items = items.clone();
                let served = Arc::clone(&served);
                let row_reads = Arc::clone(&row_reads);
                std::thread::spawn(move || {
                    let _ = stream.set_nonblocking(false);
                    let mut head = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk) { Ok(0) | Err(_) => return, Ok(n) => head.extend_from_slice(&chunk[..n]) }
                    }
                    let line = String::from_utf8_lossy(&head);
                    let target = line.split_whitespace().nth(1).unwrap_or("");
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    let param = |name: &str| query.split('&').find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
                        .and_then(|value| value.parse::<usize>().ok());
                    let movies = |keys: &[(String, i64)], start: usize, size: usize| -> Vec<serde_json::Value> {
                        keys.iter().skip(start).take(size).map(|(key, viewed)| serde_json::json!({
                            "ratingKey": key, "type": "movie", "title": "Movie", "thumb": "/poster", "lastViewedAt": viewed})).collect()
                    };
                    let recent: Vec<(String, i64)> = (0..3).map(|i| (format!("new-{i}"), 0)).collect();
                    let (start, size) = (param("X-Plex-Container-Start").unwrap_or(0), param("X-Plex-Container-Size").unwrap_or(usize::MAX));
                    let body = match path {
                        "/hubs/continueWatching/items" => {
                            served.fetch_add(1, Ordering::AcqRel);
                            let metadata = movies(&items, start, size);
                            Some(serde_json::json!({"offset": start, "size": metadata.len(), "totalSize": items.len(), "Metadata": metadata}))
                        }
                        "/hubs/continueWatching" => Some(serde_json::json!({"Hub": [{"hubIdentifier": "continueWatching",
                            "more": items.len() > 12, "totalSize": items.len(), "Metadata": movies(&items, 0, 12)}]})),
                        "/hubs" => Some(serde_json::json!({"offset": 0, "size": 1, "totalSize": 1, "Hub": [{
                            "hubIdentifier": "home.movies.recent", "type": "movie", "key": "/hubs/home/recentlyAdded?type=1",
                            "title": "Recently Added Movies", "more": false, "Metadata": movies(&recent, 0, 3)}]})),
                        "/hubs/home/recentlyAdded" => {
                            row_reads.fetch_add(1, Ordering::AcqRel);
                            let metadata = movies(&recent, start, size);
                            Some(serde_json::json!({"offset": start, "size": metadata.len(), "totalSize": recent.len(), "Metadata": metadata}))
                        }
                        _ => None,
                    };
                    let reply = match body {
                        Some(body) => {
                            let body = serde_json::json!({"MediaContainer": body}).to_string();
                            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                        }
                        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = stream.write_all(reply.as_bytes());
                });
            }
        });
        Some(Loopback { port, hits, rows, stop, thread: Some(thread) })
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

/// A move whose reads go out through the real worker path: a spawned fetch, the HTTP client, the
/// landing the worker posts. Waits for every worker, then lands what they left.
fn move_deck_over_the_wire(owner: &mut Owner, before: bool) {
    let adapter = Arc::clone(&owner.adapter);
    let _ = request_deck_page(&mut owner.state, &adapter, before, &BrowseScope::standalone(),
        &mut |request| spawn_fetch(&adapter, request));
    let started = std::time::Instant::now();
    let mut landings = Vec::new();
    while owed_count_for_test(&adapter) > 0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "a worker never answered");
        landings.extend(take_landings(&adapter));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for landing in landings { let _ = super::land(&mut owner.state, &adapter, &landing); }
}

/// Waits for every worker and lands what it left, round after round, while landings start new
/// reads. Bounded, so a store that reads forever still returns.
fn settle_over_the_wire(owner: &mut Owner) {
    let adapter = Arc::clone(&owner.adapter);
    let started = std::time::Instant::now();
    for _ in 0..8 {
        let mut landings = Vec::new();
        while owed_count_for_test(&adapter) > 0 {
            assert!(started.elapsed() < std::time::Duration::from_secs(20), "a worker never answered");
            landings.extend(take_landings(&adapter));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        landings.extend(take_landings(&adapter));
        if landings.is_empty() { return; }
        for landing in landings { let _ = super::land(&mut owner.state, &adapter, &landing); }
    }
}

/// Home publishes Continue Watching only, so the store keeps no other row: one it kept would sit
/// outside the band Home holds, and the ring would give it up and read it again on every landing.
#[test]
fn a_refresh_keeps_no_row_but_continue_watching_and_reads_no_other_row() {
    use crate::stores::hubs::HubsCmd;
    let _guard = plx_base::testlock::serial();
    if !plx_net::net::global_init() { return; }
    let listing = Listing::new(0, (0..5).map(|i| 9000 - i * 20));
    let Some(server) = Loopback::serve(&listing) else { return };
    let mut owner = deck_owner_at(&[&listing], &[server.port]);
    let _ = run(&mut owner.state, &owner.adapter, HubsCmd::RefetchHubs);
    settle_over_the_wire(&mut owner);
    assert_eq!(owner.state.srcs[0].state, HubState::Ready, "the refresh landed");
    let _ = run(&mut owner.state, &owner.adapter, HubsCmd::Hold { lo: 0, hi: 0 });
    settle_over_the_wire(&mut owner);
    assert!(owner.state.srcs[0].last.as_ref().is_some_and(|build| build.shelves.is_empty()),
        "the store keeps a row Home does not show");
    assert_eq!(server.rows.load(std::sync::atomic::Ordering::Acquire), 0, "the Recently Added row was read");
    assert_eq!(owed_count_for_test(&owner.adapter), 0, "a read is still out");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_two_server_deck_reads_through_the_workers_to_its_end_and_back() {
    let _guard = plx_base::testlock::serial();
    if !plx_net::net::global_init() { return; }
    let a = Listing::new(0, (0..40).map(|i| 9000 - i * 20));
    let b = Listing::new(1, (0..30).map(|i| 8990 - i * 20));
    let (Some(first), Some(second)) = (Loopback::serve(&a), Loopback::serve(&b)) else { return };
    let listings = [&a, &b];
    let mut owner = deck_owner_at(&listings, &[first.port, second.port]);
    let want = expected(&listings);
    assert_eq!(rks(&owner.state, 0), want[..24].to_vec());
    let mut shown = rks(&owner.state, 0);
    for _ in 0..20 {
        move_deck_over_the_wire(&mut owner, false);
        let window = rks(&owner.state, 0);
        assert!(window.len() <= MAX_SHELF_ITEMS);
        for key in window { if !shown.contains(&key) { shown.push(key); } }
    }
    assert_eq!(shown, want, "every item of both servers, in the order of a full sort, once");
    assert!(!hubs(&owner.state)[0].more, "nothing after the last card");
    for _ in 0..20 { move_deck_over_the_wire(&mut owner, true); }
    assert_eq!(rks(&owner.state, 0), want[..24].to_vec(), "back at the head");
    for server in [&first, &second] {
        assert!(server.hits.load(std::sync::atomic::Ordering::Acquire) > 0, "the pages came over the wire");
    }
    assert_eq!(hubs(&owner.state)[0].offset, 0);
    plx_plex::plex::reset_servers_for_test();
}

/// The shelf takes an ask as answered when the store publishes, and Home resets the deck row's
/// asks on every Hubs notice, so the deck needs no landing count of its own (`HubRef::epoch` stays
/// 0 for it): every landing of a deck read, and a read that failed and let the deck move without
/// its server, commits a publication.
#[test]
fn every_landing_of_a_deck_read_publishes_so_the_row_needs_no_epoch_of_its_own() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..40).map(|i| 9000 - i * 20));
    let b = Listing::new(1, (0..30).map(|i| 8990 - i * 20));
    let listings = [&a, &b];
    let mut owner = deck_owner(&listings);
    let mut moves = 0;
    while hubs(&owner.state)[0].more && moves < 30 {
        let (gen, fail) = (owner.state.catalog_gen, (moves % 4 == 3).then_some(1));
        move_deck(&mut owner, &listings, false, fail);
        assert_ne!(owner.state.catalog_gen, gen, "move {moves} (failed server: {fail:?}) published");
        assert_eq!(hubs(&owner.state)[0].epoch, 0, "and the deck row counts nothing itself");
        moves += 1;
    }
    assert!(moves >= 4, "the walk took {moves} moves");
    plx_plex::plex::reset_servers_for_test();
}

fn page_cmd(before: bool, seen: u32) -> Option<crate::stores::hubs::HubsCmd> {
    Some(crate::stores::hubs::HubsCmd::Page { sid: sid(0), id: DECK_ID.into(), key: String::new(), before, seen })
}

#[test]
fn a_backward_deck_ask_computed_from_a_window_the_deck_has_since_moved_is_refused() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..80).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    move_deck(&mut owner, &listings, false, None);
    let seen = hubs_snapshot(&owner.state).view().generation;
    move_deck(&mut owner, &listings, false, None);
    let moved = rks(&owner.state, 0);
    let now = hubs_snapshot(&owner.state).view().generation;
    let mut launched = 0;
    let _ = controlled_work(&mut owner.state, &owner.adapter, page_cmd(true, seen), 0.0, &mut |_| { launched += 1; true });
    assert_eq!(launched, 0, "the ask names a window the deck no longer holds");
    assert!(owner.state.deck_ask.is_none());
    assert_eq!(rks(&owner.state, 0), moved);
    let _ = controlled_work(&mut owner.state, &owner.adapter, page_cmd(true, now), 0.0, &mut |_| { launched += 1; true });
    assert_eq!(launched, 1, "from the window that stands it is honoured");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_deck_whose_every_landing_meets_a_stale_ask_still_reaches_its_last_card() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..300).map(|i| 90_000 - i));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let mut shown = rks(&owner.state, 0);
    for _ in 0..100 {
        if !hubs(&owner.state)[0].more { break; }
        let seen = hubs_snapshot(&owner.state).view().generation;
        move_deck(&mut owner, &listings, false, None);
        let window = rks(&owner.state, 0);
        let _ = controlled_work(&mut owner.state, &owner.adapter, page_cmd(false, seen), 0.0,
            &mut |_| panic!("the ask of the landing's own frame names the window it replaced"));
        assert_eq!(rks(&owner.state, 0), window, "and moves nothing");
        for key in window { if !shown.contains(&key) { shown.push(key); } }
    }
    assert_eq!(shown, expected(&listings));
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_1200_card_deck_is_walked_to_its_end_and_back_without_growing_the_catalog() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..1200).map(|i| 90_000 - i));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let want = expected(&listings);
    let out = (12..=1176).step_by(12).map(|at| (at, false));
    let back = (0..1176).step_by(12).rev().map(|at| (at, true));
    for (at, before) in out.chain(back) {
        if at == 1164 && before { assert!(!hubs(&owner.state)[0].more, "nothing after the last card"); }
        move_deck(&mut owner, &listings, before, None);
        assert_eq!(rks(&owner.state, 0), want[at..at + MAX_SHELF_ITEMS], "before: {before}");
        assert_eq!(hubs(&owner.state)[0].offset, at);
        assert_eq!(catalog(&owner.state).len(), MAX_SHELF_ITEMS, "the catalog holds the window and nothing else");
    }
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_short_or_empty_last_deck_page_stops_further_reads() {
    let _guard = plx_base::testlock::serial();
    for left in [MAX_SHELF_ITEMS, 30] {
        let promised = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
        let mut owner = deck_owner(&[&promised]);
        assert!(hubs(&owner.state)[0].more, "premise: the server named more than the window");
        let now = Listing { items: promised.items[..left].to_vec() };
        move_deck(&mut owner, &[&now], false, None);
        let window = rks(&owner.state, 0);
        assert_eq!(window.last(), Some(&now.items[left - 1].0), "{left} left: the last card is reached");
        assert!(!hubs(&owner.state)[0].more, "{left} left: nothing after it");
        let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &BrowseScope::standalone(),
            &mut |_| panic!("the end of the listing was read again"));
        assert_eq!(rks(&owner.state, 0), window);
    }
    plx_plex::plex::reset_servers_for_test();
}

fn withdraw_deck_ask(owner: &mut Owner) {
    let cancel = crate::stores::hubs::HubsCmd::CancelPage { sid: sid(0), id: DECK_ID.into(), key: String::new() };
    let _ = controlled_work(&mut owner.state, &owner.adapter, Some(cancel), 0.0, &mut |_| panic!("a withdrawal reads nothing"));
}

#[test]
fn a_repeated_deck_ask_while_its_read_is_in_flight_starts_no_second_read() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let before = rks(&owner.state, 0);
    let answers = read_in_flight(&mut owner, &listings);
    for _ in 0..5 {
        let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &BrowseScope::standalone(),
            &mut |_| panic!("a repeat while the read is out starts nothing"));
    }
    assert!(owner.state.srcs[0].fetching, "the one read is still the one out");
    assert_eq!(rks(&owner.state, 0), before);
    land_all(&mut owner, answers);
    assert_ne!(rks(&owner.state, 0), before, "and it moved the window");
    let source = &owner.state.srcs[0];
    assert!(owner.state.deck_ask.is_none() && !source.fetching && source.page.is_none(), "answered once");
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn rocking_across_the_deck_edge_never_has_two_reads_in_flight() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let before = rks(&owner.state, 0);
    let withdrawn = read_in_flight(&mut owner, &listings);
    for _ in 0..3 {
        withdraw_deck_ask(&mut owner);
        let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &BrowseScope::standalone(),
            &mut |_| panic!("two reads of the deck are out at once"));
        assert_eq!(rks(&owner.state, 0), before, "nothing was read, so nothing moves");
    }
    land_all(&mut owner, withdrawn);
    let again = read_in_flight(&mut owner, &listings);
    assert_eq!(again.len(), 1, "with the first read over, the ask starts one");
    land_all(&mut owner, again);
    assert_ne!(rks(&owner.state, 0), before);
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_withdrawn_deck_read_is_discarded_and_frees_the_deck_when_it_lands() {
    let _guard = plx_base::testlock::serial();
    let a = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let listings = [&a];
    let mut owner = deck_owner(&listings);
    let before = rks(&owner.state, 0);
    let answers = read_in_flight(&mut owner, &listings);
    withdraw_deck_ask(&mut owner);
    land_all(&mut owner, answers);
    assert_eq!(rks(&owner.state, 0), before, "a withdrawn landing changes nothing");
    assert_eq!(owner.state.srcs[0].retry_n, 0, "and blames nobody");
    move_deck(&mut owner, &listings, false, None);
    assert_ne!(rks(&owner.state, 0), before, "the deck can be asked again once the old read is over");
    plx_plex::plex::reset_servers_for_test();
}

fn sparse_items(start: usize, size: usize) -> Vec<serde_json::Value> {
    (start..(start + size).min(240)).map(|i| serde_json::json!({
        "ratingKey": i.to_string(), "type": "movie", "title": "Movie", "thumb": "/poster",
        "lastViewedAt": 9000 - i as i64, "librarySectionID": if i % 8 == 0 { 7 } else { 8 }})).collect()
}

fn sparse_page(start: usize, size: usize) -> Option<Container> {
    serde_json::from_value(serde_json::json!({"offset": start, "totalSize": 240,
        "Metadata": sparse_items(start, size)})).ok()
}

#[test]
fn paging_a_deck_with_a_hidden_library_keeps_its_first_visible_card() {
    let _guard = plx_base::testlock::serial();
    plx_plex::plex::reset_servers_for_test();
    let server = plx_plex::plex::register_for_test("deck-sparse", "127.0.0.1", 9, "synthetic", "fixture");
    let cw: Container = serde_json::from_value(serde_json::json!({"Hub": [{"hubIdentifier": "continueWatching",
        "more": true, "totalSize": 240, "Metadata": sparse_items(0, 12)}]})).unwrap();
    let mut build = project(&Container::default(), &cw, server);
    with_lookahead(&mut build, server, sparse_page);
    let mut srcs = vec![src(server.raw(), "", HubState::Ready, Some(build))];
    settle_deck(&mut srcs, false);
    let mut owner = Owner::default();
    seed(&mut owner.state, srcs);
    let scope = BrowseScope { sections_gen: 1, pins: vec![(server, 7, true), (server, 8, false)] };
    sync_roster_with_scope(&mut owner.state, &scope);
    assert_eq!(rks(&owner.state, 0), ["0", "8", "16"], "premise: three cards show, so the first is already near the end");

    let seen = owner.state.catalog_gen;
    let mut held = Vec::new();
    let _ = controlled_work_with_scope(&mut owner.state, &owner.adapter, page_cmd(false, seen), 0.0, &scope,
        &mut |request| { held.push(request); true });
    let request = held.pop().expect("the deck reads on");
    let (mut lane, hidden) = request.lane.clone().unwrap();
    deck::read_ahead(request.sid, &mut lane, deck::PAGE, &hidden, sparse_page).unwrap();
    let landing = request.complete(Some(SourceBuild { lane, ..SourceBuild::default() }));
    let _ = step_landings_with_scope(&mut owner.state, &owner.adapter, None, || vec![landing], &scope,
        &mut |_| panic!("landing must not launch"));

    let window = rks(&owner.state, 0);
    assert!(window.len() > 3 && window.len() <= MAX_SHELF_ITEMS, "{window:?}");
    assert!((0..window.len()).all(|c| hub_item(&owner.state, 0, c).is_some_and(|m| m.sec == 7)));
    assert!(window.contains(&"0".to_string()), "the page pushed out the card in focus: {window:?}");
    plx_plex::plex::reset_servers_for_test();
}

fn refetch_a_moved_deck(new_token: Option<&str>) -> Option<(Owner, Vec<String>, Vec<String>)> {
    if !plx_net::net::global_init() { return None; }
    let listing = Listing::new(0, (0..60).map(|i| 9000 - i * 20));
    let server = Loopback::serve(&listing)?;
    let mut owner = deck_owner_at(&[&listing], &[server.port]);
    let head = rks(&owner.state, 0);
    for _ in 0..2 { move_deck_over_the_wire(&mut owner, false); }
    let moved = rks(&owner.state, 0);
    assert_ne!(moved, head, "premise: the deck has moved");
    for row in &mut owner.state.srcs[0].last.as_mut().unwrap().lane.rows { Arc::make_mut(&mut row.m).title = "Stale".into(); }
    if let Some(token) = new_token { plx_plex::plex::client_for(owner.state.srcs[0].sid).unwrap().set_token(token); }
    let _ = run(&mut owner.state, &owner.adapter, crate::stores::hubs::HubsCmd::RefetchHubs);
    settle_over_the_wire(&mut owner);
    assert_eq!(owner.state.srcs[0].state, HubState::Ready, "the refetch landed");
    assert!((0..hub_len(&owner.state, 0)).all(|c| hub_item(&owner.state, 0, c).is_some_and(|m| m.title == "Movie")),
        "every card is the server's present answer");
    Some((owner, head, moved))
}

#[test]
fn a_refetch_reloads_the_deck_where_it_stood() {
    let _guard = plx_base::testlock::serial();
    let Some((owner, _, moved)) = refetch_a_moved_deck(None) else { return };
    assert_eq!(rks(&owner.state, 0), moved);
    assert_eq!(hubs(&owner.state)[0].offset, 24);
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn a_refetch_under_a_new_token_starts_the_deck_at_its_head() {
    let _guard = plx_base::testlock::serial();
    let Some((owner, head, _)) = refetch_a_moved_deck(Some("another-synthetic-token")) else { return };
    assert_eq!(rks(&owner.state, 0), head, "the last profile's place in the deck is not the new one's");
    assert_eq!(hubs(&owner.state)[0].offset, 0);
    plx_plex::plex::reset_servers_for_test();
}
