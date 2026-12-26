//! Plex library fetch/parse into the private catalog (was src/pms.c), read by the UI
//! via the retained publication (`hubs_snapshot()` → `HubsView`) and movie()/hub_item().
//! The fetch + JSON parse go through the typed `plx_plex::plex` client (serde DTOs) — no
//! hand-built paths or `Value` scraping here.
//!
//! **This is the data module `stores::hubs` (`docs/stores-as-machines.md`) is a machine over** —
//! each production `Bridge` owns a `stores::hubs::HubsStore`, whose `run`
//! forwards each `HubsCmd` variant into `request_refetch_hubs`/`reset`/`edit_item`/`request_deck_page`/
//! `cancel_page` here against its own `PmsState`/`Arc<PmsAdapter>`, the same relationship the owned
//! `BrowseStore::run` has to Browse commands against its explicit state. Controlled work captures
//! each immutable request before the adapter launches it. **The cross-module entry points
//! (`run`, `land`, `tick`) cannot be scoped narrower than `pub`, and
//! that is a fact about Rust module topology, not an oversight**: `pms` and `stores` are both
//! top-level children of the crate root, so neither is an ancestor of the other, and `pub(in path)`
//! requires `path` to name an ancestor of the ITEM's own module. There is no visibility keyword
//! that means "visible to `stores::hubs` and nobody else" for an item defined here. What IS
//! enforceable, and is: (1) anything with no caller outside this file at all — `hub_state` — is
//! plain private, not `pub`; (2) every mutator `stores::hubs` (or a test) can reach —
//! `request_refetch_hubs`, `edit_item`, `tick`, `land`, `reset`, and the `_for_test`
//! seeds — asserts `plx_base::testlock::held()` under `#[cfg(test)]` before it touches the
//! crate-wide test-only state those seeds still share (see `lib.rs::testlock` and D5), which is the
//! runtime half of the same contract a compile-time visibility keyword cannot express across two
//! sibling modules. `ci/allow/mutators.txt`'s `# count: 0` already proves no PRODUCTION line
//! outside `pms`/`stores::hubs` spells the old direct-call form; this is the part that
//! keyword-level `pub(super)` genuinely cannot add on top of that count.
use crate::stores::deck;
use crate::viewstate::{ViewAt, ViewEdit};
use plx_plex::plex::ServerId;
use std::os::raw::c_int;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

pub mod record;
pub mod initial;

/// Cards one shelf holds at once: the size of a WINDOW over the row's listing, which the grid can
/// address (the owned Home's `MAX_ITEMS` is this constant). It is not a limit on the row: past it
/// the rest is reached by sliding the window (`stores::deck`).
///
/// The MERGED deck's window reaches it: three sources' Continue Watching is up to 36 cards. The home grid's focus ring and its OK dispatch clamp differently past this
/// number — the ring stops at the last addressable card while the press opens whatever column the
/// raw index names. Holding the window to this size keeps the two from ever disagreeing.
pub const MAX_SHELF_ITEMS: usize = 24;

pub const KIND_COLLECTION: c_int = 4;

pub fn listable(type_str: &str) -> bool {
    matches!(type_str, "movie" | "show" | "season" | "episode")
}

/// Items asked of each hub endpoint, per source: it bounds a shelf, never the number of shelves.
pub(crate) const HUB_FETCH_COUNT: i64 = 12;

/// `PmsMovie::season_index` of an EPISODE whose server sent no `parentIndex`. Distinct from `0`
/// (Specials), so a `Scope::Season { index: 0 }` change does not reach a row whose season is merely
/// unknown. Every reader that shows or opens by season already tests `> 0`.
pub const SEASON_UNKNOWN: c_int = -1;

/// A catalog row — owned strings (the old C-ABI fixed `[u8; N]` buffers are gone; no C
/// consumer remains). Fields pub so the UI / route / player read them directly.
#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PmsMovie {
    /// WHICH SERVER this row came from. Every other identity on it — `rk`, `show_rk`, `part` — is a
    /// server-local key that a second server reuses from 1 (docs/shared-servers.md §2 measured the
    /// collision), so the row is only addressable as the PAIR `(sid, rk)`; see
    /// [`plx_plex::plex::same_item`]. Stamped by [`parse_item`] from a value the SPAWNING thread
    /// captured, never from `plex::current_server()` inside the worker — `parse_item` runs on the
    /// hub, page and person workers, and by the time one of them parses, "the current server" may
    /// already be a different machine than the one whose bytes it is holding.
    #[serde(with = "record::server_id")]
    pub sid: ServerId,
    /// The LIBRARY on `sid` this row came from (`librarySectionID`), 0 when the server sent none.
    pub sec: i64,
    pub title: String,
    pub year: c_int,
    pub rating: String,
    pub dur_ns: i64,
    pub part: String,
    pub thumb: String,
    /// The item's OWN thumb where [`PmsMovie::thumb`] holds a substitute — i.e. an episode's 16:9
    /// still, empty on everything else. A landscape tile draws this; a portrait card draws `thumb`.
    pub still: String,
    pub art: String,
    pub summary: String,
    pub rk: String,
    pub vcodec: String,
    pub acodec: String,
    #[serde(with = "record::blur_bits")]
    pub blur: [[f32; 3]; 4],
    pub has_blur: bool,
    pub kind: c_int, // 0 = movie, 1 = show, 2 = season, 3 = episode, 4 = collection
    pub resume_ms: i64,  // viewOffset — drives the Continue Watching resume bar
    pub show_rk: String, // parent show rk (episode: grandparent; season: parent)
    /// The title's catalog id, decoded once from `guid` (`plex://movie|show/<24 hex>`); `None` when
    /// the listing carried none or it is not that form: the app then reads the item's own server
    /// record for it (`plex::models::resolve_catalog_hex`, via `WatchlistStore::want_hex`) and the
    /// next menu offers the row once the record named a portable id.
    pub guid: Option<[u8; 12]>,
    /// The parent show's catalog id, from `grandparentGuid` (episode); `None` as above.
    pub show_guid: Option<[u8; 12]>,
    /// The bare legacy-agent guid when `guid` is an IMDb, TMDB or TVDB one
    /// (`plex::legacy_catalog_guid`): the catalog-id lookup's key for a title with no `guid` id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_guid: Option<String>,
    /// The same for the parent show (`grandparentGuid`, a season's `parentGuid`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_legacy_guid: Option<String>,
    pub season_index: c_int, // season number (episode: parentIndex, or [`SEASON_UNKNOWN`]; season: index)
    pub show_title: String, // episode: grandparentTitle; season: parentTitle
    pub ep_index: c_int, // episode only: episode number within the season
    /// Fully unwatched (movie/episode: no viewCount; show/season: zero viewed leaves).
    pub unwatched: bool,
    /// Fully **watched** — and deliberately NOT `!unwatched`, which is the trap this field exists to
    /// close. For a movie or episode the two are the same thing, but for a SHOW or SEASON
    /// `!unwatched` only means "at least one episode has been played", so a series you are three
    /// episodes into satisfies it. The tile mark is a claim of DONE (`ui::widgets::poster_mark`), so
    /// it needs `viewedLeafCount >= leafCount` instead: partly-watched sits with never-started under
    /// "no mark", because the honest statement about a show mid-run is the resume state of its next
    /// episode, which a poster in a grid does not have. Caught by a device capture — a library
    /// filtered to `unwatchedLeaves=1` had five tiles wearing a watched disc.
    ///
    /// The comparison is the house rule, not a new one: it is `metadata::Season::watched`'s, and the
    /// same one `fetch_detail` applies to a show — including the load-bearing `leaf_count > 0` half,
    /// without which a container the server sent no counts for is `0 >= 0` and reads as watched.
    pub watched: bool,
    /// `originallyAvailableAt`, verbatim (`YYYY-MM-DD`) or empty — the RELEASE DATE an episode
    /// shelf trails under a focused tile (`Library Screens.dc.html` E: "focus adds the episode's
    /// name and its one trailing fact — time left on Continue Watching, release date on Recently
    /// Released"). Formatted by `plx_ui::fmt::pretty_date`, which already takes `year` as the
    /// fallback for an item the server dated only to a year.
    pub aired: String,
    /// A collection's member count (`childCount`) — its tile's caption, "12 items". 0 on every
    /// other kind, where the listing's count fields mean leaves rather than members.
    pub child_count: i64,
    // ---- CONTRACT FREEZE (library/collections redesign, P2 fills the parse in `parse_item`) ----
    // The facts the "Under posters" caption reads (`plx_ui::caption_policy`) and the collection
    // tile's caption. All default to "unknown"; `child_count` above is generalised by P2 to a
    // show's season count as well (a season-count reader checks `kind`).
    /// `subtype` verbatim (a collection's `movie` / `show` / `episode` …), or `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    /// A SMART collection (`smart="1"`): a saved filter, not a hand-picked set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub smart: bool,
    /// The first `Genre` tag, or `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// The first media's `videoResolution` (`4k`, `1080`, `720`, `sd` …), or `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_resolution: Option<String>,
    /// The first video stream is HDR (HDR10 / HLG / Dolby Vision).
    #[serde(default, skip_serializing_if = "is_false")]
    pub hdr: bool,
    /// `audienceRating` (0..10), or `None` when the server sent none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience_rating: Option<f32>,
    /// `leafCount` — a show/season's episode count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_count: Option<u32>,
    /// `viewedLeafCount` — episodes watched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewed_leaf_count: Option<u32>,
    /// `addedAt`, seconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<i64>,
    /// How many `Media` versions the item carries (a movie kept in 1080p and 4K is 2); 0 when the
    /// listing sent none. The delete confirm names it when there is more than one.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub versions: u32,
}

fn is_false(b: &bool) -> bool { !*b }
fn is_zero_u32(n: &u32) -> bool { *n == 0 }

impl PmsMovie {
    /// **The Watchlist title this row stands for**, as `(kind, catalog id, from_episode)`: a movie or
    /// a show is itself, a season or an episode is its SHOW (`from_episode`, so the labels say
    /// "Show"). The id is the one the row was decoded with, `None` when the server sent no
    /// `plex://movie|show` guid; a collection (kind 4) stands for no title at all. THE rule for the
    /// item menu's row and the Home hero's bookmark disc, so the two cannot name different titles.
    pub fn watchlist_subject(&self) -> Option<(crate::watchlist::model::Kind, Option<[u8; 12]>, bool)> {
        use crate::watchlist::model::Kind;
        match self.kind {
            0 => Some((Kind::Movie, self.guid, false)),
            1 => Some((Kind::Show, self.guid, false)),
            2 | 3 => Some((Kind::Show, self.show_guid, true)),
            _ => None,
        }
    }

    /// [`Self::watchlist_subject`] with the title named for the catalog-id lookup: its catalog id,
    /// else its legacy title. The id is `None` when the row names neither.
    pub fn watchlist_title(&self) -> Option<(crate::watchlist::model::Kind, Option<crate::catalog_ids::TitleId>, bool)> {
        let (kind, hex, from_episode) = self.watchlist_subject()?;
        let legacy = if from_episode { &self.show_legacy_guid } else { &self.legacy_guid };
        Some((kind, crate::catalog_ids::TitleId::of(kind, hex, legacy.as_deref()), from_episode))
    }

    /// Played fraction for the amber resume bar, or None when not in progress — THE one
    /// resume-bar rule, shared by the home shelves and the Library grid (it was copy-pasted
    /// into both screens before), and the definition of `PosterMark::InProgress`.
    ///
    /// **A resume point at or past the end is NOT in progress.** That is a finished item whose
    /// `viewOffset` the server never cleared, and counting it as in-progress drew a 100%-full bar
    /// that read as a rendering bug — and, once the poster's mark became the watched disc
    /// (2026-08-13), also suppressed the disc that item should be wearing, so a finished movie could
    /// end up with a full bar and no check. `ui::detail::ep_state` has always applied this rule to
    /// an episode still; now a poster and the filmstrip beside it cannot describe one item two ways.
    pub fn resume_frac(&self) -> Option<f32> {
        (self.resume_ms > 0 && self.dur_ns > 0
            && self.resume_ms * 1_000_000 < self.dur_ns)
            .then(|| (self.resume_ms as f32 * 1_000_000.0 / self.dur_ns as f32).clamp(0.0, 1.0))
    }
}

// Published as one immutable allocation, on the main thread. Owned readers retain the Arc,
// so a later store commit cannot invalidate their data. Legacy accessors below still have the
// old main-thread/until-next-commit lifetime and are retired with their screens.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeCatalog {
    items: Vec<Arc<PmsMovie>>,
    hubs: Vec<HubRow>,
    /// Always empty: committed recordings name it, and must encode back to what they hold.
    heroes: [(); 0],
}
static EMPTY_HOME: LazyLock<Arc<HomeCatalog>> = LazyLock::new(|| Arc::new(HomeCatalog::default()));

/// One Hubs owner's main-thread-only logical state (`docs/stores-as-machines.md`). Production
/// gains one through `stores::hubs::HubsStore`; the worker-touched half is [`PmsAdapter`].
pub struct PmsState {
    /// The publish order of view-state edits; each source holds a clone (see `Src::ledger`).
    pub(crate) ledger: crate::viewledger::ViewLedger,
    published: Option<Arc<HomeCatalog>>,
    /// The source table, in display order: our own servers first, then each shared one. Main
    /// thread only, so no lock is needed once this lives per-owner rather than behind a global.
    srcs: Vec<Src>,
    /// The registry's exact roster generation the source table was last built from.
    seen: u64,
    /// …and what the roster SAID at the time. See the retired `SEEN_FACTS` static's doc.
    seen_facts: u32,
    /// Bumped by every authoritative fetch. See the retired `HUB_GEN` static's doc.
    hub_gen: u32,
    /// Moves every time the published catalog is replaced. See the retired `CATALOG_GEN` static's
    /// doc.
    pub catalog_gen: u32,
    /// Which sources may have a hub fetch out this tick ([`crate::stores::fanout`]).
    fanout: crate::stores::fanout::Fanout,
    /// A Continue Watching move waiting for the servers whose lanes it had to read.
    deck_ask: Option<DeckAsk>,
    /// Moves whenever a quiet read stages an answer, so a held verdict is keyed on what it judged.
    staged_gen: u32,
    /// The last [`HubsCmd::Publish`] verdict that was to WAIT, and what it was a verdict on: the
    /// same question asked again next frame is answered from this, not by merging again.
    publish_memo: Option<PublishKey>,
}

/// Everything a [`publish_staged`] verdict depends on.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PublishKey {
    catalog_gen: u32,
    staged_gen: u32,
    visible: bool,
    focused_hub: Option<usize>,
    press_live: bool,
}

/// One move of the Continue Watching deck that is waiting on server reads: it runs when every
/// server it asked has landed or is retrying, so one failing server never holds the others.
struct DeckAsk {
    before: bool,
    waiting: Vec<ServerId>,
}

impl Default for PmsState {
    fn default() -> Self {
        Self {
            ledger: Default::default(),
            published: None,
            srcs: Vec::new(),
            seen: u64::MAX,
            seen_facts: u32::MAX,
            hub_gen: 0,
            catalog_gen: 0,
            fanout: Default::default(),
            deck_ask: None,
            staged_gen: 0,
            publish_memo: None,
        }
    }
}

/// The `Arc`'d worker half of one Hubs owner: the landing mailbox and the request-id minter. A
/// worker captures a clone of the owning `Bridge`'s `Arc<PmsAdapter>` before it spawns; rotating
/// the store's live `Arc` (on `HubsCmd::Reset`) orphans that clone harmlessly — the old worker can
/// still land, but only into a mailbox nothing reads any more.
pub struct PmsAdapter {
    results: Mutex<Vec<Landing>>,
    /// Request-id allocation, shared across sources so an addressed Hubs result has a unique
    /// request id even when two servers are both on their first fetch. Per-adapter (not
    /// process-wide) is enough: a still-running old worker captured the RETIRED adapter and can
    /// only ever mint (or land) into it, never into the one a reset rotated in.
    next_request: AtomicU32,
    /// Workers spawned through [`spawn_fetch`] whose landing [`take_landings`] has not yet taken:
    /// `+1` on the main thread before the worker exists, `-1` when the OS refuses the spawn, `-n`
    /// when a take moves `n` landings out. It is the claim dump mode's `take_all_owed` reads
    /// ([`owed`]): the blocking dump waits on it, the paced one starves the take and the frame dump
    /// holds the iteration. It has to live here rather than on [`Src::fetching`], which clears when
    /// a landing is APPLIED, after the take that delivered it. Every admitted worker answers exactly
    /// once (a panicking fetch posts a failure), so it reaches zero. A request handed to a
    /// launcher that does not call [`spawn_fetch`] (a replay) is never counted. It lives on the
    /// adapter, so a reset's rotation retires the old count with the old mailbox.
    owed: AtomicU32,
    /// Test only: how many times [`take_landings`] has finished, so a fake worker can post only
    /// AFTER a take has found its mailbox empty.
    #[cfg(any(test, feature = "test-support"))]
    takes: AtomicU32,
}

impl Default for PmsAdapter {
    fn default() -> Self {
        Self {
            results: Mutex::new(Vec::new()),
            next_request: AtomicU32::new(1),
            owed: AtomicU32::new(0),
            #[cfg(any(test, feature = "test-support"))]
            takes: AtomicU32::new(0),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn owed_count_for_test(adapter: &PmsAdapter) -> u32 { adapter.owed.load(Ordering::SeqCst) }

/// Test hook: how many authoritative hub refetches this owner has started (`RefetchHubs` bumps it).
#[cfg(any(test, feature = "test-support"))]
pub fn hub_gen_for_test(state: &PmsState) -> u32 { state.hub_gen }

/// Is a worker spawned through [`spawn_fetch`] still owing this adapter a landing? Read by the
/// landing gate's dump mode, which delivers the answer a request it issued owes
/// (`plx_machine::landgate::Gate::take_all_owed`): the blocking dump waits for it, the paced dump
/// (the frame dump's) returns nothing and names the store until it is in.
pub fn owed(adapter: &PmsAdapter) -> bool {
    adapter.owed.load(Ordering::SeqCst) > 0
}

/// Has the source `sid` nothing out and nothing waiting for room: its read has landed or failed
/// (a refused launch fails on the spot), and the fan-out gate is not holding one back for it? True
/// for a slot the roster does not hold, which has nothing to wait for. Unlike [`owed`] this is ONE
/// source's answer, so a slow friend's server does not make everyone else's landing wait. A QUIET
/// read in flight does not count: this asks whether a prompted read is out.
pub fn source_settled(state: &PmsState, sid: ServerId) -> bool {
    // a quiet read is nobody's wait: the return hold ends on the prompted read alone
    state.srcs.iter().find(|s| s.sid == sid).is_none_or(|s| s.quiet || (!s.fetching && !s.deferred))
}

fn published_home(state: &PmsState) -> &Arc<HomeCatalog> {
    state.published.as_ref().unwrap_or(&EMPTY_HOME)
}

#[cfg(any(test, feature = "test-support"))]
fn catalog(state: &PmsState) -> &Vec<Arc<PmsMovie>> {
    &published_home(state).items
}

/// catalog row `i`, or None. [`commit`] is the one mutation and re-resolves the open surfaces
/// itself.
#[cfg(any(test, feature = "test-support"))]
pub fn movie(state: &PmsState, i: usize) -> Option<&PmsMovie> {
    catalog(state).get(i).map(|m| &**m)
}
/// Catalog index of the row `(sid, rk)` names, or -1.
///
/// **Server-scoped, and that is the whole point.** This used to scan `m.rk == rk` over one flat
/// catalog, which is unambiguous only while every row comes from one machine. On a Continue
/// Watching shelf merged across servers it is not: a friend's episode and one of ours can carry the
/// same ratingKey, so a bare-key scan returns whichever row is EARLIER — and the caller that
/// exposed it was `detail::mount_rk` (which then mounts the wrong backdrop, blur envelope and
/// selection). -1 stays "not in the hub catalog", which every caller already handles as
/// "off-catalog".
///
/// The item menu's Play-from-Start was the other caller and is not one any more: it carries the row
/// it was opened on (`screens::registry::ItemMenuArg`'s row), because a Library, Search or person-page tile is in no
/// hub at all and this answered -1 for every one of them.
#[cfg(any(test, feature = "test-support"))]
pub fn index_of_rk(state: &PmsState, sid: ServerId, rk: &str) -> c_int {
    catalog(state)
        .iter()
        .position(|m| plx_plex::plex::same_item((m.sid, &m.rk), (sid, rk)))
        .map(|i| i as c_int)
        .unwrap_or(-1)
}

// ---- helpers ----
/// owned copy of a metadata string with newlines flattened to spaces (single-line UI fields)
pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect()
}

/// The facts the "Under posters" caption reads, lifted off the wire row: unknown stays `None` /
/// `false` rather than a zero a reader could mistake for a value.
fn fill_caption_facts(m: &mut PmsMovie, it: &plx_plex::plex::Metadata) {
    let some = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_owned());
    m.subtype = some(&it.subtype);
    m.smart = m.kind == KIND_COLLECTION && it.smart;
    // The wire half is `Metadata::listing_facts`, the one rule the Watchlist's matched copies read too.
    let facts = it.listing_facts();
    m.genre = facts.genre;
    m.video_resolution = facts.video_resolution;
    m.hdr = facts.hdr;
    m.audience_rating = facts.audience_rating;
    m.leaf_count = facts.leaf_count;
    m.viewed_leaf_count = facts.viewed_leaf_count;
    m.added_at = (it.added_at > 0).then_some(it.added_at);
}

/// Parse one Plex `Metadata` item (from a section listing OR a hub) into a catalog row.
/// pub: the Library browse store (`browse.rs`) and the person page (`person.rs`) map their
/// listings with it too.
///
/// `sid` is the server the response came from and is **passed in, never looked up**: all three
/// callers run this on a worker thread, and the house rule (`browse.rs`'s spawn site states it
/// outright) is that a worker reads no statics. It is also the only correct answer — the current
/// server can change while a page fetch is in flight, and the rows in hand belong to the machine
/// that was asked, not to whichever one is current when they finish parsing.
pub fn parse_item(it: &plx_plex::plex::Metadata, sid: ServerId) -> PmsMovie {
    let mut m = PmsMovie {
        sid,
        sec: it.library_section_id,
        ..Default::default()
    };
    m.aired = clean(&it.originally_available_at);
    m.guid = it.guid_hex();
    m.show_guid = it.show_guid_hex();
    m.legacy_guid = it.legacy_guid();
    m.show_legacy_guid = it.show_legacy_guid();
    m.kind = match it.kind.as_str() {
        "show" => 1,
        "season" => 2,
        "episode" => 3,
        "collection" => KIND_COLLECTION,
        _ => 0,
    };
    match m.kind {
        3 => {
            // episode: parent show = grandparent, season number = parentIndex
            m.show_rk = clean(&it.grandparent_rating_key);
            m.season_index = it.parent_index.map_or(SEASON_UNKNOWN, |i| i as c_int);
            m.show_title = clean(&it.grandparent_title);
            m.ep_index = it.index as c_int;
        }
        2 => {
            // season: parent show = parent, season number = index
            m.show_rk = clean(&it.parent_rating_key);
            m.season_index = it.index as c_int;
            m.show_title = clean(&it.parent_title);
        }
        _ => {}
    }
    // A COLLECTION HAS NO WATCH OR RESUME STATE of its own, whatever counters the server sends
    // with it. This is the one place that says so: both flags are false and `resume_ms` is zero
    // below, and every reader (the poster mark, `resume_frac`, the item menu) trusts the row.
    //
    // shows/seasons count leaves (a show with any watched episode is no longer "unwatched");
    // movies/episodes key on viewCount absence (docs/pms-api.md §2)
    m.unwatched = match m.kind {
        1 | 2 => it.viewed_leaf_count == 0 && it.leaf_count > 0,
        KIND_COLLECTION => false,
        _ => it.view_count == 0,
    };
    // …and DONE is its own question, not the negation of that one: for a container it takes ALL the
    // leaves, so a show three episodes in is neither (see the `watched` field's doc).
    m.watched = match m.kind {
        1 | 2 => it.leaf_count > 0 && it.viewed_leaf_count >= it.leaf_count,
        KIND_COLLECTION => false,
        _ => it.view_count > 0,
    };
    // `childCount` is a collection's member count and a show's season count; on a movie, episode
    // or season it is not sent, so the other kinds stay 0.
    if matches!(m.kind, 1 | KIND_COLLECTION) {
        m.child_count = it.child_count.max(0);
    }
    fill_caption_facts(&mut m, it);
    m.title = clean(&it.title);
    m.year = it.year as c_int;
    m.rating = clean(&it.content_rating);
    m.dur_ns = if it.duration > 0 {
        it.duration * 1_000_000
    } else {
        0
    };
    m.resume_ms = if m.kind == KIND_COLLECTION { 0 } else { it.view_offset };
    // poster: prefer the show poster for episodes (grandparentThumb) so a landscape
    // episode still doesn't fill a portrait card
    let thumb = if it.grandparent_thumb.is_empty() {
        &it.thumb
    } else {
        &it.grandparent_thumb
    };
    m.thumb = clean(thumb);
    // …and the item's OWN thumb, unsubstituted. The line above is right for a POSTER shelf and
    // wrong for a landscape one, and both exist: an episode's own thumb is a 16:9 still, so Home's
    // portrait cards want the show poster, while a 420x236 tile wants the still — with the
    // substitution applied, a search for a show drew the same fanart on every episode in the row.
    //
    // Kept as a second field rather than resolved per caller because `parse_item` runs on a worker
    // and cannot know which shelf will draw the row. Empty on a movie, where `thumb` already IS
    // the item's own.
    // **Keyed on the item BEING an episode, not on the show poster existing.** It used to be
    // `grandparent_thumb.is_empty()`, which is a proxy that fails in the one direction that
    // matters: an episode whose show has no poster kept its own 16:9 still ONLY in `thumb`, and
    // `widgets::still_key` prefers `art` over `thumb` — so a landscape tile drew the show's shared
    // backdrop while the episode's own still sat right there unused, which is the opposite of the
    // documented still -> art -> poster chain.
    m.still = if m.kind == 3 {
        clean(&it.thumb)
    } else {
        String::new()
    };
    m.art = clean(&it.art);
    m.summary = clean(&it.summary);
    m.rk = clean(&it.rating_key);
    m.versions = it.media.len().min(u32::MAX as usize) as u32;
    // Media[0]: codecs + Part[0].key (movies/episodes; a show container has none)
    if let Some(md) = it.media.first() {
        m.vcodec = clean(&md.video_codec);
        m.acodec = clean(&md.audio_codec);
        if let Some(p0) = md.part.first() {
            m.part = clean(&p0.key);
        }
    }
    // UltraBlurColors -> the ambient gradient. `UltraBlurColors::corners` owns the corner ORDER and
    // the all-black-envelope guard (shared with the detail store, which keys the same wash off the
    // LOADED item); `de_ultrablur` already accepted both the array and object shapes PMS returns
    // (D-1), so blur populates where the old object-only read left it blank.
    if let Some(blur) = it.ultra_blur_colors.and_then(|u| u.corners()) {
        m.blur = blur;
        m.has_blur = true;
    }
    m
}

// The full-library browse path lives in `crate::browse` (the Library screen's per-section
// PAGED catalog — sparse store + off-thread page fetches via `section_items_query`). This
// module stays hub-only; `browse` reuses `parse_item` above for its listings.

// ---- home hubs: the merged Continue Watching row, over the catalog's cards ----
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HubRow {
    title: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    more: bool,
}
fn hubs(state: &PmsState) -> &Vec<HubRow> {
    &published_home(state).hubs
}
/// A retained publication, independent of subsequent store commits. Cloning copies one Arc,
/// never a movie or string. The status is captured alongside the catalog, including failed
/// fetches which keep the previous content and therefore do not move its generation.
#[derive(Clone)]
pub struct HubsSnapshot {
    data: Arc<HomeCatalog>,
    generation: u32,
    state: HubState,
}

pub fn hubs_snapshot(state: &PmsState) -> HubsSnapshot {
    HubsSnapshot {
        data: Arc::clone(published_home(state)),
        generation: state.catalog_gen,
        state: hub_state(state),
    }
}

impl HubsSnapshot {
    /// An explicit empty retained publication; fixture construction must not capture globals.
    #[cfg(any(test, feature = "test-support"))]
    pub fn empty_for_test() -> Self {
        Self { data: Arc::new(HomeCatalog::default()), generation: 0, state: HubState::Loading }
    }

    pub fn view(&self) -> HubsView<'_> {
        HubsView { data: &self.data, generation: self.generation, state: self.state }
    }
}

/// Frame-borrowed Home data. Every reference is tied to the retained publication, not a static
/// catalog that an effect could replace. The bridge owns the snapshot; a screen reads this and keeps nothing of the publication past the frame (Home keeps the `Arc` of each card a landing removes, not the catalog).
#[derive(Clone, Copy)]
pub struct HubsView<'a> {
    data: &'a Arc<HomeCatalog>,
    pub generation: u32,
    pub state: HubState,
}

#[derive(Clone, Copy)]
pub struct HubRef<'a> {
    pub title: &'a str,
    pub items: &'a [Arc<PmsMovie>],
    /// Server offset of the current window, used to request an earlier page.
    pub offset: usize,
    pub more: bool,
}

impl<'a> HubsView<'a> {
    pub fn hub_count(self) -> usize { self.data.hubs.len() }
    pub fn hub(self, index: usize) -> Option<HubRef<'a>> {
        let row = self.data.hubs.get(index)?;
        Some(HubRef { title: &row.title, offset: row.offset, more: row.more, items: &self.data.items })
    }

    /// Server-scoped catalog lookup by `(sid, rk)`, over the retained publication rather than a
    /// global — see [`index_of_rk`]'s doc for why the scan must not compare `rk` alone.
    pub fn find(self, sid: ServerId, rk: &str) -> Option<&'a PmsMovie> {
        self.data.items.iter().find(|m| plx_plex::plex::same_item((m.sid, &m.rk), (sid, rk))).map(|m| &**m)
    }
}

/// number of home hubs
pub fn hub_count(state: &PmsState) -> usize {
    hubs(state).len()
}
/// Item count in hub `i`, read straight off the published catalog. Test-only: production reads
/// the retained publication ([`HubsView::hub`]), and this is what other modules' store and
/// dispatcher tests assert a landing with.
#[cfg(any(test, feature = "test-support"))]
pub fn hub_len(state: &PmsState, i: usize) -> usize {
    hubs(state).get(i).map_or(0, |_| catalog(state).len())
}

/// item `col` of hub `hub`, or None
#[cfg(any(test, feature = "test-support"))]
pub fn hub_item(state: &PmsState, hub: usize, col: usize) -> Option<&PmsMovie> {
    hubs(state).get(hub)?;
    movie(state, col)
}

/// Refetch the home hubs OFF the main thread — every source on a worker, the owned one included,
/// landing through [`pump`] like any other fetch. **MAIN THREAD, NON-BLOCKING.**
///
/// No reconcile call here, and none is owed anywhere: [`commit`] performs the re-selection and the
/// repaint itself, at the only moment the catalog those surfaces index into actually moves.
fn request_refetch_hubs(state: &mut PmsState, adapter: &Arc<PmsAdapter>,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    // A test reaching this outside `plx_base::testlock::serial()` races some other module's test — see
    // `lib.rs::testlock`.
    #[cfg(any(test, feature = "test-support"))]
    plx_base::testlock::assert_held("the pms hub catalog (request_refetch_hubs)");
    state.hub_gen = state.hub_gen.wrapping_add(1); // supersede every retry already in flight
    sync_roster(state);
    let gen = state.hub_gen;
    let mut srcs = std::mem::take(&mut state.srcs);
    // A superseded worker's landing is dropped on the generation above, so releasing the
    // single-flight latches here cannot double-apply anything — and without it a source whose
    // worker was in flight across this call would stay latched and never fetch again. An
    // authoritative request supersedes any older flight, so release every latch here.
    let mut endpoints = crate::stores::EndpointRefreshSet::default();
    for s in srcs.iter_mut() {
        s.fetching = false;
        s.abandoned.clear();
        s.page = None;
        s.staged = None; // a prompted read supersedes what a quiet one brought
        s.quiet = false;
        s.quiet_owed = false;
    }
    let mut turn = fanout_turn(&mut state.fanout, &srcs, |_| true);
    for s in srcs.iter_mut() {
        if let Some(request) = retry_now_gated(&mut turn, gen, adapter, s, launch) { endpoints.insert(request); }
    }
    state.srcs = srcs;
    endpoints
}

/// Apply `edit` ([`ViewEdit`]) to every Continue Watching card `at` covers and re-commit Home. Returns
/// whether anything matched. **MAIN THREAD** — it rebuilds the catalog the UI holds `&'static` rows
/// out of.
///
/// It edits each source's own last PROJECTION and re-runs the pure [`merge`], rather than splicing
/// the committed catalog, so the lanes and the published row cannot disagree.
///
/// This is one half of a pair and is useless alone: it is what the user SEES, and the refetch the
/// write's landing kicks is what the server SAYS. Where they disagree the refetch wins, silently.
fn edit_item(state: &mut PmsState, at: &ViewAt, edit: ViewEdit) -> bool {
    // Same test-only catalog guard as `request_refetch_hubs` — the catalog is `PmsState`, a
    // field of the per-`Bridge` `HubsStore`, not a crate-global; see `lib.rs::testlock` and D5.
    #[cfg(any(test, feature = "test-support"))]
    plx_base::testlock::assert_held("the pms hub catalog (edit_item)");
    let mut hit = false;
    for s in state.srcs.iter_mut() {
        if let Some(b) = s.last.as_mut() {
            hit |= apply_edit(b, at, edit);
        }
        // what a quiet read brought is the server from before this edit; it must carry the edit
        // when it lands, and it is not what the person sees, so it never decides `hit`
        if let Some(b) = s.staged.as_mut() { apply_edit(b, at, edit); }
    }
    if !hit {
        return false; // the item is on no shelf (a Library-grid or Related item): nothing to redraw
    }
    let build = merge(&state.srcs);
    commit(state, build);
    true
}

/// [`edit_item`] on ONE source's projection. Pure — no statics, no I/O — so the rule is
/// graded on the host rather than inferred from a screenshot.
fn apply_edit(b: &mut SourceBuild, at: &ViewAt, edit: ViewEdit) -> bool {
    // A deck removal is about the one row pressed; a watched change reaches what the scope names.
    let mine = |m: &PmsMovie| match edit {
        ViewEdit::Watched(_) | ViewEdit::Facts { .. } | ViewEdit::Offset { .. } => at.covers(m),
        ViewEdit::LeftDeck => at.is_item(m.sid, &m.rk),
        // a deleted show takes its episodes with it
        ViewEdit::Removed => at.covers(m),
    };
    match edit {
        ViewEdit::Watched(_) | ViewEdit::Facts { .. } | ViewEdit::Offset { .. } => {
            let mut hit = false;
            for c in b.cw.iter_mut().chain(b.lane.rows.iter_mut()) {
                if mine(&*c.m) && edit.changes(&*c.m) {
                    edit.apply(Arc::make_mut(&mut c.m));
                    hit = true;
                }
            }
            hit
        }
        // A deleted item is off the deck too; the refetch the removal owes
        // (`ViewStateState::want_hubs`) brings the row the server then has.
        ViewEdit::LeftDeck | ViewEdit::Removed => {
            let before = b.cw.len();
            b.cw.retain(|c| !mine(&*c.m));
            b.lane.remove(|row| mine(&*row.m)) || b.cw.len() != before
        }
    }
}

/// The three fields one row's watch state is spread over, moved together.
///
/// `resume_ms` goes with them, and it is the half that is easy to miss: [`PmsMovie::resume_frac`]
/// takes PRECEDENCE over the watched flag at the mark (`ui::widgets::poster_mark` — a re-watch in
/// flight outranks a finished item), so a row left holding its old `viewOffset` would wear the
/// progress bar it had before and show no tick at all — the press would read as having done
/// nothing. An unscrobble genuinely clears `viewOffset` server-side, and a scrobbled item leaves
/// the deck; where the server disagrees, its own refetch is a moment behind this and wins.
///
/// `pub` because the hub catalog stopped being the only store an optimistic edit reaches:
/// `browse`, `search` and `person` each hold their own rows and each flips them the same way, and
/// three copies of "which three fields" is three chances for one of them to leave the resume bar on.
pub fn set_watched(m: &mut PmsMovie, on: bool) {
    m.watched = on;
    m.unwatched = !on;
    m.resume_ms = 0;
}

/// The catalog/hubs pair the merge produces, before it is committed.
type HubBuild = (Vec<Arc<PmsMovie>>, Vec<HubRow>);

// ---- one source's contribution -----------------------------------------------------------------

/// A Continue Watching entry, carrying the sort key the MERGE needs. `lastViewedAt` used to be read
/// off the wire DTO and thrown away at parse time, because one server's hub arrived already in the
/// right order; across sources the order has to be re-established after the fact, so the key has to
/// survive the projection.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CwItem {
    pub(crate) last_viewed_at: i64,
    pub(crate) m: Arc<PmsMovie>,
    /// Where the listing behind `/hubs/continueWatching/items` holds this card; 0 until the deck
    /// is placed, when a preview card takes its place in the preview.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) position: usize,
}

fn is_zero(n: &usize) -> bool { *n == 0 }

/// ONE source's whole contribution to Home: its Continue Watching items, merged with everyone
/// else's into a single shelf.
///
/// Owned data only, so a worker can build it and hand it over through the mailbox, and a source can
/// KEEP the last one it answered with across a failure.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
struct SourceBuild {
    cw: Vec<CwItem>,
    /// This server's part of the Continue Watching deck beyond its preview (`stores::deck`). Absent
    /// until the row has a listing to read, so an older recording decodes unchanged.
    #[serde(default, skip_serializing_if = "deck::Lane::is_default")]
    lane: deck::Lane,
}

/// One server's part of a move of the Continue Watching deck.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    before: bool,
}

/// Withdraws the deck's pending move, whichever servers it was waiting on.
fn cancel_page(state: &mut PmsState) {
    state.deck_ask = None;
    for source in state.srcs.iter_mut().filter(|source| source.page.is_some()) {
        // The worker is reading and cannot be stopped; its landing will be dropped as stale. The
        // source stays spoken for until then (`abandoned`).
        if source.fetching { source.abandoned.push(source.seq); }
        source.page = None;
        source.fetching = false;
        source.seq = source.seq.wrapping_add(1);
        source.retry_n = 0;
        source.retry_s = 0.0;
    }
}

/// The shared body of `Page` and `CancelPage`, for both command runners.
fn run_page_cmd(state: &mut PmsState, adapter: &PmsAdapter, cmd: crate::stores::hubs::HubsCmd,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    use crate::stores::hubs::HubsCmd;
    match cmd {
        HubsCmd::CancelPage => cancel_page(state),
        // The asker read a window that a landing has since replaced: where its focus stood in
        // the old one says nothing about the new one, and moving that would slide the cards from
        // under a focus that is nowhere near the edge.
        HubsCmd::Page { before, seen } if seen == state.catalog_gen => {
            sync_roster(state);
            return request_deck_page(state, adapter, before, launch);
        }
        _ => {}
    }
    crate::stores::EndpointRefreshSet::default()
}

/// The batch read a deck lane goes back through once it is on its ledger: one row per key, in
/// request order.
fn many_items(client: &plx_plex::plex::Client, keys: &[String]) -> Option<plx_plex::plex::MediaContainer> {
    client.metadata_many(&keys.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The live sources' lanes, moved out so the deck can work on them as one slice; `put_lanes` returns
/// them. The order is the one `live_sources` gives, which is the deck's roster order.
fn take_lanes(srcs: &mut [Src]) -> (Vec<usize>, Vec<deck::Lane>) {
    let idx: Vec<usize> = (0..srcs.len()).filter(|&i| srcs[i].last.is_some()).collect();
    let lanes = idx.iter().filter_map(|&i| srcs[i].last.as_mut().map(|b| std::mem::take(&mut b.lane))).collect();
    (idx, lanes)
}

fn put_lanes(srcs: &mut [Src], idx: &[usize], lanes: Vec<deck::Lane>) {
    for (&i, lane) in idx.iter().zip(lanes) {
        if let Some(build) = srcs[i].last.as_mut() { build.lane = lane; }
    }
}

/// Puts the deck on the lanes that have not got it (a first answer, a server that joined, a lane
/// whose reload failed) and brings a refreshed window back to its bound.
fn settle_deck(srcs: &mut [Src], refreshed: bool) {
    if srcs.iter().filter_map(|s| s.last.as_ref()).all(|b| b.lane.placed) && !refreshed { return; }
    let previews: Vec<Vec<CwItem>> = srcs.iter().filter_map(|s| s.last.as_ref()).map(|b| b.cw.clone()).collect();
    let (idx, mut lanes) = take_lanes(srcs);
    let refs: Vec<&[CwItem]> = previews.iter().map(Vec::as_slice).collect();
    deck::place(&mut lanes, &refs);
    if refreshed { deck::fit(&mut lanes); }
    put_lanes(srcs, &idx, lanes);
}

/// Moves the deck one page in a direction; a lane that could not be read stays where it is.
fn advance_deck(srcs: &mut [Src], before: bool) {
    for s in srcs.iter_mut() { drop_staging(s); } // its lane would put the deck back
    let (idx, mut lanes) = take_lanes(srcs);
    deck::advance(&mut lanes, !before, deck::PAGE);
    put_lanes(srcs, &idx, lanes);
}

/// A move of the Continue Watching deck. Every lane that holds too few rows to be sure of the next
/// cards is read through the fan-out gate; when each of those has landed (or is retrying) the deck
/// moves. With nothing to read, it moves at once.
fn request_deck_page(state: &mut PmsState, adapter: &PmsAdapter, before: bool,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    let mut endpoints = crate::stores::EndpointRefreshSet::default();
    if state.deck_ask.is_some() { return endpoints; }
    let gen = state.hub_gen;
    let mut srcs = std::mem::take(&mut state.srcs);
    let (idx, lanes) = take_lanes(&mut srcs);
    let short: Vec<usize> = deck::needs(&lanes, !before, deck::PAGE).into_iter().map(|k| idx[k]).collect();
    put_lanes(&mut srcs, &idx, lanes);
    if idx.is_empty() || srcs.iter().any(|s| s.last.as_ref().is_some_and(|b| !b.lane.placed)) {
        state.srcs = srcs;
        return endpoints;
    }
    let mut waiting = Vec::new();
    for &i in &short {
        let s = &mut srcs[i];
        if refresh_src_lifecycle(s) || s.fetching || s.page.is_some() || s.state != HubState::Ready
            || !s.abandoned.is_empty() { continue; }
        s.retry_n = 0;
        s.page = Some(PageQuery { before });
        waiting.push(i);
    }
    if waiting.is_empty() {
        advance_deck(&mut srcs, before);
        let build = merge(&srcs);
        state.srcs = srcs;
        commit(state, build);
        return endpoints;
    }
    let mut turn = fanout_turn(&mut state.fanout, &srcs, source_waiting);
    for &i in &waiting {
        if let Some(request) = kick_gated(&mut turn, gen, adapter, &mut srcs[i], &mut *launch) { endpoints.insert(request); }
    }
    state.deck_ask = Some(DeckAsk { before, waiting: waiting.iter().map(|&i| srcs[i].sid).collect() });
    state.srcs = srcs;
    endpoints
}

/// The deck's pending move has nothing left to wait for: every server it asked has landed, or
/// failed and is retrying (or gave the page up).
fn deck_ready(ask: &DeckAsk, srcs: &[Src]) -> bool {
    !ask.waiting.iter().any(|sid| srcs.iter().any(|s| s.sid == *sid && s.retry_n == 0 && s.page.is_some()))
}

/// A deck page's landing: the lane the read brought replaces the one held. (The edits published
/// since the read was issued are made again on every landing by [`replay_since_request`].)
fn land_lane(source: &mut Src, build: SourceBuild) -> bool {
    let Some(last) = source.last.as_mut() else { return false };
    last.lane = build.lane;
    true
}

/// The read describes the server from when it was issued, so the edits published since are made
/// again on what it brought: a removed card stays out and a marked one stays marked.
fn replay_since_request(source: &Src, build: &mut SourceBuild) {
    for (at, edit) in source.ledger.since(source.stamp) { apply_edit(build, &at, edit); }
}

/// Every card Home shows, as `(server, ratingKey)`.
pub fn held_keys(state: &PmsState) -> crate::stores::HeldKeys {
    let mut keys = crate::stores::HeldKeys::new();
    for item in &published_home(state).items { crate::stores::push_held(&mut keys, item.sid, &item.rk); }
    keys
}

/// The servers Home reads, in display order.
pub fn source_ids(state: &PmsState) -> Vec<ServerId> { state.srcs.iter().map(|s| s.sid).collect() }

/// Is a quiet read's answer waiting to land? Cheap enough to ask every frame, before anything is
/// built to judge it.
pub fn has_staged(state: &PmsState) -> bool { state.srcs.iter().any(|s| s.staged.is_some()) }

/// Drops what a quiet read holds for `s`. A quiet read still out is superseded rather than left to
/// land as an ordinary full read, which would publish at its own time.
fn drop_staged(s: &mut Src) {
    s.staged = None;
    s.quiet_owed = false;
    if std::mem::take(&mut s.quiet) {
        s.fetching = false;
        s.deferred = false;
        s.seq = s.seq.wrapping_add(1);
    }
}

/// Drops the answer a quiet read staged because something moved under it (a page or the deck), and
/// owes the read again: the update it carried must not be lost.
fn drop_staging(s: &mut Src) {
    if s.staged.take().is_some() { s.quiet_owed = true; }
}

/// A quiet read that could not be started or answered: the source stays exactly as it was, with no
/// failed state, and the next quiet read waits out a back-off. No rediscovery is asked.
fn quiet_failed(s: &mut Src) {
    s.quiet = false;
    s.deferred = false;
    s.quiet_fails = s.quiet_fails.saturating_add(1);
    s.quiet_after = QUIET_SPACING_S.max(backoff_secs(s.quiet_fails));
}

/// `HubsCmd::RefetchSourceQuiet`: read ONE source's hubs again without publishing. Never bumps
/// `hub_gen` and touches no other source. Not asked while the source is not Ready or a whole-source
/// (prompted) read of any source is out: that one publishes what this would have staged. Not asked
/// while this source has a page read out, nor inside the spacing after its last quiet read; those
/// two are owed (`Src::quiet_owed`) and made by a later tick.
fn refetch_source_quiet(state: &mut PmsState, adapter: &PmsAdapter, sid: ServerId,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    let mut endpoints = crate::stores::EndpointRefreshSet::default();
    let mut srcs = std::mem::take(&mut state.srcs);
    let prompted_out = srcs.iter().any(|s| (s.fetching || s.deferred) && !s.quiet && s.page.is_none());
    if let Some(i) = srcs.iter().position(|s| s.sid == sid) {
        let s = &mut srcs[i];
        if s.page.is_some() {
            s.quiet_owed = true;
        } else if !prompted_out && !s.fetching && !s.deferred && s.state == HubState::Ready {
            if s.quiet_after > 0.0 {
                s.quiet_owed = true;
            } else {
                s.quiet_owed = false;
                s.quiet = true;
                s.quiet_after = QUIET_SPACING_S;
                let gen = state.hub_gen;
                let mut turn = fanout_turn(&mut state.fanout, &srcs, source_waiting);
                if let Some(request) = kick_gated(&mut turn, gen, adapter, &mut srcs[i], launch) { endpoints.insert(request); }
            }
        }
    }
    state.srcs = srcs;
    endpoints
}

/// The quiet reads that were wanted and could not be made, made now that their source is idle.
fn pump_owed_quiet(state: &mut PmsState, adapter: &PmsAdapter,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    let mut endpoints = crate::stores::EndpointRefreshSet::default();
    let owed: Vec<ServerId> = state.srcs.iter()
        .filter(|s| s.quiet_owed && s.page.is_none() && !s.fetching && !s.deferred && s.quiet_after <= 0.0)
        .map(|s| s.sid).collect();
    for sid in owed { endpoints.merge(refetch_source_quiet(state, adapter, sid, &mut *launch)); }
    endpoints
}

/// What the staged answers would change in the published catalog.
enum Shift {
    /// Nothing at all.
    None,
    /// Only what the row says about itself (its window), not what it shows.
    Meta,
    /// The row added, removed or renamed: the ground itself shifts.
    Structural,
    /// The row holds different cards.
    Cards,
}

fn shift(old: &HomeCatalog, new: &HubBuild) -> Shift {
    let titles = |hubs: &[HubRow]| hubs.iter().map(|hub| hub.title.clone()).collect::<Vec<_>>();
    let same_cards = old.items.len() == new.0.len()
        && old.items.iter().zip(&new.0).all(|(x, y)| Arc::ptr_eq(x, y) || **x == **y);
    if titles(&old.hubs) != titles(&new.1) { Shift::Structural }
    else if !same_cards { Shift::Cards }
    else if old.hubs != new.1 { Shift::Meta }
    else { Shift::None }
}

/// `HubsCmd::Publish`: lands what quiet reads staged when nothing the person is looking at moves.
/// Home covered: everything lands at once. Home showing: the row appearing or disappearing waits,
/// and changed cards wait while the focus is on the row or a press is live; anything else lands. The
/// decision is made on the catalog the staged answers would build, so it is data here and not a
/// rule each screen repeats. A verdict to wait is remembered against what it judged and not made
/// again until one of those moves.
fn publish_staged(state: &mut PmsState, home_top_visible: bool,
    focused_hub: Option<usize>, press_live: bool) {
    if !has_staged(state) { return; }
    let key = PublishKey { catalog_gen: state.catalog_gen, staged_gen: state.staged_gen,
        visible: home_top_visible, focused_hub, press_live };
    if state.publish_memo == Some(key) { return; }
    let mut srcs = std::mem::take(&mut state.srcs);
    // The trial refits the deck of every source (`settle_deck`); what waits must leave every lane as
    // it was, the sources that staged nothing included.
    let lanes: Vec<Option<deck::Lane>> = srcs.iter().map(|s| s.last.as_ref().map(|b| b.lane.clone())).collect();
    // swap the staged answers in; `olds` is what goes back if the commit waits
    let mut olds: Vec<(usize, Option<SourceBuild>)> = Vec::new();
    for (i, s) in srcs.iter_mut().enumerate() {
        let Some(new) = s.staged.take() else { continue };
        olds.push((i, s.last.replace(new)));
    }
    settle_deck(&mut srcs, true);
    let candidate = merge(&srcs);
    let change = shift(published_home(state), &candidate);
    let waits = home_top_visible && match change {
        Shift::None | Shift::Meta => false,
        Shift::Structural => true,
        Shift::Cards => press_live || focused_hub.is_some(),
    };
    if waits {
        for (i, old) in olds {
            srcs[i].staged = std::mem::replace(&mut srcs[i].last, old);
        }
        for (s, lane) in srcs.iter_mut().zip(lanes) {
            if let (Some(build), Some(lane)) = (s.last.as_mut(), lane) { build.lane = lane; }
        }
        state.srcs = srcs;
        state.publish_memo = Some(key);
        return;
    }
    state.publish_memo = None;
    state.srcs = srcs;
    if !matches!(change, Shift::None) { commit(state, candidate); }
}

/// GET one source's hubs and project them. `None` = the request failed (transport, HTTP, or
/// parse), which is NOT the same as a server with nothing on it (`Some` with an empty build) —
/// that distinction is the whole reason an empty library reads as Ready and not as an error.
///
/// The client AND its `sid` are passed IN, captured at the spawn site: a worker must never ask
/// which server is current (`browse.rs` states the rule, and a server switch mid-fetch would
/// otherwise stamp these rows with the other machine's id — the one thing every `(sid, rk)`
/// comparison downstream then trusts). A `&'static Client` also pins the exact address this fetch
/// was aimed at even if the registry re-points that slot mid-request.
fn fetch_source(c: &plx_plex::plex::Client, sid: ServerId) -> Option<SourceBuild> {
    let mut build = SourceBuild::default();
    // Its failure fails THIS SOURCE (`?`) — nothing of it commits and it retries on its own backoff.
    // Losing the row to a transient error would be worse than briefly showing the previous one.
    let cw = c.continue_watching(HUB_FETCH_COUNT)?;
    project_deck(&mut build, &cw, sid);
    with_lookahead(&mut build, sid, |start, size| c.continue_watching_page(start as i64, size as i64));
    Some(build)
}

/// The first window is the merge of the servers' previews, which is the deck's order only if no
/// server holds a newer card past its preview: one more page per server makes it so. A failed read
/// leaves the preview, and the lane reads on when the user asks.
fn with_lookahead(build: &mut SourceBuild, sid: ServerId,
    list: impl FnMut(usize, usize) -> Option<plx_plex::plex::MediaContainer>) {
    if build.cw.is_empty() || build.lane.done { return; }
    build.lane.rows = build.cw.clone();
    let _ = deck::read_ahead(sid, &mut build.lane, MAX_SHELF_ITEMS, list);
}

/// **A card a hub row can show: a type the product lists, with a poster.** The ONE rule every place
/// a hub row becomes a card reads (Home's deck, the Library's Recommended shelves and the sliding
/// window's two reads), so they cannot disagree about which item is a card.
///
/// **A title is not on the list.** A real PMS can send an empty `title` (a season 0 nobody named),
/// and an item the server left unnamed is still an item a household can open: a caption names a
/// tile by what it IS when the server gave it nothing else (`caption_policy::identity_line`: a
/// season "Specials" or "Season N", an episode its address or "Episode", a movie "Movie"). Dropping
/// the row for want of a title made an untitled season vanish from "Recently Added Seasons" and
/// reappear the moment it was titled.
pub(crate) fn shelf_card(it: &plx_plex::plex::Metadata, sid: ServerId) -> Option<PmsMovie> {
    if !listable(&it.kind) { return None; }
    let m = parse_item(it, sid);
    (!m.thumb.is_empty()).then_some(m)
}

/// The Continue Watching deck of `out`, from the dedicated hub.
fn project_deck(out: &mut SourceBuild, cw: &plx_plex::plex::MediaContainer, sid: ServerId) {
    // Continue Watching comes from the **dedicated** `/hubs/continueWatching` hub, not from
    // `/hubs`'s `home.continue` / `home.ondeck` pair: the dedicated hub already IS the row the
    // official app shows, which the pair would have to be merged by hand to reproduce.
    //
    // The reason it has to be the dedicated one, though, is `removeFromContinueWatching`: measured on
    // PMS 1.43.3, that action hides an item from `/hubs/continueWatching` and from `home.ondeck` but
    // **NOT** from `home.continue` (see `plex::Client::remove_from_continue_watching`). Built from the
    // pair, this shelf would keep drawing a card the server had been told to hide, and the context
    // menu's Remove row would look broken while the server had done exactly as asked.
    for hub in cw.hub.iter() {
        out.cw = hub
            .metadata
            .iter()
            .enumerate()
            .filter_map(|(position, it)| {
                shelf_card(it, sid).map(|m| CwItem {
                    last_viewed_at: it.last_viewed_at,
                    m: Arc::new(m),
                    position,
                })
            })
            .collect();
        if !out.cw.is_empty() {
            // The preview is the head of the listing behind `/hubs/continueWatching/items`; the
            // lane remembers where it ends so the deck can read on from there.
            let key = |it: Option<&plx_plex::plex::Metadata>| it.map_or_else(String::new, |it| clean(&it.rating_key));
            let more = hub.more || hub.total() > hub.metadata.len() || hub.metadata.len() >= HUB_FETCH_COUNT as usize;
            out.lane = deck::Lane::preview(&key(hub.metadata.first()), &key(hub.metadata.last()),
                hub.metadata.len(), hub.total(), !more);
            break; // the first hub that has anything in it IS the deck
        }
    }
}

// ---- the merge: every source, one Home ----------------------------------------------------------

/// Divide `budget` between sources that each want `want[i]`, so that **no source can starve
/// another**.
///
/// This is the whole of the multi-server budget rule. Handing the budget out first-come (which is
/// what a single running total does, and what this module did while there was only ever one server)
/// means the first source spends it: `/hubs` promotes several rows per library, so a four-library
/// server alone can spend the whole card budget and a share behind it draws nothing at all.
///
/// It is water-filling, not a flat `budget / n`: the smallest demand is served first and what it
/// does not use is RE-DIVIDED among the rest, so a modest source costs nobody anything and two
/// greedy ones still split what is left evenly. A leftover pass in source order instead would hand
/// every unclaimed row to whoever came first, which is the starvation this exists to prevent
/// wearing a fairer name. Pure, so the rule is graded on the host rather than inferred from a
/// screenshot.
///
/// `pub` for `crate::person`, whose Movies/Shows shelves are the same merge one level down:
/// a prolific actor's films on the server you arrived through would otherwise fill the row and
/// leave the share behind it nothing — which is the bug that store exists to fix, re-created inside
/// it. One water-filling rule, not two.
pub fn allot(budget: usize, want: &[usize]) -> Vec<usize> {
    let n = want.len();
    let mut out = vec![0usize; n];
    let mut left = budget;
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| want[i]); // stable: equal demands keep source order, our own first
    for (k, &i) in order.iter().enumerate() {
        // `.max(1)` so a budget smaller than the source count reaches as many sources as it can
        // rather than nobody; `.min(left)` keeps that honest once it runs out.
        let share = (left / (n - k)).max(1).min(left);
        out[i] = want[i].min(share);
        left -= out[i];
    }
    out
}

/// Merge every source's last good projection into the one catalog/hubs pair the UI reads.
/// PURE — no statics, no I/O — which is what makes the ordering gradeable on the host.
///
/// Home is **Continue Watching**, merged across every source and sorted by `lastViewedAt`
/// descending, so a borrowed item holds first position exactly when the owner watched it last. It
/// carries no annotation. This is the official client's own shape: the owner's screenshots show a
/// friend's two films sitting BETWEEN their own three, in one row.
///
/// A source that has never answered contributes nothing at all. One that answered and has since
/// failed keeps the cards it last had, which is the other half of the same rule — a transient
/// failure must not blank a populated Home, and a source that is really gone leaves the ROSTER,
/// which is what drops its cards.
fn merge(srcs: &[Src]) -> HubBuild {
    let live: Vec<&SourceBuild> = srcs.iter().filter_map(|s| s.last.as_ref()).collect();
    // Once the deck is placed it is the merge of every server's lane window (`stores::deck`); before
    // that (a fixture that never settled) it is the previews, sorted.
    let lanes: Vec<&deck::Lane> = live.iter().map(|b| &b.lane).collect();
    let (mut cw, offset, more): (Vec<&CwItem>, usize, bool) =
        if !lanes.is_empty() && lanes.iter().all(|lane| lane.placed) {
            let (cards, before, after) = deck::merge_deck(&lanes);
            let offset = if before { lanes.iter().map(|lane| lane.lo).sum::<usize>().max(1) } else { 0 };
            (cards.into_iter().map(|(_, c)| c).collect(), offset, after)
        } else {
            let mut cw: Vec<&CwItem> = live.iter().flat_map(|b| b.cw.iter()).collect();
            // stable: equal timestamps keep source order, so the owned server wins a tie
            cw.sort_by(|a, b| b.last_viewed_at.cmp(&a.last_viewed_at));
            (cw, 0, false)
        };
    cw.truncate(MAX_SHELF_ITEMS);
    let items: Vec<Arc<PmsMovie>> = cw.into_iter().map(|c| Arc::clone(&c.m)).collect();
    let hubs = if items.is_empty() { Vec::new() } else {
        vec![HubRow { title: plx_platform::i18n::msg::browse_home_continue_watching().to_string(), offset, more }]
    };
    (items, hubs)
}

/// Approximate resident bytes of a catalog: each card's struct plus the heap its strings own.
fn catalog_bytes(cat: &[Arc<PmsMovie>]) -> usize {
    cat.iter()
        .map(|m| {
            std::mem::size_of::<PmsMovie>()
                + [
                    &m.title, &m.rating, &m.part, &m.thumb, &m.still, &m.art, &m.summary, &m.rk,
                    &m.vcodec, &m.acodec, &m.show_rk, &m.show_title, &m.aired,
                ]
                .iter()
                .map(|s| s.capacity())
                .sum::<usize>()
        })
        .sum()
}

// ---- fetch state machine: PER SOURCE loading / ready / failed + the automatic-retry backoff ----
//
// Modelled on `browse.rs`'s page store, deliberately, because it already learned two of the three
// lessons this needed: a FAILED fetch must never overwrite a populated store (one wifi hiccup used
// to blank a whole grid permanently), and a fast-failing network must be held off by a countdown
// rather than re-spawning a worker every frame.
//
// The third only appears with a second server, and every piece of it was process-global before:
// **a verdict belongs to a SOURCE, not to Home.** One `?` chain meant a dead share aborted the whole
// build and nothing committed — on a cold boot, a whole-screen "Can't reach your Plex server" about
// a library that was answering perfectly well. One in-flight latch meant a share that takes eight
// seconds to time out held the owned server's retry behind it. One backoff meant the ladder a dead
// share had climbed to 30 s was the ladder every other source then waited on.

/// What a source's last fetch produced. Home's loading / empty / error read-out is a projection of
/// these ([`hub_state`] folds them): an empty catalog is only an empty *screen* when a fetch
/// actually succeeded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HubState {
    /// a fetch is in flight, or the first one hasn't run yet — nothing to show is not an answer
    Loading,
    /// the server answered; the catalog is whatever it says it is (possibly legitimately empty)
    Ready,
    /// the fetch failed — whatever this source last answered with is untouched and [`pump`] is
    /// counting down to the next automatic attempt for it alone
    Failed,
}

/// A source Home is built from, plus everything the fetch state machine knows about it.
/// Main-thread only, behind [`SRCS`].
struct Src {
    /// The registry slot every fetch for this source is issued through — and the id stamped onto
    /// every row it parses.
    sid: ServerId,
    /// Registry lifecycle currently represented by this slot. A slot id survives repoint, so the
    /// pointer and credential generation are part of the source identity too.
    client: Option<&'static plx_plex::plex::Client>,
    token_gen: u32,
    /// **The CREDIT** for this source — `plex::servers::owner_credit`'s answer. `"friend"` for a
    /// borrowed server; **empty when there is nobody to credit**, which is our own server, the
    /// household's own server whichever Plex Home profile is watching, and a share plex.tv never
    /// named. Read from the registry at [`sync_roster`] time, never inside a worker.
    ///
    /// [`roster`] groups the uncredited ones first, so an empty string also orders Home: at a tie
    /// our own card leads.
    handle: String,
    state: HubState,
    /// Single flight, PER SOURCE. Cleared only where a landing is taken, where the spawn was
    /// refused, or where an authoritative fetch has invalidated everything in flight — drop one of
    /// those and this source never fetches again for the rest of the session.
    fetching: bool,
    /// Assigned by every [`kick`] from the store-wide request sequence. A landing whose seq is not
    /// the latest is a superseded worker's and
    /// is dropped: [`HUB_GEN`] says "a different account or server set", this says "an older attempt
    /// at the same one", and only the pair rules out both double-applies.
    seq: u32,
    page: Option<PageQuery>,
    /// Page reads withdrawn (focus left the edge) while their worker was already reading, by `seq`.
    /// A worker cannot be stopped; its landing is dropped as stale (`seq` moved on) and removes its
    /// entry. While an entry stands the source is not asked for a page again, so rocking across an
    /// edge never has two reads of one lane out.
    abandoned: Vec<u32>,
    retry_s: f32,
    retry_n: u32,
    /// A fetch was wanted and the fan-out gate had no room for it. Stays set until the fetch starts,
    /// so the tick asks again; nothing is dropped.
    deferred: bool,
    /// The publish order of view-state edits (`stores::Stores` shares one across the stores), and
    /// where the read now in flight for this source was issued in it: its landing describes the
    /// server from before every edit published since, so it is given them again
    /// ([`replay_since_request`]). A read issued after an edit carries the edit already.
    ledger: crate::viewledger::ViewLedger,
    stamp: crate::viewledger::Stamp,
    /// The projection this source last ANSWERED with, kept across a failure. This is what makes a
    /// failure never blank a populated Home; `None` (never answered) is what makes a dead source
    /// contribute nothing at all — no heading, no empty shelf, no spinner row.
    last: Option<SourceBuild>,
    /// What a QUIET read ([`HubsCmd::RefetchSourceQuiet`](crate::stores::hubs::HubsCmd)) brought,
    /// held back from `last` until [`HubsCmd::Publish`](crate::stores::hubs::HubsCmd) lets it land.
    staged: Option<SourceBuild>,
    /// The read this source has out, or is owed by the fan-out gate, is a quiet one: its landing is
    /// staged, and a failure leaves the source exactly as it was. Kept here, not on the request or
    /// the landing, so a quiet ask the gate deferred is still quiet when a tick launches it and so
    /// the recorded landing format does not change.
    quiet: bool,
    /// A quiet read is wanted and could not be made yet: it was coalesced, refused because this
    /// source had a page read out, or its staged answer was dropped by one. The tick asks again
    /// once the source is idle.
    quiet_owed: bool,
    /// Seconds before this source may start another quiet read: the spacing after one, the
    /// back-off after a failed one.
    quiet_after: f32,
    quiet_fails: u32,
}

/// The least spacing between two quiet reads of one source; asks inside it coalesce into one.
pub(crate) const QUIET_SPACING_S: f32 = 5.0;

impl Src {
    /// The request-state transition, independent of thread creation and network I/O. Mint only
    /// after admission to this source's single flight; the adapter receives the captured value.
    fn begin_request(
        &mut self,
        client: &'static plx_plex::plex::Client,
        generation: u32,
        mint: impl FnOnce() -> u32,
    ) -> Option<HubRequest> {
        if self.fetching { return None; }
        if self.page.is_some() && std::mem::take(&mut self.quiet) {
            // A page ask took over a quiet one the gate had deferred: this read is the page's, and
            // its lane-only answer must never be staged as the source's whole. The quiet read is
            // owed again.
            self.staged = None;
            self.quiet_owed = true;
        }
        let request = HubRequest {
            gen: generation, seq: mint(), sid: self.sid,
            client: LandingClient::live(client), token_gen: client.token_gen(),
            page: self.page.clone(),
            lane: self.last.as_ref().filter(|build| build.lane.placed).map(|build| build.lane.clone()),
        };
        self.client = Some(client);
        self.token_gen = request.token_gen;
        self.fetching = true;
        self.stamp = self.ledger.stamp(); // this read already carries every edit published so far
        if self.page.is_none() && !self.quiet { self.state = HubState::Loading; }
        self.retry_s = 0.0;
        self.seq = request.seq;
        Some(request)
    }

    fn new(sid: ServerId, handle: String) -> Src {
        let client = plx_plex::plex::client_for(sid);
        Src {
            sid,
            client,
            token_gen: client.map_or(0, |c| c.token_gen()),
            handle,
            state: HubState::Loading,
            fetching: false,
            seq: 0,
            page: None,
            abandoned: Vec::new(),
            retry_s: 0.0,
            retry_n: 0,
            deferred: false,
            ledger: Default::default(),
            stamp: 0,
            last: None,
            staged: None,
            quiet: false,
            quiet_owed: false,
            quiet_after: 0.0,
            quiet_fails: 0,
        }
    }
}

impl PmsState {
    /// Join the owner's view-state publish order, sources included (`Src::ledger`).
    pub(crate) fn share_ledger(&mut self, ledger: &crate::viewledger::ViewLedger) {
        self.ledger = ledger.clone();
        for s in &mut self.srcs { s.ledger = ledger.clone(); }
    }
}

fn refresh_src_lifecycle(s: &mut Src) -> bool {
    let client = plx_plex::plex::client_for(s.sid);
    let token_gen = client.map_or(0, |c| c.token_gen());
    let same = match (s.client, client) {
        (Some(a), Some(b)) => std::ptr::eq(a, b) && s.token_gen == token_gen,
        (None, None) => true,
        _ => false,
    };
    if same {
        return false;
    }
    s.client = client;
    s.token_gen = token_gen;
    s.fetching = false;
    s.abandoned.clear();
    s.page = None;
    s.staged = None;
    s.quiet = false;
    s.quiet_owed = false;
    // Retained cards may still paint during the new profile's fetch, but its request must
    // start at the preview rather than reuse the previous profile's listing positions.
    if let Some(build) = s.last.as_mut() { build.lane = Default::default(); }
    s.state = HubState::Loading;
    s.retry_s = 0.0;
    s.retry_n = 0;
    s.seq = s.seq.wrapping_add(1);
    true
}

// The source table and the roster fingerprint (SRCS/SEEN/SEEN_FACTS) live as `PmsState` fields
// now — `state.srcs`/`state.seen`/`state.seen_facts` — rebuilt from the roster by `sync_roster`;
// main-thread only, so no lock is needed.

/// One adapter resource and the logical identity under which this arrival knows it.
#[derive(Clone, Copy)]
struct LandingClient {
    /// Logical identity in the recording's process, preserved when replay binds another resource.
    instance: u32,
    resource: &'static plx_plex::plex::Client,
}

impl LandingClient {
    fn live(resource: &'static plx_plex::plex::Client) -> Self {
        Self { instance: resource.instance_gen(), resource }
    }
}

/// Everything a Home fetch needs from the main thread, captured before the adapter runs.
/// Completing it reads no current source, registry, generation or token state.
pub struct HubRequest {
    gen: u32,
    seq: u32,
    sid: ServerId,
    client: LandingClient,
    token_gen: u32,
    page: Option<PageQuery>,
    /// The Continue Watching lane this source holds once the deck is placed on it: a deck page reads
    /// from it, a refresh reloads it at its own offsets.
    lane: Option<deck::Lane>,
}

impl HubRequest {
    pub fn descriptor(&self) -> (u32, u32, u16, u32, u32) {
        (self.gen, self.seq, self.sid.raw(), self.client.instance, self.token_gen)
    }
    pub fn page_descriptor(&self) -> Option<serde_json::Value> {
        self.page.as_ref().map(|page| serde_json::json!({"before":page.before}))
    }
    fn fetch(&self) -> Option<SourceBuild> {
        let client = self.client.resource;
        let list = |start: usize, size: usize| client.continue_watching_page(start as i64, size as i64);
        let Some(page) = &self.page else {
            let mut build = fetch_source(client, self.sid)?;
            if let Some(old) = &self.lane {
                // A deck that has moved stays where it is: the lane is read again at its own
                // offsets, which also brings the progress of its cards up to date.
                if let Ok(lane) = deck::reload(self.sid, old, list) { build.lane = lane; }
            }
            return Some(build);
        };
        let mut lane = self.lane.clone()?;
        let read = if page.before {
            deck::read_behind(self.sid, &mut lane, deck::PAGE, list, |keys| many_items(client, keys))
        } else {
            deck::read_ahead(self.sid, &mut lane, deck::PAGE, list)
        };
        read.ok()?;
        Some(SourceBuild { lane, ..SourceBuild::default() })
    }
    fn complete(self, build: Option<SourceBuild>) -> Landing {
        Landing { gen: self.gen, seq: self.seq, sid: self.sid,
            client: Some(self.client), token_gen: self.token_gen, build }
    }
}

/// One source's finished (or failed) off-thread fetch. `build: None` deliberately carries no data,
/// so a failure can never be mistaken for "the server returned nothing".
#[derive(Clone)]
pub struct Landing {
    gen: u32,
    seq: u32,
    sid: ServerId,
    client: Option<LandingClient>,
    token_gen: u32,
    build: Option<SourceBuild>,
}
impl Landing {
    pub fn request_id(&self) -> u32 { self.seq }
}

// The backoff ladder (`backoff_secs`: 2s, 4s, 8s, 16s, then 30s forever) and its ends live in
// `plex::retry` — the plaintext grant's upgrade retry steps the same ladder, and `plex` cannot name
// this module. Home's fetch and Browse's section hubs keep reading it through here.
pub use plx_plex::plex::retry::backoff_secs;
#[cfg(test)]
use plx_plex::plex::retry::RETRY_MIN_S;

/// Home's fetch state, folded from every source — what the loading / empty / error read-out reads.
///
/// **Any source answering makes Home answered**, and the total-failure read-out is reserved for the
/// case where every one of them failed. That is the whole point of the fold: "Can't reach your Plex
/// server", drawn because a friend's machine is asleep, is a lie about the library that is working.
/// No source at all (before the first install) is Loading — nothing to show is not an answer.
// Only `hubs_snapshot` and this module's own tests read the fold; nothing outside `pms.rs` names
// it, so it stays module-private — the D3 hardening this file's other mutators cannot get (a
// sibling of `stores`, not a child of it, so `pub` is the tightest visibility Rust allows
// them; see the doc above `edit_item`/`reset`/`tick` et al.).
fn hub_state(state: &PmsState) -> HubState {
    let s = &state.srcs;
    if s.iter().any(|x| x.state == HubState::Ready) {
        HubState::Ready
    } else if !s.is_empty() && s.iter().all(|x| x.state == HubState::Failed) {
        HubState::Failed
    } else {
        HubState::Loading
    }
}

/// The sources Home is built from, in display order: our own servers first, then each share, each
/// group keeping registration order. The merge breaks a tie between two servers' cards in this
/// order.
///
/// The registry IS the granted roster — a server is in it only once plex.tv (or the
/// `plxnative-servers` dev trigger) handed us a token for it. The handle comes from the same place
/// (`ServerFacts`), so nothing here has an opinion about who a server belongs to that the Sources
/// list does not share.
fn roster() -> Vec<(ServerId, String)> {
    let mut own: Vec<(ServerId, String)> = Vec::new();
    let mut shared: Vec<(ServerId, String)> = Vec::new();
    for sid in plx_plex::plex::server_ids() {
        if plx_plex::plex::client_for(sid).is_none() {
            continue;
        }
        let handle = plx_plex::plex::server_facts(sid)
            .map(|f| f.handle.clone())
            .unwrap_or_default();
        if handle.is_empty() {
            own.push((sid, handle));
        } else {
            shared.push((sid, handle));
        }
    }
    own.append(&mut shared);
    own
}

/// A cheap fingerprint of what [`roster`] would return, so [`sync_roster`] can skip the rebuild on
/// the frames — almost all of them — where nothing has changed.
///
/// The registry's exact roster generation. Count was insufficient: replacing active slot 1 with
/// slot 2 leaves the same number and otherwise aliases the old roster forever.
fn roster_key() -> u64 {
    u64::from(plx_plex::plex::server_roster_gen())
}

#[cfg(any(test, feature = "test-support"))]
fn remember_roster(state: &mut PmsState) {
    state.seen = roster_key();
}

fn forget_roster(state: &mut PmsState) {
    state.seen = u64::MAX;
}

/// The other half of the fingerprint: `plex::servers`' facts epoch, what the roster SAYS about a
/// server, as opposed to which servers there are. `Src::handle` is a copy of the "Shared by …"
/// credit, so a credit re-graded by a roster refresh is a change this table must rebuild for — and
/// the roster epoch alone cannot see one.
fn facts_key() -> u32 {
    plx_plex::plex::server_facts_gen()
}

/// Bring the source table in line with the roster: a surviving source keeps everything it has
/// (its state, its backoff, and the build it last answered with), a new one arrives Loading and is
/// picked up by the next [`pump`], and one that has left takes its cards with it.
fn sync_roster(state: &mut PmsState) {
    let (k, fk) = (roster_key(), facts_key());
    // Both, and both swapped every time: a frame on which only one moved must still record the
    // other, or the next change to it reads as "unchanged" against a value from two epochs ago.
    let was_k = state.seen;
    let was_fk = state.seen_facts;
    state.seen = k;
    state.seen_facts = fk;
    if was_k == k && was_fk == fk {
        return;
    }
    let want = roster();
    let mut srcs = std::mem::take(&mut state.srcs);
    let mut out: Vec<Src> = Vec::with_capacity(want.len());
    // A retained source whose CREDIT moved — `plex::servers::owner_credit`'s answer. The order can
    // move with it (`roster` groups uncredited first), which a re-merge fixes.
    let mut restamped = false;
    for (sid, handle) in want {
        // One slot, one source. The way a roster came to name a slot twice was `plex::register`
        // answering with `current()` when the table was full; that now answers `ServerId::UNSET`,
        // which resolves to nothing and never reaches this list. The guard stays because a second
        // `Src` sharing a sid is worse than the mistake that produced it: every landing resolves to
        // the first of them, so the other never un-latches its single flight and silently stops
        // fetching for good.
        if out.iter().any(|x| x.sid == sid) {
            continue;
        }
        match srcs.iter().position(|x| x.sid == sid) {
            Some(i) => {
                let mut keep = srcs.remove(i);
                restamped |= keep.handle != handle && keep.last.is_some();
                keep.handle = handle;
                drop_staged(&mut keep);
                // Preserve the last good shelves while the replacement lifecycle fetches, but
                // release and supersede the old single-flight so it cannot wedge this slot.
                refresh_src_lifecycle(&mut keep);
                out.push(keep);
            }
            None => {
                let mut fresh = Src::new(sid, handle);
                fresh.ledger = state.ledger.clone();
                out.push(fresh);
            }
        }
    }
    // Whatever is left in `srcs` has left the roster — a share plex.tv no longer
    // grants. A worker still out for one of them posts a landing for a sid this table no longer
    // holds, which `pump` drops.
    let dropped = srcs.iter().any(|x| x.last.is_some());
    state.srcs = out;
    if dropped || restamped {
        let build = merge(&state.srcs);
        commit(state, build);
    }
}

/// Install a finished merge — the whole post-mutation ritual, not just the stores.
///
/// Catalog and hub row publish as one immutable snapshot. The generation moves on EVERY
/// publication, including optimistic edits and roster changes, so retained views can refresh.
/// Home's legacy focus self-clamps at its read accessors, and
/// `idle::invalidate` repaints a screen that may have settled — a shelf gaining or losing a card
/// has no spring behind it, so nothing else would report the change to the frame gate.
///
/// Those two used to be the CALLER's to remember, and the five commit sites did not agree: three
/// performed the pair, one legacy synchronous hub path reconciled only through a wrapper its other
/// caller bypassed, and [`reset`] did neither. What kept that last omission from being visible is that
/// `reset`'s one production caller routes away from the detail page first — not any property of
/// `reset`. A ritual every caller must repeat is the defect class, so it lives here, where a new
/// commit site cannot forget it and no site has to be checked against the others.
///
/// MAIN THREAD, and callers release the [`SRCS`] guard first: the re-selection re-enters this
/// module ([`index_of_rk`]) to walk the catalog just replaced.
fn commit(state: &mut PmsState, build: HubBuild) -> c_int {
    let (items, hubs) = build;
    let n = items.len();
    state.published = Some(Arc::new(HomeCatalog { items, hubs, heroes: [] }));
    state.catalog_gen = state.catalog_gen.wrapping_add(1);
    plx_machine::idle::invalidate();
    n as c_int
}

/// Record one source's success: it answers with this build from now on, and the backoff retires so
/// its next failure starts at the bottom of the ladder instead of inheriting a 30 s wait.
fn landed_ok(s: &mut Src, b: SourceBuild) {
    // The success twin of `landed_fail`'s line. Without it a source that fetched and answered was
    // indistinguishable in the log from one still in flight — "hubs: source 1 fetching" with
    // nothing after it says only that the worker started. The SLOT, never the handle (a plex.tv
    // username is the friend's, and the event log is what users send us).
    plx_base::eventlog::log(&format!(
        "hubs: source {} ok — {} in CW",
        s.sid.raw(),
        b.cw.len()
    ));
    s.last = Some(b);
    s.staged = None; // this answer is newer than anything a quiet read held
    s.quiet_owed = false;
    s.state = HubState::Ready;
    s.retry_n = 0;
    s.retry_s = 0.0;
}

/// Record one source's failure: keep whatever it last answered with and arm ITS next attempt.
fn landed_fail(s: &mut Src) -> crate::stores::EndpointRefresh {
    s.retry_n = s.retry_n.saturating_add(1);
    s.retry_s = backoff_secs(s.retry_n);
    if s.page.is_some() && s.retry_n >= 3 {
        s.page = None;
        s.retry_s = 0.0;
        plx_base::eventlog::log(&format!("hubs: source {} page failed after {} attempts", s.sid.raw(), s.retry_n));
        return crate::stores::EndpointRefresh { sid: s.sid };
    }
    if s.page.is_none() { s.state = HubState::Failed; }
    // the ONE line that says a dead source is dead ON PURPOSE and is coming back — without it the
    // whole recovery is invisible in the event log. The SLOT, never the handle: a plex.tv username
    // is the friend's, and the event log is what users send us.
    plx_base::eventlog::log(&format!(
        "hubs: source {} FAILED (attempt {}) — retrying in {:.0}s",
        s.sid.raw(),
        s.retry_n,
        s.retry_s
    ));
    // Retrying this Client can recover a transient outage, but not a network-topology change:
    // after Wi-Fi→LAN the same machine may need a different connection from its plex.tv Resource.
    // The application owns discovery. Return the request until source locks are released;
    // the caller propagates it alongside the unchanged store verdict.
    crate::stores::EndpointRefresh { sid: s.sid }
}

/// Step one source's retry countdown by `dt` seconds; true when its next attempt is due. Split out
/// so the ladder is testable without spawning a worker or touching a socket.
fn retry_due(s: &mut Src, dt: f32) -> bool {
    let left = s.retry_s - dt;
    s.retry_s = left.max(0.0);
    left <= 0.0
}

/// Spawn an off-thread fetch for ONE source (single flight); [`pump`] lands it. Every source takes
/// this path, including the primary during boot/profile activation: a blocking fetch on the SDL
/// loop would draw no frames while the loading spinner is supposed to be visible.
/// Keep request admission/state identical when another adapter holds the request instead of
/// launching a worker. The returned admission decision still controls latch release/backoff.
fn kick_with(gen: u32, adapter: &PmsAdapter, s: &mut Src, launch: impl FnOnce(HubRequest) -> bool) -> Option<crate::stores::EndpointRefresh> {
    refresh_src_lifecycle(s);
    if s.fetching {
        return None; // one in flight already — its spinner is the honest answer
    }
    // CAPTURE AT THE SPAWN SITE. The worker is handed this server's own `&'static Client` and its
    // slot id; it never asks which server is current, and a slot re-pointed mid-request cannot
    // redirect a fetch that is already out (`plex::servers` leaks each client precisely so that
    // reference stays live).
    let Some(c) = plx_plex::plex::client_for(s.sid) else {
        if s.quiet { quiet_failed(s); return None; }
        return Some(landed_fail(s));
    };
    let Some(request) = s.begin_request(c, gen,
        || adapter.next_request.fetch_add(1, Ordering::Relaxed)) else { return None };
    let sid = request.sid;
    let spawned = launch(request);
    if !spawned {
        // nothing will ever fill the mailbox (the thread limit refused us), so release the latch
        // here and back off — `pump` will try again on the ladder.
        s.fetching = false;
        if s.quiet { quiet_failed(s); return None; }
        if s.page.is_some() {
            // The system refusing a thread says nothing about the server, so a page ask does not
            // spend one of its three attempts on it; it backs off and asks again.
            s.retry_s = backoff_secs(s.retry_n.max(1));
            return Some(crate::stores::EndpointRefresh { sid: s.sid });
        }
        Some(landed_fail(s))
    } else {
        plx_base::eventlog::log(&format!("hubs: source {} fetching (off-thread)", sid.raw()));
        None
    }
}

/// The live worker adapter. Replay must replace this operation, not skip `begin_request` and
/// thereby leave its recorded result with no matching in-flight state.
///
/// The claim ([`owed`]) is raised here, on the calling (main) thread, before the worker exists, and
/// dropped again if the OS refuses the spawn: a launcher that does not come through here never
/// raises it.
pub fn spawn_fetch(adapter: &Arc<PmsAdapter>, request: HubRequest) -> bool {
    // A test's refusal stands in for the OS refusing the thread, so it is taken AFTER the claim is
    // raised and must give it back, exactly as the real refusal does.
    #[cfg(any(test, feature = "test-support"))]
    let refused = REFUSE_FETCH_FOR_TEST.with(|flag| flag.get());
    #[cfg(not(any(test, feature = "test-support")))]
    let refused = false;
    #[cfg(any(test, feature = "test-support"))]
    let late = LATE_FETCH_FOR_TEST.with(|late| late.get())
        .map(|(extra, items)| (extra, items, adapter.takes.load(Ordering::SeqCst)));
    let worker_adapter = Arc::clone(adapter);
    adapter.owed.fetch_add(1, Ordering::SeqCst);
    let spawned = !refused && plx_base::task::spawn_small("hubs", move || {
        #[cfg(any(test, feature = "test-support"))]
        let build = match late {
            Some((extra, items, takes_at_spawn)) =>
                late_build_for_test(&worker_adapter, takes_at_spawn, extra, items),
            None => catch_unwind(std::panic::AssertUnwindSafe(|| request.fetch())).ok().flatten(),
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let build = catch_unwind(std::panic::AssertUnwindSafe(|| request.fetch())).ok().flatten();
        // Outside the panic guard: every admitted worker answers, including a panicking fetch.
        worker_adapter.results.lock().unwrap_or_else(|e| e.into_inner()).push(request.complete(build));
    });
    if !spawned {
        adapter.owed.fetch_sub(1, Ordering::SeqCst);
    }
    spawned
}

#[cfg(any(test, feature = "test-support"))]
plx_base::tls! {
    static LATE_FETCH_FOR_TEST: std::cell::Cell<Option<(u32, usize)>> = const { std::cell::Cell::new(None) };
}

/// Replace only the network fetch of every [`spawn_fetch`] this test thread makes inside `f` with
/// a worker that answers with `items` movies LATE: it posts only after the adapter's mailbox has
/// been taken at least once since the spawn (so a take that does not wait finds it empty, every
/// time), then yields `extra` more times so its post lands at a varying point of the poll loop of
/// a take that does. Both waits are counts, never clocks, and bounded.
#[cfg(any(test, feature = "test-support"))]
pub fn with_late_fetches_for_test<R>(extra: u32, items: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<(u32, usize)>);
    impl Drop for Restore {
        fn drop(&mut self) { LATE_FETCH_FOR_TEST.with(|late| late.set(self.0)); }
    }
    let _restore = Restore(LATE_FETCH_FOR_TEST.with(|late| late.replace(Some((extra, items)))));
    f()
}

#[cfg(any(test, feature = "test-support"))]
fn late_build_for_test(adapter: &PmsAdapter, takes_at_spawn: u32, extra: u32, items: usize) -> Option<SourceBuild> {
    for _ in 0..50_000_000u64 {
        if adapter.takes.load(Ordering::SeqCst) > takes_at_spawn { break; }
        std::thread::yield_now();
    }
    for _ in 0..extra { std::thread::yield_now(); }
    Some(build_test(items))
}

#[cfg(any(test, feature = "test-support"))]
plx_base::tls! {
    static REFUSE_FETCH_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Replace only the OS spawn boundary on this test thread, including nested callers in stores.
#[cfg(any(test, feature = "test-support"))]
pub fn with_refused_fetches_for_test<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) { REFUSE_FETCH_FOR_TEST.with(|flag| flag.set(self.0)); }
    }
    let _restore = Restore(REFUSE_FETCH_FOR_TEST.with(|flag| flag.replace(true)));
    f()
}

/// Is this source waiting on a fetch the tick should start (its countdown aside)? Not Ready, a page
/// request pending, or a fetch the gate had no room for.
fn source_waiting(s: &Src) -> bool {
    (s.state != HubState::Ready || s.page.is_some() || s.deferred) && !s.fetching
}

/// Open a pump of the fan-out gate over `srcs`: the fetches out are the single-flight latches
/// held, and `wanting` picks the sources that want one now, in display order.
fn fanout_turn(fanout: &mut crate::stores::fanout::Fanout, srcs: &[Src],
    wanting: impl Fn(&Src) -> bool) -> crate::stores::fanout::FanoutTurn {
    use crate::stores::fanout::Standing;
    fanout.turn(srcs.iter().map(|s| {
        let standing = if s.fetching { Standing::Running } else if wanting(s) { Standing::Wanting } else { Standing::Idle };
        (s.sid.raw() as usize, standing)
    }))
}

/// [`kick_with`] behind the fan-out gate. A source that is out already is not asking; one the gate
/// has no room for is marked [`Src::deferred`] and kicked by a later tick.
fn kick_gated(turn: &mut crate::stores::fanout::FanoutTurn, gen: u32, adapter: &PmsAdapter, s: &mut Src,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> Option<crate::stores::EndpointRefresh> {
    if s.fetching {
        return None;
    }
    if !turn.admit(s.sid.raw() as usize) {
        s.deferred = true;
        return None;
    }
    s.deferred = false;
    kick_with(gen, adapter, s, launch)
}

/// The Retry control's kick: try every source again NOW, from the bottom of the ladder — a person
/// who asks for it should never be made to sit out a 30-second automatic wait. A no-op for any
/// source whose fetch is already in flight; a pending page request is re-sent by the same kick.
/// Behind the fan-out gate: the sources it has no room for are kicked by the following ticks.
fn retry_now_gated(turn: &mut crate::stores::fanout::FanoutTurn, gen: u32, adapter: &PmsAdapter, s: &mut Src,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> Option<crate::stores::EndpointRefresh> {
    s.retry_n = 0;
    s.retry_s = 0.0;
    kick_gated(turn, gen, adapter, s, launch)
}

/// Move the worker mailbox into one owned batch. No source or catalog state changes here.
///
/// Releases the claim ([`owed`]) for every landing it moves out, in the same call: dump mode's
/// `take_all_owed` reads the claim after each take. Saturating, because a test can queue a
/// landing straight into the mailbox without a spawn.
pub fn take_landings(adapter: &PmsAdapter) -> Vec<Landing> {
    let taken = std::mem::take(&mut *adapter.results.lock().unwrap_or_else(|e| e.into_inner()));
    let n = u32::try_from(taken.len()).unwrap_or(u32::MAX);
    if n != 0 {
        let _ = adapter.owed.try_update(Ordering::SeqCst, Ordering::SeqCst, |owed| Some(owed.saturating_sub(n)));
    }
    #[cfg(any(test, feature = "test-support"))]
    adapter.takes.fetch_add(1, Ordering::SeqCst);
    taken
}

/// The store's tick: counts each source down to its next automatic attempt. It never consumes the
/// worker mailbox. Arrivals are delivered separately by the dispatcher; a worker finishing during
/// its drain belongs to the next frame's ingest.
pub fn tick(state: &mut PmsState, adapter: &Arc<PmsAdapter>, dt: f32) -> crate::stores::EndpointRefreshSet {
    // Same test-only catalog guard as `request_refetch_hubs` — the catalog is `PmsState`, a
    // field of the per-`Bridge` `HubsStore`, not a crate-global; see `lib.rs::testlock` and D5.
    #[cfg(any(test, feature = "test-support"))]
    plx_base::testlock::assert_held("the pms hub catalog (tick)");
    step_landings(state, adapter, Some(dt), Vec::new)
}

/// Apply one addressed landing. An arrival may update the catalog behind another page, but must not
/// advance retry timers or start a new hubs fetch there. The visible Home alone owes the store's tick.
pub fn land(state: &mut PmsState, adapter: &Arc<PmsAdapter>, landing: &Landing) -> crate::stores::StoreOutcome {
    #[cfg(any(test, feature = "test-support"))]
    plx_base::testlock::assert_held("the pms hub catalog (land)");
    let before = state.catalog_gen;
    let endpoints = step_landings(state, adapter, None, || vec![landing.clone()]);
    crate::stores::StoreOutcome { changed: state.catalog_gen != before, endpoints }
}

/// `stores::hubs::HubsStore`'s one door onto every [`HubsCmd`](crate::stores::hubs::HubsCmd) (D3):
/// the match used to live in `stores/hubs.rs::run`, calling four `pub` mutators across the
/// module boundary. Relocating the match here is what lets those four go private.
pub fn run(state: &mut PmsState, adapter: &Arc<PmsAdapter>, cmd: crate::stores::hubs::HubsCmd) -> crate::stores::StoreOutcome {
    use crate::stores::hubs::HubsCmd;
    match cmd {
        paging @ (HubsCmd::Page { .. } | HubsCmd::CancelPage) => {
            let mut launch = |r| spawn_fetch(adapter, r);
            let before = state.catalog_gen;
            let endpoints = run_page_cmd(state, adapter, paging, &mut launch);
            crate::stores::StoreOutcome { changed: before != state.catalog_gen, endpoints }
        }
        HubsCmd::RefetchHubs => {
            let mut launch = |r| spawn_fetch(adapter, r);
            crate::stores::StoreOutcome {
                changed: true,
                endpoints: request_refetch_hubs(state, adapter, &mut launch),
            }
        }
        HubsCmd::Retry => {
            let mut launch = |request| spawn_fetch(adapter, request);
            controlled_work(state, adapter, Some(cmd), 0.0, &mut launch)
        },
        HubsCmd::ApplyView { at, edit } => crate::stores::StoreOutcome::changed(edit_item(state, &at, edit)),
        HubsCmd::Reset => {
            reset(state, adapter);
            crate::stores::StoreOutcome::changed(true)
        }
        HubsCmd::RefetchSourceQuiet { sid } => {
            let mut launch = |r| spawn_fetch(adapter, r);
            crate::stores::StoreOutcome {
                changed: false,
                endpoints: refetch_source_quiet(state, adapter, sid, &mut launch),
            }
        }
        HubsCmd::Publish { home_top_visible, focused_hub, press_live } => {
            let before = state.catalog_gen;
            publish_staged(state, home_top_visible, focused_hub, press_live);
            crate::stores::StoreOutcome::changed(state.catalog_gen != before)
        }
    }
}

pub fn controlled_work(state: &mut PmsState, adapter: &Arc<PmsAdapter>, cmd: Option<crate::stores::hubs::HubsCmd>, dt: f32,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::StoreOutcome {
    use crate::stores::hubs::HubsCmd;
    let before = state.catalog_gen;
    let command = cmd.as_ref().is_some_and(|cmd| !cmd.is_paging() && !cmd.is_background());
    let endpoints = match cmd {
        Some(paging) if paging.is_paging() => run_page_cmd(state, adapter, paging, launch),
        Some(HubsCmd::RefetchHubs) => request_refetch_hubs(state, adapter, launch),
        Some(HubsCmd::RefetchSourceQuiet { sid }) => refetch_source_quiet(state, adapter, sid, launch),
        Some(HubsCmd::Retry) => {
            let gen = state.hub_gen;
            let mut srcs = std::mem::take(&mut state.srcs);
            let mut endpoints = crate::stores::EndpointRefreshSet::default();
            let mut turn = fanout_turn(&mut state.fanout, &srcs, |_| true);
            for source in srcs.iter_mut() {
                if let Some(request) = retry_now_gated(&mut turn, gen, adapter, source, launch) { endpoints.insert(request); }
            }
            state.srcs = srcs;
            endpoints
        }
        Some(HubsCmd::Reset) => {
            reset(state, adapter);
            crate::stores::EndpointRefreshSet::default()
        }
        Some(other) => return run(state, adapter, other),
        None => step_landings_with(state, adapter, Some(dt), Vec::new, launch),
    };
    crate::stores::StoreOutcome { changed: command || before != state.catalog_gen, endpoints }
}

/// Apply one explicitly supplied batch through the live landing rules — land finished fetches,
/// then count each source down to its next automatic attempt. The supplier runs after roster
/// reconciliation. This is NOT an offline replay mode: retry scheduling and worker spawning remain live.
fn step_landings(state: &mut PmsState, adapter: &Arc<PmsAdapter>, dt: Option<f32>, take: impl FnOnce() -> Vec<Landing>) -> crate::stores::EndpointRefreshSet {
    let mut launch = |r| spawn_fetch(adapter, r);
    step_landings_with(state, adapter, dt, take, &mut launch)
}

fn step_landings_with(state: &mut PmsState, adapter: &PmsAdapter, dt: Option<f32>, take: impl FnOnce() -> Vec<Landing>,
    launch: &mut dyn FnMut(HubRequest) -> bool) -> crate::stores::EndpointRefreshSet {
    let mut endpoints = crate::stores::EndpointRefreshSet::default();
    sync_roster(state);
    let landed = take();
    let any_landed = !landed.is_empty();
    let cur = state.hub_gen;
    let mut srcs = std::mem::take(&mut state.srcs);
    let mut dirty = false;
    let mut refreshed = false;
    for l in landed {
        // A landing from before the last authoritative fetch describes a server (or an account) we
        // have since moved off, and one whose seq has been superseded describes an attempt this
        // source has already replaced. Either is dropped whole — neither committed nor blamed.
        let Some(s) = srcs.iter_mut().find(|s| s.sid == l.sid) else {
            continue; // its source left the roster while it was out
        };
        let lifecycle_matches = l.client.is_none_or(|client| {
            plx_plex::plex::client_for(l.sid)
                .is_some_and(|now| std::ptr::eq(now, client.resource) && now.token_gen() == l.token_gen)
        });
        if l.gen != cur || l.seq != s.seq || !lifecycle_matches {
            if l.gen == cur && l.seq == s.seq && !lifecycle_matches {
                s.staged = None;
                s.quiet = false;
                s.quiet_owed = false;
                s.fetching = false;
                s.abandoned.clear();
                s.page = None;
                s.state = HubState::Loading;
                s.retry_s = 0.0;
            } else if l.gen == cur {
                // a read the user withdrew has finished: its source is free to be asked again
                s.abandoned.retain(|seq| *seq != l.seq);
            }
            continue;
        }
        s.fetching = false;
        if std::mem::take(&mut s.quiet) {
            // a quiet read stages its answer and publishes nothing; a failure is not a failed source
            match l.build {
                Some(mut b) => {
                    replay_since_request(s, &mut b);
                    s.staged = Some(b);
                    s.quiet_fails = 0;
                    state.staged_gen = state.staged_gen.wrapping_add(1);
                }
                // no rediscovery: it is for the person's own reads; this one backs off and the
                // next ask (or the prompted retry) finds out
                None => quiet_failed(s),
            }
            continue;
        }
        match l.build {
            Some(mut b) => {
                replay_since_request(s, &mut b);
                if s.page.take().is_some() {
                    drop_staging(s); // the window moved under it
                    dirty |= land_lane(s, b);
                    s.retry_n = 0;
                    s.retry_s = 0.0;
                } else {
                    landed_ok(s, b);
                    dirty = true;
                    refreshed = true;
                }
            }
            None => { endpoints.insert(landed_fail(s)); }
        }
    }
    if state.deck_ask.as_ref().is_some_and(|ask| deck_ready(ask, &srcs)) {
        if let Some(ask) = state.deck_ask.take() { advance_deck(&mut srcs, ask.before); }
        dirty = true;
    }
    // Anything but Ready with nothing in flight is a state only a fetch can leave: Failed (with a
    // backoff owed) or a Loading whose worker landed stale and was dropped — the latter owes
    // nothing, so it re-kicks on the spot rather than wedging that source on a spinner forever.
    if let Some(dt) = dt {
        for s in srcs.iter_mut() { s.quiet_after = (s.quiet_after - dt).max(0.0); }
        let mut turn = fanout_turn(&mut state.fanout, &srcs, |s| source_waiting(s) && s.retry_s - dt <= 0.0);
        for s in srcs.iter_mut() {
            if source_waiting(s) && retry_due(s, dt) {
                if let Some(request) = kick_gated(&mut turn, cur, adapter, s, &mut *launch) { endpoints.insert(request); }
            }
        }
    }
    let build = dirty.then(|| {
        settle_deck(&mut srcs, refreshed);
        let t0 = std::time::Instant::now();
        let build = merge(&srcs);
        (build, t0.elapsed())
    });
    state.srcs = srcs;
    if any_landed {
        // A landing that COMMITS repaints from inside `commit`; this is the one that does not —
        // a failure rewrites no shelf but does change the status caption, under a Home screen that
        // may have gone idle with nothing else on it to move.
        plx_machine::idle::invalidate();
    }
    if let Some((build, took)) = build {
        let bytes = catalog_bytes(&build.0);
        let n = commit(state, build);
        // The harness (`tests/mock_fps.py`) reads the first two numbers; new fields go AFTER them.
        plx_base::eventlog::log(&format!(
            "hubs: landed — {n} items, {} shelves (merge {} us, catalog ~{} KB)",
            hub_count(state),
            took.as_micros(),
            bytes / 1024
        ));
    }
    if dt.is_some() { endpoints.merge(pump_owed_quiet(state, adapter, launch)); }
    endpoints
}

/// A source that has answered with `n` Continue Watching cards (test fixture). Only the SHAPE
/// is real — [`shelf_card`] would have dropped these rows for having no poster; what the tests
/// using it assert is the landing/merge bookkeeping, which never looks inside a row. A distinct
/// `rk` and backdrop per row, as a real catalog has.
#[cfg(any(test, feature = "test-support"))]
fn build_test(n: usize) -> SourceBuild {
    SourceBuild {
        cw: (0..n)
            .map(|i| CwItem {
                last_viewed_at: (n - i) as i64,
                m: Arc::new(PmsMovie {
                    rk: (i + 1).to_string(),
                    art: format!("/art/{}", i + 1),
                    ..PmsMovie::default()
                }),
                position: i,
            })
            .collect(),
        lane: Default::default(),
    }
}

/// Test hook: seats the deck on `build` alone, its cards at listing offsets `offset..`.
#[cfg(any(test, feature = "test-support"))]
fn place_test_window(build: &mut SourceBuild, offset: usize, more: bool) {
    for (i, card) in build.cw.iter_mut().enumerate() { card.position = offset + i; }
    let anchor = |card: Option<&CwItem>| card.map_or_else(deck::Anchor::default,
        |card| deck::Anchor { position: card.position, key: card.m.rk.clone() });
    let hi = offset + build.cw.len().min(MAX_SHELF_ITEMS);
    build.lane = deck::Lane { head: anchor(build.cw.first()), tail: anchor(build.cw.last()), rows: build.cw.clone(),
        lo: offset, hi, reach: hi, done: !more, placed: true, ..Default::default() };
}

/// Test hook: rewrites one source's cards, in the order the deck shows them, where its window stood.
#[cfg(any(test, feature = "test-support"))]
fn edit_test_cards(build: &mut SourceBuild, edit: impl FnOnce(&mut Vec<Arc<PmsMovie>>)) {
    let newest = build.cw.first().map(|card| card.last_viewed_at);
    let mut cards: Vec<_> = build.cw.iter().map(|card| Arc::clone(&card.m)).collect();
    edit(&mut cards);
    let newest = newest.unwrap_or(cards.len() as i64);
    build.cw = cards.into_iter().enumerate()
        .map(|(i, m)| CwItem { last_viewed_at: newest - i as i64, m, position: i }).collect();
    if build.lane.placed {
        let (offset, more) = (build.lane.lo, !build.lane.done);
        place_test_window(build, offset, more);
    }
}

/// Test hook: [`edit_test_cards`] on every source that has answered, republished.
#[cfg(any(test, feature = "test-support"))]
fn edit_every_test_deck(state: &mut PmsState, edit: impl Fn(&mut Vec<Arc<PmsMovie>>)) {
    for build in state.srcs.iter_mut().filter_map(|source| source.last.as_mut()) { edit_test_cards(build, &edit); }
    let build = merge(&state.srcs);
    commit(state, build);
}

/// Test hook: put the store in a known place — one source in `state`, having answered with `items`
/// rows. Home's read-out is a pure projection of that pair, and the states a host test
#[cfg(any(test, feature = "test-support"))]
pub fn seed_for_test(state: &mut PmsState, adapter: &Arc<PmsAdapter>, items: usize, hub_state: HubState) {
    plx_base::testlock::assert_held("the pms hub catalog (seed_for_test)");
    seed_source_for_test(state, adapter, ServerId::UNSET, items, hub_state);
}

/// Two-library Home fixture for the application-boundary watch-state regression.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_two_library_home_for_test(
    state: &mut PmsState,
    sid: ServerId,
    directory: crate::stores::browse::DirectoryView<'_>,
) {
    plx_base::testlock::assert_held("the two-library pms home fixture");
    let sections = directory.sections();
    assert!(
        sections.len() >= 2 && sections[..2].iter().all(|section| section.sid == Some(sid)),
        "the two-library Home fixture requires two sections on its server"
    );
    let card = |position: usize, rk: &str| CwItem {
        last_viewed_at: 2 - position as i64,
        m: Arc::new(PmsMovie {
            sid,
            sec: sections[position].key,
            rk: rk.into(),
            title: rk.into(),
            thumb: "/t.jpg".into(),
            art: "/a.jpg".into(),
            ..Default::default()
        }),
        position,
    };
    let mut source = Src::new(sid, String::new());
    source.state = HubState::Ready;
    source.last = Some(SourceBuild { cw: vec![card(0, "alpha"), card(1, "beta")], lane: Default::default() });
    let mut sources = vec![source];
    settle_deck(&mut sources, false);
    let build = merge(&sources);
    state.srcs = sources;
    remember_roster(state);
    state.seen_facts = facts_key();
    commit(state, build);
}

/// [`seed_for_test`] for a registered server. Full Bridge fixtures use this instead of installing an
/// `UNSET` source that roster reconciliation must drop.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_source_for_test(state: &mut PmsState, adapter: &Arc<PmsAdapter>, sid: ServerId, items: usize, hub_state: HubState) {
    plx_base::testlock::assert_held("the pms hub catalog (seed_source_for_test)");
    reset(state, adapter);
    let handle = plx_plex::plex::server_facts(sid)
        .map(|facts| facts.handle.clone())
        .unwrap_or_default();
    let mut s = Src::new(sid, handle);
    s.ledger = state.ledger.clone();
    s.state = hub_state;
    if items > 0 {
        let mut build = build_test(items);
        for card in &mut build.cw { Arc::make_mut(&mut card.m).sid = sid; }
        s.last = Some(build);
    }
    let srcs = vec![s];
    let build = merge(&srcs);
    state.srcs = srcs;
    // Leave `sync_roster` believing the roster is up to date, which preserves the synthetic source.
    // BOTH halves of the fingerprint matter, or the facts epoch alone reads as a change and
    // rebuilds anyway.
    remember_roster(state);
    state.seen_facts = facts_key();
    commit(state, build);
}

/// Drop everything and re-arm the fetch — the identity-change twin of `BrowseCmd::Reset`, called
/// from the same identity boundary. Now that a failed fetch KEEPS the previous build,
/// a profile switch whose fetch fails would otherwise leave the previous user's shelves on screen;
/// this is the one place that must still wipe them.
///
fn reset(state: &mut PmsState, adapter: &Arc<PmsAdapter>) {
    // Same test-only catalog guard as `request_refetch_hubs` — the catalog is `PmsState`, a
    // field of the per-`Bridge` `HubsStore`, not a crate-global; see `lib.rs::testlock` and D5.
    #[cfg(any(test, feature = "test-support"))]
    plx_base::testlock::assert_held("the pms hub catalog (reset)");
    let _ = adapter; // every HubsStore command path rotates before applying `HubsCmd::Reset`
    state.hub_gen = state.hub_gen.wrapping_add(1); // a worker still running belongs to the old identity
    state.srcs = Vec::new();
    state.deck_ask = None;
    forget_roster(state);
    state.seen_facts = u32::MAX;
    commit(state, (Vec::new(), Vec::new()));
}
// ---------------------------------------------------------------------------------------
#[cfg(any(test, feature = "test-support"))]
pub fn queue_test_landing(state: &PmsState, adapter: &PmsAdapter, items: Option<usize>) -> u32 {
    plx_base::testlock::assert_held("the pms hub catalog (queue_test_landing)");
    let source = &state.srcs[0];
    let seq = source.seq;
    let landing = Landing {
        gen: state.hub_gen, seq, sid: source.sid,
        client: None, token_gen: 0, build: items.map(build_test),
    };
    adapter.results.lock().unwrap_or_else(|e| e.into_inner()).push(landing);
    seq
}

#[cfg(any(test, feature = "test-support"))]
pub fn reverse_test_shelves(state: &mut PmsState) {
    plx_base::testlock::assert_held("the pms hub catalog (reverse_test_shelves)");
    edit_every_test_deck(state, |cards| cards.reverse());
}

/// Test hook: the last card moves to the row's head, so each other card sits one place later
/// (an item landing above the focus, or a reorder that moves a card by one place).
#[cfg(any(test, feature = "test-support"))]
pub fn rotate_test_shelves_right(state: &mut PmsState) {
    plx_base::testlock::assert_held("the pms hub catalog (rotate_test_shelves_right)");
    edit_every_test_deck(state, |cards| cards.rotate_right(1));
}

/// Test hook: a Continue Watching window of `items` cards at listing offset `offset`.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_deck_page_for_test(state: &mut PmsState, adapter: &Arc<PmsAdapter>, offset: usize, items: usize, more: bool) {
    seed_for_test(state, adapter, items, HubState::Ready);
    let build = state.srcs[0].last.as_mut().unwrap();
    for (i, card) in build.cw.iter_mut().enumerate() { Arc::make_mut(&mut card.m).rk = (offset + i + 1).to_string(); }
    place_test_window(build, offset, more);
    let build = merge(&state.srcs);
    commit(state, build);
}

/// Give every card its own `UltraBlurColors` envelope (`blur_of(index)`), so a test can tell WHICH
/// card a colour-keyed ground was keyed to. Call after a `seed_*_for_test`.
#[cfg(any(test, feature = "test-support"))]
pub fn blur_first_shelf_for_test(state: &mut PmsState, blur_of: impl Fn(usize) -> [[f32; 3]; 4]) {
    edit_first_shelf_for_test(state, |cards| {
        for (i, item) in cards.iter_mut().enumerate() {
            let m = Arc::make_mut(item);
            m.blur = blur_of(i);
            m.has_blur = true;
        }
    });
}

/// Rewrite the first source's cards with `edit` and publish the result the way a REFRESHED landing
/// does (the post-playback refetch — a finished film leaving Continue Watching, the next episode
/// replacing the one that was watched). Call after a `seed_*_for_test`.
#[cfg(any(test, feature = "test-support"))]
pub fn edit_first_shelf_for_test(state: &mut PmsState, edit: impl FnOnce(&mut Vec<Arc<PmsMovie>>)) {
    edit_test_cards(state.srcs[0].last.as_mut().unwrap(), edit);
    let build = merge(&state.srcs);
    commit(state, build);
}

/// A Home whose only row is a Continue Watching deck of `items` cards with `more` behind them.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_continue_window_for_test(state: &mut PmsState, adapter: &Arc<PmsAdapter>, items: usize, more: bool) {
    let _ = adapter;
    let sid = ServerId::from_raw(0);
    let cw: Vec<CwItem> = (0..items).map(|i| CwItem {
        last_viewed_at: 10_000 - i as i64,
        m: Arc::new(PmsMovie { sid, rk: i.to_string(), title: i.to_string(), thumb: "/t".into(), art: "/a".into(),
            ..Default::default() }),
        position: i,
    }).collect();
    let mut source = Src::new(sid, String::new());
    source.state = HubState::Ready;
    let lane = deck::Lane::preview("0", &items.saturating_sub(1).to_string(), items, items + usize::from(more), !more);
    source.last = Some(SourceBuild { cw, lane });
    let mut srcs = vec![source];
    settle_deck(&mut srcs, false);
    let build = merge(&srcs);
    state.srcs = srcs;
    remember_roster(state);
    state.seen_facts = facts_key();
    commit(state, build);
}

#[cfg(any(test, feature = "test-support"))]
pub fn remove_test_item(state: &mut PmsState, rk: &str) {
    plx_base::testlock::assert_held("the pms hub catalog (remove_test_item)");
    edit_every_test_deck(state, |cards| cards.retain(|item| item.rk != rk));
}

/// Test hook: turn the card `rk` into a collection, which the item menu has nothing to offer
/// (`has_actions`) — the one Home card whose hold the app DECLINES.
#[cfg(any(test, feature = "test-support"))]
pub fn retag_test_item_as_collection(state: &mut PmsState, rk: &str) {
    edit_test_item(state, rk, &|item| item.kind = KIND_COLLECTION);
}

/// Test hook: rewrite the card `rk` in place (it may change its own rating key, kind, show
/// or server) and republish: the server answering a finished episode with the show's next one.
#[cfg(any(test, feature = "test-support"))]
pub fn edit_test_item(state: &mut PmsState, rk: &str, edit: &dyn Fn(&mut PmsMovie)) {
    plx_base::testlock::assert_held("the pms hub catalog (edit_test_item)");
    edit_every_test_deck(state, |cards| {
        for item in cards.iter_mut().filter(|item| item.rk == rk) { edit(Arc::make_mut(item)); }
    });
}

/// Test hook: the Home a real library has: `items` Continue Watching EPISODES, each of its own show
/// (`show<rk>`), as the source's preview with the deck PLACED (so Continue Watching is the deck row,
/// row 0). Settled and published.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_deck_home_for_test(state: &mut PmsState, adapter: &Arc<PmsAdapter>, items: usize) {
    plx_base::testlock::assert_held("the pms hub catalog (seed_deck_home_for_test)");
    seed_for_test(state, adapter, 0, HubState::Ready);
    let card = |rk: String| Arc::new(PmsMovie {
        art: format!("/art/{rk}"), thumb: format!("/t/{rk}"), title: rk.clone(), kind: 3,
        show_rk: format!("show{rk}"), rk, ..PmsMovie::default()
    });
    let mut source = Src::new(ServerId::UNSET, String::new());
    source.state = HubState::Ready;
    source.ledger = state.ledger.clone();
    source.last = Some(SourceBuild {
        cw: (1..=items).map(|i| CwItem { last_viewed_at: (1000 - i) as i64, m: card(i.to_string()), position: 0 }).collect(),
        lane: Default::default(),
    });
    let mut srcs = vec![source];
    settle_deck(&mut srcs, true);
    let build = merge(&srcs);
    state.srcs = srcs;
    commit(state, build);
}

/// Test hook: what a quiet read of the first source brought, without the read: its answer is its
/// last one with the card `rk` rewritten by `edit`, held in `staged` for
/// [`HubsCmd::Publish`](crate::stores::hubs::HubsCmd) to land. Publishes nothing.
#[cfg(any(test, feature = "test-support"))]
pub fn stage_test_item(state: &mut PmsState, rk: &str, edit: &dyn Fn(&mut PmsMovie)) {
    plx_base::testlock::assert_held("the pms hub catalog (stage_test_item)");
    let source = state.srcs.first_mut().expect("a seeded source");
    let mut staged = source.last.clone().expect("a source that has answered");
    staged.lane = Default::default(); // a fresh answer has not had the deck placed on it
    for card in staged.cw.iter_mut().filter(|card| card.m.rk == rk) { edit(Arc::make_mut(&mut card.m)); }
    source.staged = Some(staged);
    state.staged_gen = state.staged_gen.wrapping_add(1);
}

/// Test hook: move the card `rk` to the front of the row and republish: Continue Watching
/// is ordered by last viewed, so the next episode of a show just watched arrives in column 0.
#[cfg(any(test, feature = "test-support"))]
pub fn promote_test_item(state: &mut PmsState, rk: &str) {
    plx_base::testlock::assert_held("the pms hub catalog (promote_test_item)");
    edit_every_test_deck(state, |cards| {
        if let Some(at) = cards.iter().position(|item| item.rk == rk) { cards[..=at].rotate_right(1); }
    });
}

/// Test hook: the server offset every source's window now starts at (a window that slid under the
/// cards it held), republished.
#[cfg(any(test, feature = "test-support"))]
pub fn slide_test_window(state: &mut PmsState, offset: usize) {
    plx_base::testlock::assert_held("the pms hub catalog (slide_test_window)");
    for build in state.srcs.iter_mut().filter_map(|source| source.last.as_mut()) {
        let more = build.lane.placed && !build.lane.done;
        place_test_window(build, offset, more);
    }
    let build = merge(&state.srcs);
    commit(state, build);
}

#[cfg(test)]
#[path = "pms_test_support.rs"]
mod test_support;

#[cfg(test)]
#[path = "pms_catalog_commit_tests.rs"]
mod catalog_commit_tests;

#[cfg(test)]
#[path = "pms_fetch_retry_tests.rs"]
mod fetch_retry_tests;

#[cfg(test)]
#[path = "pms_local_edit_tests.rs"]
mod local_edit_tests;

#[cfg(test)]
#[path = "pms_multi_source_merge_tests.rs"]
mod multi_source_merge_tests;

#[cfg(test)]
#[path = "pms_recent_paging_tests.rs"]
mod recent_paging_tests;

#[cfg(test)]
#[path = "pms_owed_tests.rs"]
mod owed_tests;

#[cfg(test)]
#[path = "pms_staged_tests.rs"]
mod staged_tests;

#[cfg(test)]
#[path = "pms_held_keys_tests.rs"]
mod held_keys_tests;

/// The library's tile abstraction (restructure spec §10) over a catalog row: the one place a
/// `PmsMovie` becomes a `Tile`, so a widget that draws a tile asks the trait and never this type.
impl plx_base::tile::Tile for PmsMovie {
    fn title(&self) -> &str {
        &self.title
    }
    fn poster(&self) -> Option<(u16, &str)> {
        (!self.thumb.is_empty()).then_some((self.sid.raw(), self.thumb.as_str()))
    }
    fn progress(&self) -> Option<f32> {
        self.resume_frac()
    }
    fn watched(&self) -> bool {
        self.watched
    }
    fn unwatched(&self) -> bool {
        self.unwatched
    }
}

#[cfg(test)]
#[path = "pms_hub_row_paging_tests.rs"]
mod hub_row_paging_tests;

#[cfg(test)]
#[path = "pms_deck_tests.rs"]
mod deck_tests;

#[cfg(test)]
mod caption_fact_tests {
    use super::*;

    fn row(json: &str) -> PmsMovie {
        let it: plx_plex::plex::Metadata = serde_json::from_str(json).expect("fixture parses");
        parse_item(&it, ServerId::UNSET)
    }

    #[test]
    fn a_movie_carries_genre_resolution_hdr_score_and_added_at() {
        let m = row(r#"{"type":"movie","title":"M","ratingKey":"1","audienceRating":7.8,"addedAt":1700000000,
            "Genre":[{"tag":"Drama"},{"tag":"Crime"}],
            "Media":[{"videoResolution":"4k","Part":[{"Stream":[
                {"streamType":1,"colorTrc":"smpte2084"},{"streamType":2}]}]}]}"#);
        assert_eq!(m.genre.as_deref(), Some("Drama"), "the FIRST genre");
        assert_eq!(m.video_resolution.as_deref(), Some("4k"));
        assert!(m.hdr);
        assert_eq!(m.audience_rating, Some(7.8));
        assert_eq!(m.added_at, Some(1_700_000_000));
        assert!(!m.smart && m.leaf_count.is_none() && m.child_count == 0);
    }

    #[test]
    fn an_sdr_movie_is_not_hdr_and_unknown_stays_unknown() {
        let m = row(r#"{"type":"movie","title":"M","Media":[{"videoResolution":"1080",
            "Part":[{"Stream":[{"streamType":1,"colorTrc":"bt709"}]}]}]}"#);
        assert!(!m.hdr);
        assert_eq!((m.genre, m.audience_rating, m.added_at, m.subtype), (None, None, None, None));
    }

    #[test]
    fn dolby_vision_without_a_transfer_characteristic_is_hdr() {
        let m = row(r#"{"type":"movie","title":"M","Media":[{"Part":[{"Stream":[
            {"streamType":1,"DOVIPresent":true}]}]}]}"#);
        assert!(m.hdr);
    }

    #[test]
    fn a_show_carries_its_season_and_episode_counts() {
        let m = row(r#"{"type":"show","title":"S","childCount":3,"leafCount":30,"viewedLeafCount":12}"#);
        assert_eq!((m.child_count, m.leaf_count, m.viewed_leaf_count), (3, Some(30), Some(12)));
    }

    #[test]
    fn a_season_has_no_member_count() {
        let m = row(r#"{"type":"season","title":"S1","childCount":9,"leafCount":9}"#);
        assert_eq!(m.child_count, 0);
    }

    #[test]
    fn a_smart_collection_is_told_from_a_normal_one() {
        let smart = row(r#"{"type":"collection","title":"C","subtype":"movie","smart":"1","childCount":14}"#);
        assert!(smart.smart);
        assert_eq!((smart.child_count, smart.subtype.as_deref()), (14, Some("movie")));
        let smart_bool = row(r#"{"type":"collection","title":"C","smart":true}"#);
        assert!(smart_bool.smart);
        let normal = row(r#"{"type":"collection","title":"C","subtype":"movie","smart":"0","childCount":5}"#);
        assert!(!normal.smart && normal.child_count == 5);
        let absent = row(r#"{"type":"collection","title":"C"}"#);
        assert!(!absent.smart);
    }
}
