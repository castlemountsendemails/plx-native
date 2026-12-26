//! Shared fixtures and helpers for the `pms` test modules split out below.
//!
//! `Owner` bundles one `PmsState`/`Arc<PmsAdapter>` pair — the exact shape `stores::hubs::HubsStore`
//! owns in production — so each test builds its own catalog with nothing shared across tests, the
//! way `search_test_support::Owner` does for Search. Every helper below is a plain function taking
//! explicit `state`/`adapter` (or `&Owner`'s fields) rather than an inherent `&mut self` method:
//! several tests hold a closure that borrows `owner.adapter` across an intervening mutation of
//! `owner.state` (`fetch_retry_tests`'s request-minting closures across a `reset`), and a whole-
//! struct `&mut self` method would force that borrow to cover all of `Owner` instead of just the
//! one field it touches. Free functions over precise field paths keep those borrows disjoint.

use super::*;
use crate::stores::paging;

/// One state/adapter pair — this test's own Hubs owner, sharing nothing with any other test.
pub(super) struct Owner {
    pub(super) state: PmsState,
    pub(super) adapter: Arc<PmsAdapter>,
}

impl Default for Owner {
    fn default() -> Self {
        Self { state: PmsState::default(), adapter: Arc::new(PmsAdapter::default()) }
    }
}

/// Land whatever the workers left, then tick. Production splits the two (the adapter drains with
/// [`take_landings`] and applies through `pms::land`; the store's [`tick`] only counts down).
pub(super) fn pump(state: &mut PmsState, adapter: &Arc<PmsAdapter>, dt: f32) {
    let a = Arc::clone(adapter);
    let _ = step_landings(state, adapter, Some(dt), move || take_landings(&a));
}

/// title of hub `i` (e.g. "Continue Watching")
pub(super) fn hub_title(state: &PmsState, i: usize) -> &str {
    hubs(state).get(i).map(|h| h.title.as_str()).unwrap_or("")
}

pub(super) fn sid(slot: u16) -> ServerId {
    ServerId::from_raw(slot)
}

/// One source of the table, seeded directly. `handle` empty = a server of our own.
pub(super) fn src(slot: u16, handle: &str, state: HubState, last: Option<SourceBuild>) -> Src {
    let mut s = Src::new(sid(slot), handle.into());
    s.state = state;
    s.last = last;
    s
}

/// Install a source table and the merge of it — the state a run of landings would have reached.
/// Bypasses the roster, because a host test has no server registry to derive one from.
pub(super) fn seed(state: &mut PmsState, mut srcs: Vec<Src>) {
    for s in &mut srcs { s.ledger = state.ledger.clone(); }
    let build = merge(&srcs);
    state.srcs = srcs;
    // leave `sync_roster` idle — both halves, see `seed_for_test`
    remember_roster(state);
    state.seen_facts = facts_key();
    commit(state, build);
}

/// A landing from the worker this source has out right now (current generation and seq) — what
/// a real fetch would post. `None` is a failure.
pub(super) fn land(state: &PmsState, adapter: &PmsAdapter, slot: u16, build: Option<SourceBuild>) {
    let s = sid(slot);
    let seq = state.srcs.iter().find(|x| x.sid == s).map(|x| x.seq).unwrap_or(0);
    adapter
        .results
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Landing {
            gen: state.hub_gen,
            seq,
            sid: s,
            client: None,
            token_gen: 0,
            build,
        });
}

/// A drawable catalog row of one server. `thumb` is what [`shelf_card`] requires of a row.
pub(super) fn row(slot: u16, rk: &str) -> Arc<PmsMovie> {
    Arc::new(plain_row(slot, rk))
}

fn plain_row(slot: u16, rk: &str) -> PmsMovie {
    PmsMovie {
        sid: sid(slot),
        rk: rk.into(),
        title: rk.into(),
        thumb: "/t.jpg".into(),
        art: "/a.jpg".into(),
        ..Default::default()
    }
}

/// A source's projection from its `(lastViewedAt, rk)` deck entries.
pub(super) fn built(slot: u16, cw: &[(i64, &str)]) -> SourceBuild {
    SourceBuild {
        lane: Default::default(),
        cw: cw
            .iter()
            .map(|&(t, r)| CwItem {
                last_viewed_at: t,
                m: row(slot, r),
                position: 0,
            })
            .collect(),
    }
}

/// The ratingKeys of shelf `h`, in drawn order.
pub(super) fn rks(state: &PmsState, h: usize) -> Vec<String> {
    (0..hub_len(state, h))
        .filter_map(|c| hub_item(state, h, c))
        .map(|m| m.rk.clone())
        .collect()
}

/// A row that is part-way through, i.e. the shape a Continue Watching card really has.
pub(super) fn started(slot: u16, rk: &str) -> Arc<PmsMovie> {
    Arc::new(PmsMovie {
        dur_ns: 90 * 60 * 1_000_000_000,
        resume_ms: 30 * 60_000,
        unwatched: false,
        ..plain_row(slot, rk)
    })
}

/// One row's window over its listing, as the shared pager (`stores::paging`) moves it.
#[derive(Clone, Default)]
pub(super) struct Window {
    pub(super) items: Vec<Arc<PmsMovie>>,
    pub(super) positions: Vec<usize>,
    pub(super) offset: usize,
    pub(super) end: usize,
    pub(super) total: usize,
    pub(super) more: bool,
    pub(super) row: paging::RowState,
}

impl Window {
    pub(super) fn of(rows: Vec<paging::Row>, info: paging::PageInfo, row: paging::RowState) -> Window {
        let (positions, items) = rows.into_iter().unzip();
        Window { items, positions, offset: info.offset, end: info.end, total: info.total, more: info.more, row }
    }

    pub(super) fn rows(&self) -> Vec<paging::Row> {
        self.positions.iter().copied().zip(self.items.iter().map(Arc::clone)).collect()
    }

    pub(super) fn info(&self) -> paging::PageInfo {
        paging::PageInfo { offset: self.offset, end: self.end, total: self.total, more: self.more, unstable: false }
    }

    pub(super) fn keys(&self) -> Vec<String> {
        self.items.iter().map(|item| item.rk.clone()).collect()
    }
}

/// One server, at loopback `port`, whose Continue Watching row shows the first 12 cards (keys `0`
/// to `11`) of a listing of `len`, with the rest still to read.
pub(super) fn paged_deck(port: i32, len: usize) -> Owner {
    plx_plex::plex::reset_servers_for_test();
    let server = plx_plex::plex::register_for_test("paged-deck", "127.0.0.1", port, "synthetic", "fixture").raw();
    let keys: Vec<String> = (0..12).map(|i| i.to_string()).collect();
    let cards: Vec<(i64, &str)> = keys.iter().enumerate().map(|(i, key)| (100_000 - i as i64, key.as_str())).collect();
    let build = SourceBuild { lane: deck::Lane::preview("0", "11", 12, len, false), ..built(server, &cards) };
    let mut srcs = vec![src(server, "", HubState::Ready, Some(build))];
    settle_deck(&mut srcs, false);
    let mut owner = Owner::default();
    seed(&mut owner.state, srcs);
    owner
}

/// Asks [`paged_deck`] for its next page; `None` when the store sends nothing.
pub(super) fn ask_deck(owner: &mut Owner) -> Option<HubRequest> {
    let mut held = None;
    let _ = request_deck_page(&mut owner.state, &owner.adapter, false, &mut |request| { held = Some(request); true });
    held
}

/// What the worker brings back for `request` from a listing of `len` cards.
pub(super) fn deck_answer(request: &HubRequest, len: usize) -> SourceBuild {
    let mut lane = request.lane.clone().unwrap();
    let list = |start: usize, size: usize| {
        let metadata: Vec<_> = (start..(start + size).min(len)).map(|i| serde_json::json!({
            "ratingKey": i.to_string(), "type": "movie", "title": "Movie", "thumb": "/poster",
            "lastViewedAt": 100_000 - i as i64})).collect();
        serde_json::from_value(serde_json::json!({"offset": start, "totalSize": len, "Metadata": metadata})).ok()
    };
    assert!(deck::read_ahead(request.sid, &mut lane, deck::PAGE, list).is_ok());
    SourceBuild { lane, ..SourceBuild::default() }
}
