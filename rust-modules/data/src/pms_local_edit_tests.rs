//! Local optimistic edits: watched/unwatched flips and Continue Watching deck removal.

use super::*;
#[allow(unused_imports)]
use super::test_support::*;

/// A source holding `cards` both as its preview and as its deck lane.
fn with_lane(cards: Vec<CwItem>) -> SourceBuild {
    SourceBuild { lane: deck::Lane { rows: cards.clone(), hi: cards.len(), ..Default::default() }, cw: cards }
}

/// Every copy of the item flips, the preview's and the deck lane's alike: the lane is what the row
/// draws, and the preview is what a deck placed afresh starts from. And the resume point goes with
/// the flag: `poster_mark` reads progress AHEAD of watched, so a row keeping its
/// old `viewOffset` wears its old bar and no tick, which reads as the press having done nothing.
#[test]
fn marking_an_item_watched_flips_every_row_that_names_it_and_retires_its_resume_bar() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut b = with_lane(vec![
        CwItem { last_viewed_at: 9, m: started(0, "7"), position: 0 },
        CwItem { last_viewed_at: 8, m: row(0, "8"), position: 1 },
    ]);

    assert!(apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::Watched(true)));

    assert!(b.cw[0].m.watched && !b.cw[0].m.unwatched, "the deck card");
    assert_eq!(b.cw[0].m.resume_ms, 0, "…and its bar retires with the flag");
    assert!(b.lane.rows[0].m.watched && b.lane.rows[0].m.resume_ms == 0, "the same film in the lane");
    assert!(!b.cw[1].m.watched && !b.lane.rows[1].m.watched, "and nothing else");

    // …and the reverse toggle is the exact inverse, on a container as much as on a leaf
    assert!(apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::Watched(false)));
    assert!(!b.cw[0].m.watched && b.cw[0].m.unwatched);
    reset(&mut o.state, &o.adapter);
}

/// An item on another server that happens to share the ratingKey is a DIFFERENT item — the rule
/// `plex::same_item` exists for, applied to the one edit that writes to a row rather than
/// reading one. A bare-key match here would tick a friend's film because you finished yours.
#[test]
fn an_edit_never_reaches_the_same_rating_key_on_another_server() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut b = built(1, &[(9, "7")]);
    assert!(
        !apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::Watched(true)),
        "nothing matched"
    );
    assert!(!b.cw[0].m.watched);
    reset(&mut o.state, &o.adapter);
}

/// Remove from Continue Watching takes the one card out of the preview and the lane, and leaves the
/// other cards as they were, resume points included.
#[test]
fn a_deck_removal_takes_the_one_card_and_keeps_the_others_resume_points() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut b = with_lane(vec![
        CwItem { last_viewed_at: 9, m: started(0, "7"), position: 0 },
        CwItem { last_viewed_at: 8, m: started(0, "8"), position: 1 },
    ]);

    assert!(apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::LeftDeck));

    assert_eq!(b.cw.len(), 1, "only the one asked for leaves");
    assert_eq!(b.cw[0].m.rk, "8");
    assert_eq!(b.lane.rows.iter().map(|c| c.m.rk.as_str()).collect::<Vec<_>>(), ["8"], "out of the lane too");
    assert_eq!(b.cw[0].m.resume_ms, 30 * 60_000, "the other keeps the position it had");
    assert!(!b.cw[0].m.watched, "…and its watch state");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn a_removed_deck_card_leaves_the_rest_in_place_and_the_last_one_takes_the_row_with_it() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut srcs = vec![src(0, "", HubState::Ready, Some(built(0, &[(9, "7"), (8, "8"), (7, "9")])))];
    settle_deck(&mut srcs, false);
    seed(&mut o.state, srcs);
    assert_eq!(rks(&o.state, 0), ["7", "8", "9"], "the deck as it stands");

    assert!(edit_item(&mut o.state, &ViewAt::leaf(sid(0), "8"), ViewEdit::LeftDeck));
    assert_eq!(rks(&o.state, 0), ["7", "9"], "only that card is gone, and the others keep their order");

    assert!(edit_item(&mut o.state, &ViewAt::leaf(sid(0), "7"), ViewEdit::LeftDeck));
    assert!(edit_item(&mut o.state, &ViewAt::leaf(sid(0), "9"), ViewEdit::LeftDeck));
    assert_eq!(hub_count(&o.state), 0, "an empty deck has no row");
    reset(&mut o.state, &o.adapter);
}

/// An item on no shelf at all — a Library-grid or Related page press — must not re-commit Home
/// for nothing: the return value is what tells `viewstate` whether anything on screen moved, and
/// a commit here would move the generation every retained view is keyed on for no reason at all.
#[test]
fn an_item_on_no_shelf_reports_no_edit_and_recommits_nothing() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    seed(&mut o.state, vec![src(0, "", HubState::Ready, Some(build_test(2)))]);
    assert!(!edit_item(&mut o.state, &ViewAt::leaf(sid(0), "not-on-home"), ViewEdit::Watched(true)));
    assert_eq!(hub_len(&o.state, 0), 2, "Home is exactly as it was");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn an_edit_marks_a_card_whichever_library_it_came_from() {
    let _guard = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let sid = sid(0);
    let mut build = built(0, &[(2, "alpha"), (1, "beta")]);
    for (card, library) in build.cw.iter_mut().zip([1, 2]) { Arc::make_mut(&mut card.m).sec = library; }
    seed(&mut o.state, vec![src(0, "", HubState::Ready, Some(build))]);
    assert_eq!(rks(&o.state, 0), ["alpha", "beta"]);

    let outcome = run(
        &mut o.state,
        &o.adapter,
        crate::stores::hubs::HubsCmd::ApplyView {
            at: ViewAt::leaf(sid, "beta"),
            edit: ViewEdit::Watched(true),
        },
    );

    assert!(outcome.changed);
    assert_eq!(rks(&o.state, 0), ["alpha", "beta"]);
    assert!(hub_item(&o.state, 0, 1).unwrap().watched);
    reset(&mut o.state, &o.adapter);
}

/// A publication hands the catalog the source's own cards: cloning a pointer per card, not the
/// card, is what keeps a Home publication cheap enough on the main thread to hold thousands.
#[test]
fn a_publication_shares_cards_with_its_source() {
    let _g = plx_base::testlock::serial();
    let mut source = Src::new(sid(0), String::new());
    source.state = HubState::Ready;
    source.last = Some(built(0, &[(9, "7"), (8, "8")]));
    let mut srcs = vec![source];
    let shares = |srcs: &[Src], held: &[CwItem]| {
        let (cat, hubs) = merge(srcs);
        assert_eq!((hubs.len(), cat.len()), (1, 2));
        cat.iter().zip(held).all(|(card, own)| Arc::ptr_eq(card, &own.m))
    };
    assert!(shares(&srcs, &srcs[0].last.as_ref().unwrap().cw), "the preview's own cards");
    settle_deck(&mut srcs, false);
    assert!(shares(&srcs, &srcs[0].last.as_ref().unwrap().lane.rows), "the lane's own cards once the deck is placed");
}

/// A watched flip must clone exactly the card it changes:
/// the predicate is tested on the shared reference first, so a card that does not match is never
/// copied (`Arc::make_mut` on every card would deep-clone the whole catalog).
#[test]
fn a_watched_edit_clones_exactly_one_card() {
    let _g = plx_base::testlock::serial();
    let mut b = built(0, &[(9, "7"), (8, "8"), (7, "9")]);
    let before = b.clone(); // shares every card with `b`
    assert!(apply_edit(&mut b, &ViewAt::leaf(sid(0), "8"), ViewEdit::Watched(true)));

    assert!(!Arc::ptr_eq(&b.cw[1].m, &before.cw[1].m));
    assert!(b.cw[1].m.watched);
    for i in [0, 2] {
        assert!(Arc::ptr_eq(&b.cw[i].m, &before.cw[i].m), "card {i} is not copied");
    }
    assert!(!before.cw[1].m.watched, "the source's own card is untouched");
}

/// A show-scoped change reaches every episode card of that show and nothing else; a deck removal stays on the
/// one row pressed whatever the scope.
#[test]
fn a_show_scoped_edit_reaches_its_episode_rows_and_a_deck_removal_stays_on_one_row() {
    let _g = plx_base::testlock::serial();
    let episode = |rk: &str, show: &str, season: i32| {
        let mut m = (*started(0, rk)).clone();
        m.kind = 3;
        m.show_rk = show.into();
        m.season_index = season;
        Arc::new(m)
    };
    let mut b = SourceBuild {
        lane: Default::default(),
        cw: vec![
            CwItem { last_viewed_at: 9, m: episode("e11", "S", 1), position: 0 },
            CwItem { last_viewed_at: 8, m: episode("t11", "T", 1), position: 1 },
            CwItem { last_viewed_at: 7, m: episode("e21", "S", 2), position: 2 },
            CwItem { last_viewed_at: 6, m: episode("e12", "S", 1), position: 3 },
        ],
    };
    let show = ViewAt { sid: sid(0), rk: "S".into(), scope: crate::viewstate::Scope::Show };
    assert!(apply_edit(&mut b, &show, ViewEdit::Watched(true)));
    assert!(b.cw[0].m.watched && b.cw[0].m.resume_ms == 0, "the show's card on the deck");
    assert!(!b.cw[1].m.watched, "another show's card");
    assert!(b.cw[2].m.watched && b.cw[3].m.watched, "every episode of the show");

    let season = ViewAt {
        sid: sid(0),
        rk: "S2".into(),
        scope: crate::viewstate::Scope::Season { show_rk: "S".into(), index: 2 },
    };
    assert!(apply_edit(&mut b, &season, ViewEdit::Watched(false)));
    let by_rk = |rk: &str| b.cw.iter().find(|c| c.m.rk == rk).unwrap().m.watched;
    assert!(!by_rk("e21"), "season 2 is unmarked");
    assert!(by_rk("e12"), "season 1 stays marked");

    assert!(!apply_edit(&mut b, &show, ViewEdit::LeftDeck),
        "a deck removal names the one row pressed, never the episodes under a show");
    assert_eq!(b.cw.len(), 4);
}

/// What a source's read brings, its preview as well as its lane, describes the server from when it
/// was issued, so what was pressed since is made again on it: a marked card stays
/// marked and a card taken off Continue Watching stays off.
#[test]
fn a_source_read_in_flight_across_edits_lands_with_them_made_again() {
    let _g = plx_base::testlock::serial();
    let mut s = Src::new(sid(0), String::new());
    s.stamp = s.ledger.stamp(); // the read goes out…
    let p7 = s.ledger.record(&ViewAt::leaf(sid(0), "7"), ViewEdit::Watched(true)); // …then two presses
    let p8 = s.ledger.record(&ViewAt::leaf(sid(0), "8"), ViewEdit::LeftDeck);
    let mut brought = with_lane(vec![CwItem { last_viewed_at: 9, m: started(0, "7"), position: 0 },
        CwItem { last_viewed_at: 8, m: started(0, "8"), position: 1 },
        CwItem { last_viewed_at: 7, m: started(0, "9"), position: 2 }]);

    replay_since_request(&s, &mut brought);

    for cards in [&brought.cw, &brought.lane.rows] {
        assert_eq!(cards.iter().map(|c| (c.m.rk.as_str(), c.m.watched)).collect::<Vec<_>>(), [("7", true), ("9", false)],
            "the pressed card is marked, nothing else is, and a card taken off the deck while the read was out stays off");
    }

    s.ledger.landed(p7); // both writes reach the server…
    s.ledger.landed(p8);
    s.stamp = s.ledger.stamp(); // …and a read issued after that carries them already
    let mut later = built(0, &[(9, "7")]);
    replay_since_request(&s, &mut later);
    assert!(!later.cw[0].m.watched, "its answer stands");
}

/// The stamp is taken by the request itself (`Src::begin_request`), not assigned: an edit published
/// before the request is on the server by then and is not made again, one published while the read
/// is out is.
#[test]
fn a_source_request_takes_its_ledger_stamp_at_the_request() {
    let _g = plx_base::testlock::serial();
    plx_plex::plex::reset_servers_for_test();
    let registered = plx_plex::plex::register_for_test("pms-ledger", "127.0.0.1", 9, "t", "cid");
    assert_eq!(registered, sid(0));
    let client = plx_plex::plex::client_for(registered).unwrap();
    let mut s = Src::new(sid(0), String::new());
    s.ledger.record(&ViewAt::leaf(sid(0), "7"), ViewEdit::Watched(true)); // before the request
    assert!(s.begin_request(client, 1, || 1).is_some());
    s.ledger.record(&ViewAt::leaf(sid(0), "8"), ViewEdit::Watched(true)); // while it is out
    let mut brought = built(0, &[(9, "7"), (8, "8")]);
    replay_since_request(&s, &mut brought);
    assert!(!brought.cw[0].m.watched, "the server already had the first press");
    assert!(brought.cw[1].m.watched, "the second was made while the read was out");
    plx_plex::plex::reset_servers_for_test();
}

/// The read-back answers for every item a write touched, mostly agreeing with what the optimistic
/// edit already put on the row. Facts that change nothing are not a hit: a hit forces a full merge,
/// a Home commit and a notice, for rows that look exactly as before.
#[test]
fn facts_that_change_no_row_are_not_a_hit_but_facts_that_differ_are() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut b = SourceBuild {
        lane: Default::default(),
        cw: vec![CwItem { last_viewed_at: 9, m: started(0, "7"), position: 0 },
            CwItem { last_viewed_at: 8, m: row(0, "8"), position: 1 }],
    };
    let leaf = ViewAt::leaf(sid(0), "7");
    let eight = b.cw[1].m.clone();
    let equal = ViewEdit::Facts { watched: eight.watched, unwatched: eight.unwatched, resume_ms: eight.resume_ms };
    assert!(!apply_edit(&mut b, &ViewAt::leaf(sid(0), "8"), equal), "facts equal to the row: no hit");
    let watched = ViewEdit::Facts { watched: true, unwatched: false, resume_ms: 0 };
    assert!(apply_edit(&mut b, &leaf, watched), "facts that differ from the row edit it");
    assert!(b.cw[0].m.watched);
    assert_eq!(b.cw[0].m.resume_ms, 0);
    assert!(!apply_edit(&mut b, &leaf, watched), "the same facts again change nothing: no hit");
    reset(&mut o.state, &o.adapter);
}

/// A deleted item leaves the preview and the lane at once, and nothing else does; a deleted show
/// takes its episodes with it, but the same key on another server is a different item.
#[test]
fn a_deleted_item_leaves_the_preview_and_the_lane() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let mut b = with_lane(vec![
        CwItem { last_viewed_at: 9, m: started(0, "7"), position: 0 },
        CwItem { last_viewed_at: 8, m: started(0, "8"), position: 1 },
        CwItem { last_viewed_at: 7, m: started(1, "7"), position: 2 },
    ]);

    assert!(apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::Removed));

    for cards in [&b.cw, &b.lane.rows] {
        assert_eq!(cards.iter().map(|c| (c.m.sid, c.m.rk.as_str())).collect::<Vec<_>>(), [(sid(0), "8"), (sid(1), "7")],
            "gone, and the same key on another server is another item");
    }
    assert!(!apply_edit(&mut b, &ViewAt::leaf(sid(0), "7"), ViewEdit::Removed), "already gone: nothing to do");
    reset(&mut o.state, &o.adapter);
}

#[test]
fn a_deleted_show_takes_its_episodes_with_it() {
    let _g = plx_base::testlock::serial();
    let mut o = Owner::default();
    reset(&mut o.state, &o.adapter);
    let episode = |rk: &str, show: &str| {
        let mut m = (*started(0, rk)).clone();
        m.kind = 3;
        m.show_rk = show.into();
        Arc::new(m)
    };
    let mut b = SourceBuild {
        lane: Default::default(),
        cw: vec![
            CwItem { last_viewed_at: 9, m: episode("e1", "S"), position: 0 },
            CwItem { last_viewed_at: 8, m: episode("e2", "T"), position: 1 },
        ],
    };
    let show = ViewAt { sid: sid(0), rk: "S".into(), scope: crate::viewstate::Scope::Show };
    assert!(apply_edit(&mut b, &show, ViewEdit::Removed));
    assert_eq!(b.cw.iter().map(|c| c.m.rk.as_str()).collect::<Vec<_>>(), ["e2"], "only the deleted show's episode");
    reset(&mut o.state, &o.adapter);
}
