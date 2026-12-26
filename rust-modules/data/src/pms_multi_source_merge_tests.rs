//! Multi-server Home merge: source projection, roster scoping, per-source failure isolation, and
//! shared budgets.

use super::*;
#[allow(unused_imports)]
use super::test_support::*;
use super::test_support::land;

/// The STAMPING contract, and the linchpin under every `(sid, rk)` test in the crate: if
/// `project_deck` did not stamp the server it was asked of onto every row, two servers' item `1`
/// would be one item to the whole app.
#[test]
fn every_row_a_source_projects_is_stamped_with_the_server_it_was_asked_of() {
    let project = |title: &str, server: ServerId| {
        let body = format!(r#"{{"MediaContainer":{{"Hub":[{{"type":"mixed","hubIdentifier":"continueWatching",
            "title":"Continue Watching","Metadata":[{{"ratingKey":"1","type":"movie","title":"{title}",
            "thumb":"/t.jpg","art":"/a.jpg"}}]}}]}}}}"#);
        let mc = serde_json::from_str::<plx_plex::plex::Envelope>(&body).expect("a PMS body parses").media_container;
        let mut build = SourceBuild::default();
        project_deck(&mut build, &mc, server);
        build
    };
    let (ours, theirs) = (sid(3), sid(4));
    let b = project("Ours", ours);
    assert_eq!(b.cw.iter().map(|c| (c.m.sid, c.m.rk.as_str())).collect::<Vec<_>>(), [(ours, "1")],
        "the row names the server it came from");

    // the same wire body parsed for ANOTHER server must not produce rows that compare equal to
    // the first server's, and with a MERGED Home the two sit in one catalog
    let b2 = project("Theirs", theirs);
    let (m1, m2) = (&b.cw[0].m, &b2.cw[0].m);
    assert!(
        !plx_plex::plex::same_item((m1.sid, &m1.rk), (m2.sid, &m2.rk)),
        "one ratingKey from two servers must never alias"
    );

    let (cat, hubs) = merge(&[
        src(3, "", HubState::Ready, Some(b)),
        src(4, "friend", HubState::Ready, Some(b2)),
    ]);
    assert_eq!((cat.len(), hubs.len()), (2, 1), "both cards survive the merge, in one row");
}

#[test]
fn one_failing_source_still_commits_the_other() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    seed(&mut o.state, vec![
        src(0, "", HubState::Loading, None),
        src(1, "friend", HubState::Loading, None),
    ]);

    land(&o.state, &o.adapter, 0, Some(built(0, &[(9, "a1"), (8, "a2")])));
    land(&o.state, &o.adapter, 1, None);
    pump(&mut o.state, &o.adapter, 0.0);

    assert_eq!(hub_state(&o.state), HubState::Ready, "one server answering is an answered Home");
    assert_eq!(hub_count(&o.state), 1);
    assert_eq!(rks(&o.state, 0), ["a1", "a2"], "the dead share contributes nothing");
    let s = &o.state.srcs;
    assert_eq!(s[0].state, HubState::Ready);
    assert_eq!(s[1].state, HubState::Failed);
    assert!(s[1].retry_s > 0.0, "the share retries on its own ladder…");
    assert_eq!(s[0].retry_s, 0.0, "…and the working server owes nothing");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn the_same_rating_key_on_two_servers_is_two_continue_watching_cards() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut srcs = vec![
        src(0, "", HubState::Ready, Some(built(0, &[(100, "1")]))),
        src(1, "friend", HubState::Ready, Some(built(1, &[(900, "1")]))),
    ];
    settle_deck(&mut srcs, false);
    seed(&mut o.state, srcs);
    let cards: Vec<(ServerId, String)> = (0..hub_len(&o.state, 0))
        .map(|c| hub_item(&o.state, 0, c).map(|m| (m.sid, m.rk.clone())).unwrap()).collect();
    assert_eq!(cards, [(sid(1), "1".to_string()), (sid(0), "1".to_string())],
        "one rating key, two servers, two films, the one watched last first");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn a_failing_source_leaves_a_populated_home_completely_intact() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut srcs = vec![
        src(0, "", HubState::Ready, Some(built(0, &[(9, "own-new"), (3, "own-old")]))),
        src(1, "friend", HubState::Ready, Some(built(1, &[(5, "their-cw")]))),
    ];
    settle_deck(&mut srcs, false);
    seed(&mut o.state, srcs);
    let before = rks(&o.state, 0);
    assert_eq!(before, ["own-new", "their-cw", "own-old"], "premise: both servers are in the deck");

    land(&o.state, &o.adapter, 1, None);
    pump(&mut o.state, &o.adapter, 0.0);

    assert_eq!(o.state.srcs[1].state, HubState::Failed, "the share stopped answering");
    assert_eq!(rks(&o.state, 0), before, "and not one card moved");
    assert_eq!(hub_count(&o.state), 1);
    assert_eq!(hub_state(&o.state), HubState::Ready, "Home is not failed while a source is answering");
    assert_eq!(o.state.srcs[0].retry_s, 0.0, "the working source owes no backoff");
    reset(&mut o.state, &o.adapter);
}

/// A PARTIAL landing repaints. A settled Home stops presenting entirely (`plx_machine::idle`), so a
/// source arriving seconds after the owned server did — which is the normal shape of this
/// feature, not an edge case — would otherwise draw its shelves invisibly until the next
/// keypress. The failure half matters just as much: a retry that fails changes the status
/// caption under an empty Home.
#[test]
fn a_source_landing_repaints_a_settled_home() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    plx_machine::idle::set_enabled(true);
    seed(&mut o.state, vec![
        src(0, "", HubState::Ready, Some(build_test(1))),
        src(1, "friend", HubState::Loading, None),
    ]);

    for (what, build) in [
        ("a share arriving", Some(build_test(2))),
        ("a share failing", None),
    ] {
        plx_machine::idle::should_present(0); // takes-and-clears whatever was already pending
        assert!(
            !plx_machine::idle::should_present(0),
            "the panel is settled with nothing happening"
        );
        land(&o.state, &o.adapter, 1, build);
        pump(&mut o.state, &o.adapter, 0.0);
        assert!(
            plx_machine::idle::should_present(0),
            "{what} must invalidate the frame"
        );
    }
    reset(&mut o.state, &o.adapter);
}

/// The total-failure read-out is reserved for a total failure. Any source answering makes Home
/// answered; a mix of failed and still-loading is still loading.
#[test]
fn only_every_source_failing_reads_as_a_failed_home() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    seed(&mut o.state, vec![
        src(0, "", HubState::Failed, None),
        src(1, "friend", HubState::Loading, None),
    ]);
    assert_eq!(
        hub_state(&o.state),
        HubState::Loading,
        "one source still trying is not a dead Home"
    );

    seed(&mut o.state, vec![
        src(0, "", HubState::Failed, None),
        src(1, "friend", HubState::Ready, None),
    ]);
    assert_eq!(
        hub_state(&o.state),
        HubState::Ready,
        "a share being down says nothing about our own"
    );

    seed(&mut o.state, vec![
        src(0, "", HubState::Failed, None),
        src(1, "friend", HubState::Failed, None),
    ]);
    assert_eq!(
        hub_state(&o.state),
        HubState::Failed,
        "everything down IS the whole-screen case"
    );
    reset(&mut o.state, &o.adapter);
}

/// Continue Watching is ONE shelf across every source, ordered by when the owner last watched —
/// so a borrowed item legitimately holds first position, and the heading therefore cannot claim
/// an owner. It carries no annotation at all. This is the official client's own shape: the
/// owner's screenshots show a friend's films sitting BETWEEN their own, in one row.
#[test]
fn continue_watching_merges_across_sources_by_last_viewed() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    seed(&mut o.state, vec![
        src(
            0,
            "",
            HubState::Ready,
            Some(built(0, &[(300, "own-old"), (100, "own-oldest")])),
        ),
        src(
            1,
            "friend",
            HubState::Ready,
            Some(built(1, &[(900, "their-new"), (200, "their-mid")])),
        ),
    ]);

    assert_eq!(hub_count(&o.state), 1, "one deck, not one per server");
    assert_eq!(hub_title(&o.state, 0), "Continue Watching");
    // The timestamps INTERLEAVE on purpose: a per-source concatenation, which is what the
    // obvious implementation of "merge" does, would give own-old, own-oldest, their-new,
    // their-mid and pass any test written with one server's deck in front of the other's.
    assert_eq!(rks(&o.state, 0), ["their-new", "own-old", "their-mid", "own-oldest"]);
    reset(&mut o.state, &o.adapter);
}

#[test]
fn a_source_that_never_answered_draws_nothing_at_all() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut srcs = vec![
        src(0, "", HubState::Ready, Some(built(0, &[(9, "a")]))),
        src(1, "friend", HubState::Failed, None),
        src(2, "friend2", HubState::Failed, Some(built(2, &[(7, "c")]))),
    ];
    settle_deck(&mut srcs, false);
    seed(&mut o.state, srcs);
    assert_eq!(hub_count(&o.state), 1);
    assert_eq!(rks(&o.state, 0), ["a", "c"], "the failed source that had answered keeps its card");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn a_source_that_leaves_the_roster_stops_contributing() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    plx_plex::plex::reset_servers_for_test();
    reset(&mut o.state, &o.adapter);
    let stays = plx_plex::plex::register_for_test("roster-stays", "127.0.0.1", 9, "synthetic", "fixture");
    let gone = stays.raw() + 1;
    let mut srcs = vec![
        src(stays.raw(), "", HubState::Ready, Some(built(stays.raw(), &[(9, "a")]))),
        src(gone, "friend", HubState::Ready, Some(built(gone, &[(8, "b")]))),
    ];
    settle_deck(&mut srcs, false);
    seed(&mut o.state, srcs);
    assert_eq!(rks(&o.state, 0), ["a", "b"]);

    forget_roster(&mut o.state);
    sync_roster(&mut o.state);

    assert_eq!(rks(&o.state, 0), ["a"], "the server the roster no longer names took its card with it");
    assert_eq!(o.state.srcs.iter().map(|s| s.sid).collect::<Vec<_>>(), [stays]);
    reset(&mut o.state, &o.adapter);
    plx_plex::plex::reset_servers_for_test();
}

#[test]
fn an_equal_size_roster_replacement_has_a_different_cache_key_and_source_table() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    plx_plex::plex::reset_servers_for_test();
    reset(&mut o.state, &o.adapter);
    let a = plx_plex::plex::register_for_test("pms-a", "127.0.0.1", 1, "a", "cid");
    let b = plx_plex::plex::register_for_test("pms-b", "127.0.0.1", 2, "b", "cid");
    sync_roster(&mut o.state);
    let before = roster_key();
    assert_eq!(
        o.state.srcs.iter().map(|s| s.sid).collect::<Vec<_>>(),
        [a, b]
    );

    plx_plex::plex::revoke_for_profile_switch();
    let c = plx_plex::plex::register_for_test("pms-c", "127.0.0.1", 3, "c", "cid");
    assert_eq!(
        plx_plex::plex::server_count(),
        2,
        "the replacement deliberately preserves count"
    );
    assert_ne!(
        roster_key(),
        before,
        "the exact registry generation, not count, keys Home"
    );
    sync_roster(&mut o.state);
    assert_eq!(
        o.state.srcs.iter().map(|s| s.sid).collect::<Vec<_>>(),
        [a, c]
    );

    reset(&mut o.state, &o.adapter);
    plx_plex::plex::reset_servers_for_test();
}

/// The budget is split, not raced for. Whoever is asked first used to spend it — and `/hubs`
/// promotes several rows per library, so one four-library server can spend the whole card
/// budget and the share behind it drew nothing.
#[test]
fn allot_shares_a_budget_so_neither_source_starves_the_other() {
    assert_eq!(
        allot(10, &[4, 4]),
        [4, 4],
        "a budget nobody exhausts is not rationed"
    );
    assert_eq!(
        allot(10, &[99, 99]),
        [5, 5],
        "two greedy sources split it evenly"
    );
    assert_eq!(
        allot(10, &[2, 99]),
        [2, 8],
        "what one does not want is passed on, not wasted"
    );
    assert_eq!(
        allot(10, &[99, 0, 99]),
        [5, 0, 5],
        "…and RE-DIVIDED, not given to whoever is first"
    );
    assert_eq!(
        allot(1, &[9, 9, 9]),
        [1, 0, 0],
        "a budget below one each reaches as many as it can"
    );
    assert_eq!(allot(10, &[]), Vec::<usize>::new());
}

/// The approximate-bytes figure the landed line carries: the struct plus each string's capacity.
#[test]
fn catalog_bytes_counts_the_struct_and_its_strings() {
    let mut m = PmsMovie::default();
    m.title = String::with_capacity(100);
    m.summary = "x".repeat(50);
    let one = std::mem::size_of::<PmsMovie>();
    assert_eq!(catalog_bytes(&[]), 0);
    assert_eq!(catalog_bytes(&[Arc::new(PmsMovie::default())]), one);
    assert_eq!(catalog_bytes(&[Arc::new(m)]), one + 100 + 50);
}

/// The merged deck is capped at what the grid can ADDRESS. Three sources' Continue Watching is
/// up to 36 cards, and past `MAX_SHELF_ITEMS` the home grid's focus ring and its OK dispatch clamp
/// differently — the ring stops at the last addressable card while the press opens whatever
/// column the raw index names. Unreachable with one server, which is why the cap lives here now.
#[test]
fn the_merged_deck_is_capped_at_what_the_grid_can_address() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let deck = |slot: u16, tag: &str| {
        let v: Vec<(i64, String)> = (0..12).map(|i| (i, format!("{tag}{i}"))).collect();
        built(
            slot,
            &v.iter().map(|(t, r)| (*t, r.as_str())).collect::<Vec<_>>(),
        )
    };
    seed(&mut o.state, vec![
        src(0, "", HubState::Ready, Some(deck(0, "a"))),
        src(1, "friend", HubState::Ready, Some(deck(1, "b"))),
        src(2, "friend2", HubState::Ready, Some(deck(2, "c"))),
    ]);
    assert_eq!(hub_count(&o.state), 1);
    assert_eq!(hub_len(&o.state, 0), MAX_SHELF_ITEMS, "36 cards merged, 24 drawable");
    reset(&mut o.state, &o.adapter);
}
