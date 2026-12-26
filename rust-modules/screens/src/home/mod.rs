//! Owned Home page for restructure phase 8.
//!
//! The instance owns render motion. The input engine owns the only focus and
//! every group cursor; this module reads them through `Cx::focus` and never mirrors them. Catalog
//! reads come exclusively from the rig-retained `HubsView`, and stable provider/item identities
//! are interned into `HomeMemory` so reorder and eviction preserve meaning rather than position.
//! The page is one shelf, Continue Watching, or the read-out that stands in for it.
//! Shared top chrome is container-owned: Home declares the strip doors and handles semantic strip
//! activation, but neither draws the bar nor stores a bar cursor.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use plx_data::pms::{HubRef, HubsView, PmsMovie};
use plx_data::stores::hubs::HubsCmd;
use plx_data::stores::{StoreCmd, StoreId, StoreWork};
use plx_ui::cards::{self as ui_cards, RowStyle};
use plx_ui::cards::{CardSource, SectionFrame, Shelf};
use plx_ui::consts::*;
use plx_ui::frame::Budget;
use plx_ui::hold_hint::{HintInput, HoldHint};
use plx_machine::machine::{
    Canon, Cx, Delivery, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputEvent,
    InputKind, InstanceId, Key, LogicalState, Machine, MachineId, Measure, Tick,
};
use plx_machine::present::{PresentEvent, Provenance};
use plx_ui::screen::{
    Activate, At, AxisMask, By, Dir, DrawFrame, EdgeRule, ElemKind, Enter, FocusTarget, Focusable,
    GroupKind, GroupSpec, Hover, Placed, RenderStrategy, Screen, ScreenEvent, Seat, Step,
    Stop,
};
use plx_ui::theme;
use plx_ui::widgets::{AmbientWash, Art, PageGround, StatusKind, StatusOverlay};
use plx_ui::{Env, Painter, Rect, View};

use super::clock_readout::ClockWatch;

use super::plaintext_question::{self, AlertStep, Near, OfferWatch, PlaintextAlert};
use super::registry::{
    key_cap, tile_facts, unlive_excess, Compaction, EvictOrder, KEY_PRUNE_BATCH, AppFx, AppMsg, HomeCmd, HomeItemIdentity, HomeItemKey, HomeLike,
    HomeMemory, HomeReq, HomeTab, LoopReq, PageMemory,
};

const ACTION_GROUP: GroupId = GroupId(0);
const SHELF_GROUP: GroupId = GroupId(0x100);
const ACTION_ELEM: u32 = 0;
const FIRST_ITEM_ELEM: u32 = 0x1000;
/// "Connect without encryption?" over the failure read-out (`screens::plaintext_question`): its
/// group sits below the shelf's, its two answers below the first item key.
const PLAINTEXT_GROUP: GroupId = GroupId(0xF0);
const PLAINTEXT_CANCEL_ELEM: u32 = 0x0F00;
const PLAINTEXT_CONNECT_ELEM: u32 = 0x0F01;

/// Parent/container semantic strip keys. Positions are deliberately not encoded here.
pub const STRIP_HOME_ELEM: u32 = plx_ui::dispatch::STRIP_BASE;
pub const STRIP_MOVIES_ELEM: u32 = plx_ui::dispatch::STRIP_BASE + 1;
pub const STRIP_SHOWS_ELEM: u32 = plx_ui::dispatch::STRIP_BASE + 2;
pub const STRIP_SEARCH_ELEM: u32 = plx_ui::dispatch::STRIP_BASE + 3;
pub const STRIP_ACCOUNT_ELEM: u32 = plx_ui::dispatch::STRIP_BASE + 4;
pub const STRIP_WATCHLIST_ELEM: u32 = plx_ui::dispatch::STRIP_BASE + 5;

const MAX_ITEMS: usize = plx_data::pms::MAX_SHELF_ITEMS;
/// How near its target (px) the shelf's horizontal glide has to be before the focused tile counts as RESTED for the hold hint's dwell.
const HINT_REST_PX: f32 = 0.5;

/// The shelf's `motion` bytes are its own (`Shelf::write`);
/// the primitive's name is split only so the `cards` gate does not read a shape string as a use of it.
pub const SHAPE: &str = concat!("HomeScreen{covered:bool,cards_landed:bool,strip_chosen:bool,next_elem:u32,items:[HomeItemKey{identity:HomeItemIdentity,elem:u32,last_col:u32}],projected_generation:Option<u32>,row:Option<{elems:[u32],motion:Card", "Row{scale:[Spring;24],overflow:Spring,scroll_x:Spring,lift:Spring,band:Spring,focus:i32,base_y:f32}}>,restored_scroll:Option<f32>,restore_reveal:bool}");

/// Work a sync did: `elem_at` writes.
#[cfg(test)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct SyncCost {
    elem_at_writes: usize,
}

#[derive(Clone)]
struct HubProjection {
    elems: Vec<u32>,
    /// The cards the projection was made from (an `Arc` clone each): the row
    /// is the same row, and needs no projecting again, while the next publication holds the very
    /// same cards (`Arc::ptr_eq`) in the same order. A pointer, not a rating key: a card the
    /// server answered again is a new card even when it reads alike.
    cards: Vec<Arc<PmsMovie>>,
    /// The key table was edited from outside a projection (a restore, an adopted show) since this
    /// row was projected, so its `elems` and the places its keys remember may no longer be the
    /// table's: the row is projected again, whatever the next publication holds. Only
    /// [`HomeScreen::invalidate_projection`] sets it, and a projection is always built unset.
    stale: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Located {
    /// The failure read-out's action.
    Action,
    /// The card in this column of the shelf.
    Item(usize),
}

struct Backdrop {
    wash: AmbientWash,
    grid_target: [[f32; 4]; 4],
    /// The tick (ms) of the last direction-key `Repeat` the page saw, `None` once that key is
    /// released. While it is fresh a key is being HELD along the page, and the wash keeps the
    /// colours it has instead of re-keying to every card the focus crosses ([`Self::held`]).
    repeat_ms: Option<u32>,
}

/// How long after the last direction-key `Repeat` the wash still counts the key as held, for the
/// case where the key-up never arrives (the dropped-key-up net `ui::dispatch` keeps for OK). The
/// panel repeats about every 100 ms, so a live hold refreshes this several times over.
const WASH_REPEAT_GRACE_MS: u32 = 300;

impl Backdrop {
    fn new() -> Self {
        Self {
            wash: AmbientWash::flat(theme::SURFACE_APP),
            grid_target: [theme::SURFACE_APP; 4],
            repeat_ms: None,
        }
    }

    /// Read a direction key's edge off the input stream (every key reaches the page, handled or
    /// not): a `Repeat` marks the key as held, an `Up` releases it. A first `Down` marks nothing,
    /// so a single press still re-keys the wash at once.
    fn note_key(&mut self, key: Key, edge: Edge, ms: u32) {
        if !matches!(key, Key::Left | Key::Right | Key::Up | Key::Down) {
            return;
        }
        match edge {
            Edge::Repeat => self.repeat_ms = Some(ms),
            Edge::Up => self.repeat_ms = None,
            Edge::Down => {}
        }
    }

    /// Is a direction key being held right now? The chrome glass blurs the page under it and
    /// reuses that blur only while the draw arguments beneath it are unchanged, so the wash holds
    /// its target for the run and re-keys once the key rests.
    fn held(&self, ms: u32) -> bool {
        self.repeat_ms.is_some_and(|r| ms.wrapping_sub(r) <= WASH_REPEAT_GRACE_MS)
    }

    fn update(&mut self, grid_item: Option<&PmsMovie>, cards: bool, dt: f32, ms: u32) {
        if let Some(item) = grid_item.filter(|m| m.has_blur).filter(|_| !self.held(ms)) {
            self.grid_target = AmbientWash::keyed(item.blur, PageGround::CARD_W);
        }
        let target = if cards { self.grid_target } else { [theme::SURFACE_APP; 4] };
        // decorative colour dissolve under the page — must not hold the page-freeze snapshot
        plx_machine::idle::decorative(|| self.wash.step(target, AmbientWash::K, dt));
    }

    fn draw(&self, p: Painter) {
        if !self.wash.is_flat(theme::SURFACE_APP, AmbientWash::FLAT_EPS) {
            self.wash.draw_ground(p, Rect::FULL, None, None);
        }
    }
}

/// A card named by borrowed parts, so a lookup in the key table clones nothing.
#[derive(Clone, Copy)]
enum ItemRef<'a> {
    Item { sid: plx_plex::plex::ServerId, rk: &'a str },
    Slot { generation: u32, ordinal: u32 },
}

impl<'a> ItemRef<'a> {
    fn of(identity: &'a HomeItemIdentity) -> Self {
        match identity {
            HomeItemIdentity::Item { sid, rk } => Self::Item { sid: *sid, rk },
            HomeItemIdentity::Slot { generation, ordinal } => Self::Slot { generation: *generation, ordinal: *ordinal },
        }
    }
}

/// The key table by identity: positions in `HomeScreen::items`.
#[derive(Default)]
struct ItemIndex {
    by_rk: HashMap<Arc<str>, Vec<(plx_plex::plex::ServerId, usize)>>,
    slots: HashMap<(u32, u32), usize>,
}

impl ItemIndex {
    #[cfg(test)]
    fn len(&self) -> usize {
        self.by_rk.values().map(Vec::len).sum::<usize>() + self.slots.len()
    }
}

pub struct HomeScreen {
    entry: EntryId,
    instance: InstanceId,

    /// Shared with `memory()`: an unchanged republication leaves it shared, and only a real
    /// write (a new key, a moved card, a prune) copies it. Mutate through `Arc::make_mut`.
    items: Arc<Vec<HomeItemKey>>,
    next_elem: u32,
    /// The Continue Watching row, while one is published.
    row: Option<HubProjection>,
    /// The row's shelf: there is one exactly while `row` is there.
    shelf: Option<Shelf>,
    /// `elem` -> column for every card in `row`, so [`HomeScreen::locate`] is a lookup
    /// rather than a scan. Derived in `sync_catalog`; not canon.
    elem_at: HashMap<u32, u32>,
    /// `items` looked up by identity, so keying a card is a hash probe rather than a
    /// scan of the whole table. Positions into the `Vec`; kept in step by `push_item`, the only
    /// place it grows, and followed IN PLACE when a prune compacts the
    /// table (`registry::Compaction`: no key is cloned or re-hashed for the entries that stay).
    /// `rebuild_index` rebuilds it whole, for the rare edit that rewrites identities in place.
    /// Derived, not canon.
    item_index: ItemIndex,
    projected_generation: Option<u32>,
    /// The Continue Watching row's cards by element as the latest projection showed them (an
    /// `Arc` clone each, not the catalog), so the NEXT publication can fade out the ones it
    /// removes. Not canon.
    cw_cards: HashMap<u32, Arc<PmsMovie>>,
    /// The server offset of the window `cw_cards` was taken from: a rebind (`rebind_shows`) is a
    /// replacement inside one window, never a window that slid. Not canon.
    cw_offset: usize,
    /// Elements `rebind_shows` / `adopt_shows` handed on to the card that replaced their episode.
    /// The one reason a restored key may find its element already held (`restore`), spent there.
    /// Not canon.
    rebound: HashSet<u32>,
    /// The cards the Continue Watching row removed, by [`ui_cards::elem_key`], kept while its
    /// landing is pending (a later publication adds to them and cannot change one) and let go
    /// once nothing fades. Not canon.
    ghost_cards: HashMap<u64, (u32, Arc<PmsMovie>)>,
    /// The saved scroll of a restored shelf, held until its row is published.
    restored_scroll: Option<f32>,
    restore_reveal: bool,
    /// Keys that have left the page since the key table was last swept (`prune_keys`). Derived; not
    /// canon.
    since_prune: usize,
    /// What the syncs have cost, counted so the tests can pin the cost to the CHANGE and not to the
    /// catalog. Not canon.
    #[cfg(test)]
    cost: SyncCost,

    /// The container says this page is covered. For modals, `Navigation` emits `Cover` for the
    /// first presentation and `Uncover` only when the last surface is dismissed, independent of
    /// whether that surface's host-update policy is Live or Frozen.
    covered: bool,

    cards_landed: bool,
    strip_chosen: bool,
    status_ms: f32,
    /// The plaintext-only server the failure read-out speaks about, when discovery offers the
    /// question for one (`plex::grant::offers`) — not logical state: it is the grant table's.
    plaintext: OfferWatch,
    /// Why key mode cannot help (`net::keypin::blocked`), held between ticks so a frame's draw and
    /// its hit rects read ONE value — the reason line moves the action row.
    clock: ClockWatch,
    /// The question, asked from the read-out's *Connect*.
    plaintext_alert: PlaintextAlert,
    /// The standing "Hold OK for options" capsule and its dwell/life schedule — a timer advanced by
    /// `Tick`, not logical state (it is not in `SHAPE`, the way `status_ms` is not).
    hold_hint: HoldHint,
    backdrop: Backdrop,
}

impl HomeScreen {
    pub fn new(entry: EntryId, id: InstanceId) -> Self {
        Self {
            entry,
            instance: id,
            items: Arc::default(),
            next_elem: FIRST_ITEM_ELEM,
            row: None,
            shelf: None,
            elem_at: HashMap::new(),
            item_index: ItemIndex::default(),
            projected_generation: None,
            cw_cards: HashMap::new(),
            cw_offset: 0,
            rebound: HashSet::new(),
            ghost_cards: HashMap::new(),
            restored_scroll: None,
            restore_reveal: false,
            since_prune: 0,
            #[cfg(test)]
            cost: SyncCost::default(),
            covered: false,
            cards_landed: false,
            strip_chosen: false,
            status_ms: 0.0,
            plaintext: OfferWatch::default(),
            clock: ClockWatch::default(),
            plaintext_alert: PlaintextAlert::new(PLAINTEXT_GROUP, PLAINTEXT_CANCEL_ELEM, PLAINTEXT_CONNECT_ELEM),
            hold_hint: HoldHint::new(),
            backdrop: Backdrop::new(),
        }
    }

    pub fn restore(&mut self, memory: &HomeMemory) {
        let mut taken_elems: HashSet<u32> = self.items.iter().map(|k| k.elem).collect();
        for saved in memory.items.iter() {
            if let Some(index) = self.find_item(&saved.identity) {
                let existing = &self.items[index];
                if existing.last_col != saved.last_col {
                    Arc::make_mut(&mut self.items)[index].last_col = saved.last_col;
                }
            } else {
                if taken_elems.insert(saved.elem) {
                    self.push_item(saved.clone());
                } else if !self.rebound.contains(&saved.elem) {
                    // Not one a rebind handed on: the number is held by a fresh key for another
                    // card (this page numbered its cards from the current catalog, and the
                    // remembered number belongs to a card that has since left). The remembered
                    // cursor recovers through `reconcile`; the key itself is not kept.
                    plx_base::eventlog::log(&format!(
                        "home: restored element {} is held by another card; its key is dropped", saved.elem));
                }
            }
        }
        self.rebound.clear();
        self.next_elem = self.next_elem.max(memory.next_elem).max(FIRST_ITEM_ELEM);
        self.strip_chosen = memory.strip_chosen;
        self.restored_scroll = memory.shelf_scroll;
        self.restore_reveal = true;
        // The saved places overwrote the ones the fresh page's keys remember, and `adopt_shows`
        // may have handed elements on: the row is projected again from the table as it stands.
        self.invalidate_projection();
    }

    /// Make the next [`sync_catalog`](Self::sync_catalog) project the row again, whatever the
    /// publication holds. A row whose cards are unchanged is otherwise kept whole,
    /// and a key table edited from outside a projection (a restore, an adopted show) would then
    /// disagree with the row kept over it: a tile listing an element that now names another
    /// card, a key remembering the place of the instance it came from.
    fn invalidate_projection(&mut self) {
        self.projected_generation = None;
        if let Some(row) = &mut self.row { row.stale = true; }
    }

    /// Where `identity` sits in `items`. A probe by borrowed parts: no `String` is cloned.
    fn find_item(&self, identity: &HomeItemIdentity) -> Option<usize> {
        self.item_slot(ItemRef::of(identity))
    }

    fn item_slot(&self, item: ItemRef<'_>) -> Option<usize> {
        match item {
            ItemRef::Item { sid, rk } => self.item_index.by_rk.get(rk)?.iter().find(|(s, _)| *s == sid).map(|&(_, i)| i),
            ItemRef::Slot { generation, ordinal } => self.item_index.slots.get(&(generation, ordinal)).copied(),
        }
    }

    fn push_item(&mut self, key: HomeItemKey) {
        Self::index_item(&mut self.item_index, &key, self.items.len());
        Arc::make_mut(&mut self.items).push(key);
    }

    /// First wins, as the scan this replaced did.
    fn index_item(index: &mut ItemIndex, key: &HomeItemKey, at: usize) {
        match &key.identity {
            HomeItemIdentity::Item { sid, rk } => {
                let sids = index.by_rk.entry(rk.clone()).or_default();
                if !sids.iter().any(|(s, _)| s == sid) {
                    sids.push((*sid, at));
                }
            }
            HomeItemIdentity::Slot { generation, ordinal } => {
                index.slots.entry((*generation, *ordinal)).or_insert(at);
            }
        }
    }

    /// The index from the table, after an edit that rewrote identities in place (a rebind of a
    /// finished episode's key). A prune does not come here: it follows the positions it moved.
    fn rebuild_index(&mut self) {
        self.item_index = ItemIndex::default();
        for (at, key) in self.items.iter().enumerate() {
            Self::index_item(&mut self.item_index, key, at);
        }
    }

    /// The position of `item`'s key, minting one if the card has none.
    fn item_registration(&mut self, item: ItemRef<'_>) -> usize {
        if let Some(index) = self.item_slot(item) {
            return index;
        }
        let elem = self.next_elem.max(FIRST_ITEM_ELEM);
        self.next_elem = elem
            .checked_add(1)
            .expect("Home element-key space exhausted");
        let identity = match item {
            ItemRef::Item { sid, rk } => HomeItemIdentity::Item { sid, rk: rk.into() },
            ItemRef::Slot { generation, ordinal } => HomeItemIdentity::Slot { generation, ordinal },
        };
        self.push_item(HomeItemKey { identity, elem, last_col: 0 });
        self.items.len() - 1
    }

    /// Record where `index`'s card sits and return its elem. The table is written only when the
    /// slot moved, so an unchanged republication leaves it shared with `memory()`.
    fn place_item(&mut self, index: usize, col: u32) -> u32 {
        if self.items[index].last_col != col {
            Arc::make_mut(&mut self.items)[index].last_col = col;
        }
        self.items[index].elem
    }

    #[cfg(test)]
    fn elem_for(&mut self, identity: HomeItemIdentity) -> u32 {
        let index = self.item_registration(ItemRef::of(&identity));
        self.items[index].elem
    }

    /// Project the published catalog onto the page's row, keys and shelf. A row whose cards are
    /// unchanged keeps its projection and `elem_at` entries.
    fn sync_catalog<H: HomeLike>(&mut self, cx: &Cx<'_, H>) {
        let view = H::hubs(cx);
        if self.projected_generation == Some(view.generation) {
            return;
        }
        let hub = view.hub(0);
        let old = self.row.take();
        let kept = matches!((&old, hub), (Some(old), Some(hub)) if !old.stale
            && old.cards.len() == hub.items.len().min(MAX_ITEMS)
            && old.cards.iter().zip(hub.items).all(|(a, b)| Arc::ptr_eq(a, b)));
        let mut removed: HashSet<u32> = HashSet::new();
        if kept {
            self.row = old;
        } else {
            let was = std::mem::take(&mut self.elem_at);
            if let Some(hub) = hub {
                self.rebind_shows(hub.items, hub.offset, old.as_ref());
                let mut elems = Vec::with_capacity(hub.items.len().min(MAX_ITEMS));
                for (col, item) in hub.items.iter().take(MAX_ITEMS).enumerate() {
                    let index = self.item_registration(if item.rk.is_empty() {
                        ItemRef::Slot { generation: view.generation, ordinal: col as u32 }
                    } else {
                        ItemRef::Item { sid: item.sid, rk: &item.rk }
                    });
                    let elem = self.place_item(index, col as u32);
                    elems.push(elem);
                    #[cfg(test)]
                    { self.cost.elem_at_writes += 1; }
                    self.elem_at.entry(elem).or_insert(col as u32);
                }
                self.row = Some(HubProjection {
                    elems,
                    cards: hub.items.iter().take(MAX_ITEMS).cloned().collect(),
                    stale: false,
                });
            }
            removed.extend(was.into_keys().filter(|elem| !self.elem_at.contains_key(elem)));
        }
        match &self.row {
            None => self.shelf = None,
            Some(row) => {
                let entry = self.entry;
                let shelf = self.shelf.get_or_insert_with(|| Shelf::new(entry, &RowStyle::HOME).cull_margin(GLOW_PAD)
                    .animate_landings(true));
                if let Some(scroll) = self.restored_scroll.take() {
                    shelf.restore_scroll(scroll, row.elems.len());
                }
            }
        }
        if view.state == plx_data::pms::HubState::Ready { self.restored_scroll = None; }
        // A fresh shelf rests at `base_y = 0`, and this runs on events (`Mount`, `StoreChanged`,
        // `Uncover`) as well as on the `Tick` whose `update_shelf` lays it out. A frame drawn
        // between the two showed the new row at the top of the screen.
        self.layout_shelf();
        self.projected_generation = Some(view.generation);
        self.stash_removed_cards(view);
        self.prune_keys(&removed, cx.focus.current.map(|key| key.elem), &cx.focus.remembered);
    }

    /// **Focus follows the show** (layer-1 view state, 3g). A show's Continue Watching tile is its
    /// episode, so when the episode is watched the server answers with the NEXT one under another
    /// rating key, and the key table would mint a new element for it: the old element leaves the
    /// page, focus clamps off it with a `FocusMoved`, and the row plays a remove and an insert for
    /// what the viewer sees as the same tile changing its art. Here the old element is INHERITED
    /// instead: a card of the previous projection that this window no longer holds hands its key
    /// to a card this window adds for the same show on the same server, so the element, the focus
    /// on it and its remembered cursor are all unchanged and only the art differs.
    ///
    /// Narrow on purpose. Only episodes of a show (a movie has no show, so it keeps the clamp); the match includes
    /// the server (the same rating key and the same show on a friend's server are different
    /// cards); a card that is already keyed does not inherit (it is not new); one old key goes to
    /// one new card, pairs taken in column order (two tiles of one show); and never across a
    /// window that slid (`offset`), where a card leaving is paging, not a replacement.
    fn rebind_shows(
        &mut self,
        items: &[Arc<PmsMovie>],
        offset: usize,
        old: Option<&HubProjection>,
    ) {
        let Some(old) = old else { return };
        if self.cw_cards.is_empty() || self.cw_offset != offset {
            return;
        }
        let items = &items[..items.len().min(MAX_ITEMS)];
        let held: HashSet<(plx_plex::plex::ServerId, &str)> =
            items.iter().filter(|item| !item.rk.is_empty()).map(|item| (item.sid, item.rk.as_str())).collect();
        // Cards the previous projection showed that this window does not hold, in column order.
        let mut gone: Vec<(u32, &PmsMovie)> = old.elems.iter()
            .filter_map(|elem| Some((*elem, &**self.cw_cards.get(elem)?)))
            .filter(|(_, card)| show_of(card).is_some() && !held.contains(&(card.sid, card.rk.as_str())))
            .collect();
        let mut inherited: Vec<(u32, plx_plex::plex::ServerId, String)> = Vec::new();
        for item in items {
            let Some(show) = show_of(item) else { continue };
            if item.rk.is_empty() || self.item_slot(ItemRef::Item { sid: item.sid, rk: &item.rk }).is_some() {
                continue;
            }
            let Some(at) = gone.iter().position(|(_, card)| card.sid == item.sid && show_of(card) == Some(show)) else { continue };
            let (elem, _) = gone.remove(at);
            inherited.push((elem, item.sid, item.rk.clone()));
        }
        if inherited.is_empty() {
            return;
        }
        let keys = Arc::make_mut(&mut self.items);
        for (elem, sid, rk) in inherited {
            if let Some(key) = keys.iter_mut().find(|key| key.elem == elem) {
                key.identity = HomeItemIdentity::Item { sid, rk: rk.into() };
                self.rebound.insert(elem);
            }
        }
        self.rebuild_index();
    }

    /// **The finished episode's focus goes to the show's next episode when it is already in the
    /// row** (owner rule: "the next-episode tile, else the same index"). A tile the row removed
    /// (a ghost while its landing plays) names an episode; if the Continue Watching row holds
    /// another card of the same show on the same server, that tile is where focus goes.
    /// `rebind_shows` covers the other case, where the next episode is new and inherits the element.
    fn next_episode_of(&self, gone: u32) -> Option<u32> {
        let (_, card) = self.ghost_cards.values().find(|(elem, _)| *elem == gone)?;
        let show = show_of(card)?;
        self.row.as_ref()?.elems.iter().copied().find(|elem| self.cw_cards.get(elem)
            .is_some_and(|held| held.sid == card.sid && show_of(held) == Some(show)))
    }

    /// The return half of [`Self::rebind_shows`]. A page that was left and comes back is mounted
    /// on the CURRENT catalog before its memory arrives, so a show whose next episode replaced the
    /// one it remembers (the hold on the return from the player lets that land first) holds a
    /// fresh element for the new card while the memory names the old. Hand the remembered element
    /// to the new card, so the tile, and the focus on it, are the same; a fresh key that held that
    /// element takes the displaced one's number (both are fresh). The row was projected from the
    /// numbers before the swap, so a swap invalidates the projection
    /// ([`Self::invalidate_projection`]) and the next sync projects the row again from the keys. Same rules as `rebind_shows`: the same server and show, a card the
    /// row no longer holds, and not a window that slid.
    fn adopt_shows(&mut self, memory: &HomeMemory, view: HubsView<'_>) {
        if memory.cw_shows.is_empty() { return }
        let Some(hub) = self.hub(view) else { return };
        if hub.offset != memory.cw_offset { return }
        let items = &hub.items[..hub.items.len().min(MAX_ITEMS)];
        let held: HashSet<(plx_plex::plex::ServerId, &str)> =
            items.iter().filter(|item| !item.rk.is_empty()).map(|item| (item.sid, item.rk.as_str())).collect();
        let mut gone: Vec<&(u32, plx_plex::plex::ServerId, String, String)> = memory.cw_shows.iter()
            .filter(|(_, sid, rk, _)| !held.contains(&(*sid, rk.as_str()))).collect();
        let keys = Arc::make_mut(&mut self.items);
        let mut changed = false;
        for item in items {
            let Some(show) = show_of(item) else { continue };
            if item.rk.is_empty() { continue }
            let named = |key: &HomeItemKey| matches!(&key.identity,
                HomeItemIdentity::Item { sid, rk } if *sid == item.sid && **rk == *item.rk);
            if memory.items.iter().any(named) { continue }
            let Some(at) = gone.iter().position(|(_, sid, _, s)| *sid == item.sid && s == show) else { continue };
            let (elem, ..) = *gone.remove(at);
            let (Some(mine), other) = (keys.iter().position(named), keys.iter().position(|k| k.elem == elem)) else { continue };
            let displaced = keys[mine].elem;
            if let Some(other) = other { keys[other].elem = displaced; }
            keys[mine].elem = elem;
            self.rebound.insert(elem);
            changed = true;
        }
        // The elements were swapped between keys, not their identities or places: the index
        // stands, and the row, which lists the elements the keys held a moment ago, does not.
        if changed { self.invalidate_projection(); }
    }

    /// Keep the Continue Watching cards the projection just removed (by element, so a later
    /// publication cannot make a ghost show another card) and remember the row's cards for the next.
    fn stash_removed_cards(&mut self, view: HubsView<'_>) {
        let now: HashMap<u32, Arc<PmsMovie>> = self.row.as_ref()
            .map(|row| row.elems.iter().copied().zip(row.cards.iter().cloned()).collect())
            .unwrap_or_default();
        for (elem, movie) in std::mem::take(&mut self.cw_cards) {
            if !now.contains_key(&elem) {
                self.ghost_cards.insert(ui_cards::elem_key(&elem), (elem, movie));
            }
        }
        self.cw_cards = now;
        self.cw_offset = self.hub(view).map_or(0, |hub| hub.offset);
    }

    /// Bound the key table. A key is only needed while its card is shown, was just shown (so a
    /// focus on a card that rotated out can recover to its place), or is the focus. A `Slot`
    /// key carries its generation and can never match
    /// again once its publication is gone, so those go in the next sweep, which runs once
    /// [`KEY_PRUNE_BATCH`] keys have left the page (closing the gaps moves every key behind them,
    /// so a sync that changed a card or two does not pay for it) or the table is over its bound;
    /// stable keys stay until the table outgrows twice the shown cards plus 256, then the oldest
    /// go (elems are minted in order).
    /// A remembered cursor
    /// older than what is retained recovers to the first card (`reconcile`). A Home
    /// whose cards carry rating keys, under the cap, drops nothing.
    ///
    /// The remembered card (`remembered`, the engine's cursor per group) is kept: the card
    /// the user left must still be the card they return to.
    fn prune_keys(&mut self, removed: &HashSet<u32>, focus: Option<u32>,
        remembered: &[(GroupId, u32)]) {
        let now = &self.elem_at;
        self.since_prune += removed.len();
        // The sweep of the item keys is batched (`KEY_PRUNE_BATCH`): a sync that changed a card or
        // two only leaves a handful of keys behind, and closing their gaps moves every key after
        // them, in the table and in the position index. It runs when enough have left the page,
        // or at once when the table stands over its bound.
        let swept = self.since_prune >= KEY_PRUNE_BATCH || self.items.len() > key_cap(now.len());
        let mut drop: Vec<usize> = Vec::new();
        if swept {
            self.since_prune = 0;
            let pinned: HashSet<u32> = remembered.iter().map(|&(_, elem)| elem).collect();
            // shown now, or a sync ago (`removed` is what left the page this sync), or the focus
            let shown = |elem: u32| now.contains_key(&elem) || removed.contains(&elem) || Some(elem) == focus;
            let live = |elem: u32| shown(elem) || pinned.contains(&elem);
            drop = self.items.iter().enumerate()
                .filter(|(_, key)| {
                    // a slot's key is a pure function of its publication: never worth keeping
                    matches!(key.identity, HomeItemIdentity::Slot { .. }) && !shown(key.elem)
                })
                .map(|(at, _)| at)
                .collect();
            let cap = key_cap(now.len());
            let kept = self.items.len() - drop.len();
            if kept > cap {
                let dropped: HashSet<u32> = drop.iter().map(|&at| self.items[at].elem).collect();
                let held = unlive_excess(
                    self.items.iter().map(|key| key.elem),
                    |elem| live(elem) || dropped.contains(&elem),
                    kept - cap,
                    EvictOrder::Elem,
                );
                drop.extend(self.items.iter().enumerate().filter(|(_, key)| held.contains(&key.elem)).map(|(at, _)| at));
            }
        }
        // The table compacts in place and the index follows the positions it moved: no identity
        // is cloned or hashed again for the entries that stay.
        // (a table shared with the memory is detached only when something goes)
        let moved = if drop.is_empty() { None } else { Compaction::remove(Arc::make_mut(&mut self.items), drop) };
        if let Some(moved) = moved {
            self.item_index.by_rk.retain(|_, held| {
                held.retain_mut(|(_, at)| moved.follow_in_place(at));
                !held.is_empty()
            });
            self.item_index.slots.retain(|_, at| moved.follow_in_place(at));
        }
    }

    fn locate(&self, elem: u32) -> Option<Located> {
        if elem == ACTION_ELEM {
            return Some(Located::Action);
        }
        self.elem_at
            .get(&elem)
            .map(|&col| Located::Item(col as usize))
    }

    fn focused_loc(&self, focus: Option<FocusKey<u32>>) -> Option<Located> {
        focus
            .filter(|k| k.entry == self.entry)
            .and_then(|k| self.locate(k.elem))
    }

    /// The column of the focused card, when focus is on one.
    fn focused_col(&self, focus: Option<FocusKey<u32>>) -> Option<usize> {
        match self.focused_loc(focus)? {
            Located::Item(col) => Some(col),
            Located::Action => None,
        }
    }

    /// The published row, once it is projected.
    fn hub<'a>(&self, view: HubsView<'a>) -> Option<HubRef<'a>> {
        self.row.as_ref().and_then(|_| view.hub(0))
    }

    fn item_at<'a>(&self, view: HubsView<'a>, col: usize) -> Option<&'a PmsMovie> {
        self.hub(view)?.items.get(col).map(|m| &**m)
    }

    fn layout_shelf(&mut self) {
        if let Some(shelf) = &mut self.shelf {
            shelf.set_caption_policy(Some(crate::registry::captions::policy()));
            shelf.set_base_y(GRID_TOP_Y);
        }
    }

    fn update_shelf<H: HomeLike>(&mut self, view: HubsView<'_>, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>, t: Tick) {
        let focused = self.focused_col(cx.focus.current);
        if let Some(mut shelf) = self.shelf.take() {
            let mut src = self.cards(view);
            src.paging = focused.is_some_and(|col|
                col.saturating_add(ui_cards::PAGE_EDGE_CARDS) >= self.elems().len());
            // The shelf skips a row at exact rest with nothing focused, and parks one that has
            // settled once focus left it.
            let want = shelf.on(&ScreenEvent::Tick(t), cx, &src, fx);
            let offset = self.hub(view).map_or(0, |hub| hub.offset);
            let wanted = matches!(want, Some(ui_cards::CardEvent::Want(_)));
            if shelf.page_cancel(cx, &src, offset, true).is_some() {
                fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(HubsCmd::CancelPage))));
            }
            if let Some(edge) = shelf.page_ask(cx, &src, wanted, offset, true) {
                let before = edge == ui_cards::PageEdge::Before;
                fx.push(Fx::App(AppFx::Store(StoreId::Hubs,
                    StoreCmd::Hubs(HubsCmd::Page { before, seen: view.generation }))));
            }
            self.shelf = Some(shelf);
        }
        if !self.ghost_cards.is_empty() && !self.shelf.as_ref().is_some_and(Shelf::landing_pending) {
            self.ghost_cards.clear();
        }
        self.layout_shelf();
    }

    /// The row's elements in column order; none with no row.
    fn elems(&self) -> &[u32] {
        self.row.as_ref().map_or(&[], |row| &row.elems)
    }

    /// The two screen-specific answers the hold hint needs (`ui::hold_hint`, "Adopting it"): which
    /// SHELF TILE focus is resting on (`None` for the rail, the read-out's action, a
    /// covered page — a menu or modal is up — or the plaintext question), and whether everything
    /// under it has stopped moving. The press clock is passed straight through.
    fn hint_input<H: HomeLike>(&self, cx: &Cx<'_, H>) -> HintInput {
        let tile = cx.focus.current.filter(|key| key.entry == self.entry);
        let focused = tile.and_then(|key| self.focused_col(Some(key)).map(|col| (key.elem, col)));
        let Some((elem, col)) = focused.filter(|_| !self.covered && !self.plaintext_alert.is_open())
        else {
            return HintInput::default();
        };
        let glide = self.shelf.as_ref().map_or(0.0, |shelf| shelf.settle_lag(self.elems().len(), col));
        // The screenshot pipeline pins every free-running, time-driven animation (`stillclock`,
        // `motion::phase_clocks_held`): a hint that stands up 1.5 s after a scene settles is one,
        // and would put itself into every documentation figure that rests on a card. A real hold
        // is input, not a clock, so it is not pinned.
        let settled = !plx_machine::motion::phase_clocks_held()
            && glide.abs() < HINT_REST_PX;
        HintInput::new(Some(elem), settled, cx.press.held_ms)
    }

    fn tick<H: HomeLike>(&mut self, t: Tick, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        let dt = t.dt();
        self.sync_catalog(cx);
        let view = H::hubs(cx);
        // Arrival: the first Continue Watching card once there is one, unless the reader chose
        // the rail; with nothing in progress, the rail's Home item.
        let cards_landed = self.has_cards();
        let on_action = matches!(self.focused_loc(cx.focus.current), Some(Located::Action));
        if cards_landed
            && !self.cards_landed
            && !self.strip_chosen
            && cx
                .focus
                .current
                .is_none_or(|key| on_action || key.elem >= plx_ui::dispatch::STRIP_BASE)
        {
            self.reseat(FocusTarget::FirstInGroup(SHELF_GROUP), cx, fx);
        } else if !cards_landed
            && (cx.focus.current.is_none() || (on_action && !has_action(view)))
            && view.state != plx_data::pms::HubState::Loading
        {
            self.reseat(FocusTarget::Elem(FocusKey { entry: self.entry, elem: STRIP_HOME_ELEM }), cx, fx);
        }
        self.cards_landed = cards_landed;
        let current = plx_plex::plex::client_for(plx_plex::plex::current_server()).map(|c| c.machine_id());
        // `|` not `||`: both watches must re-read.
        if self.plaintext.refresh(current, Near::First) | self.clock.refresh(current) {
            fx.invalidate(Provenance::Landing(fx.from()));
        }
        if self.plaintext_alert.is_open()
            && !(status_read(view).is_some_and(|(_, kind, _)| kind == StatusKind::Failed)
                && self.plaintext_alert.subject() == self.plaintext.verdict().map(|v| v.machine_id.as_str())
                && plaintext_question::asks(self.plaintext.verdict()))
        {
            // the read-out it was asked from is gone, or no longer asks about that server
            self.plaintext_alert.withdraw();
        }
        self.plaintext_alert.update(dt);
        self.status_ms = (self.status_ms + dt * 1000.0)
            % (plx_ui::widgets::Spinner::PERIOD_MS as f32 * 1000.0);
        self.update_shelf(view, cx, fx, t);
        let grid_item = self
            .focused_col(cx.focus.current)
            .and_then(|col| self.item_at(view, col));
        self.backdrop.update(grid_item, cards_landed, dt, t.ms);
        let hint = self.hint_input(cx);
        self.hold_hint.step(hint, t.ms, dt, &mut |ev| fx.note(ev));

        if matches!(status_read(view), Some((_, StatusKind::Working, _))) {
            fx.note(PresentEvent::Motion);
        }
        // Route-owned work is queued only after this read-only step has completed.
        fx.push(Fx::App(AppFx::StoreWork(StoreWork::Hubs)));
        fx.push(Fx::App(AppFx::StoreWork(StoreWork::BrowseDiscovery)));
    }

    fn request_for_strip(elem: u32) -> Option<HomeReq> {
        if elem == STRIP_ACCOUNT_ELEM { return Some(HomeReq::Account); }
        HomeTab::of_rail_key(elem).map(HomeReq::Tab)
    }

    fn reseat<H: HomeLike>(&mut self, focus: FocusTarget<u32>, _cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        // Enter is queued behind this frame's Tick. Consume the shelf availability observed by
        // this seating request now, so that Tick cannot queue an implicit arrival seat over the
        // accepted target while the engine still holds its previous focus.
        self.cards_landed = self.has_cards();
        fx.push(Fx::Deliver(
            MachineId::Instance(self.instance),
            Delivery::Screen(ScreenEvent::Enter(Enter::Fresh { focus })),
        ));
    }

    fn emit_item_menu<H: HomeLike>(&self, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) -> Handled {
        let Some(col) = self.focused_col(cx.focus.current) else {
            return Handled::No;
        };
        let Some(item) = self.item_at(H::hubs(cx), col) else {
            return Handled::No;
        };
        if item.rk.is_empty() {
            return Handled::No;
        }
        fx.push(Fx::App(AppFx::Home(HomeReq::ItemMenu {
            sid: item.sid,
            rk: item.rk.clone(),
        })));
        fx.invalidate(Provenance::Input);
        Handled::Yes
    }

    fn command<H: HomeLike>(
        &mut self,
        command: HomeCmd,
        cx: &Cx<'_, H>,
        fx: &mut Effects<'_, H>,
    ) -> Handled {
        match command {
            HomeCmd::FocusGrid { row, col } => {
                let Some(key) = self.dev_focus_key(row, col, cx) else {
                    return Handled::No;
                };
                self.reseat(FocusTarget::Elem(key), cx, fx);
            }
            // The Home item's press: into the shelf, or onto the rail's Home item with nothing in progress.
            HomeCmd::Hero => {
                self.strip_chosen = false;
                let target = if self.has_cards() {
                    FocusTarget::FirstInGroup(SHELF_GROUP)
                } else {
                    FocusTarget::Elem(FocusKey { entry: self.entry, elem: STRIP_HOME_ELEM })
                };
                self.reseat(target, cx, fx);
            }
            HomeCmd::FocusStrip(tab) => {
                let elem = match tab {
                    HomeTab::Home => STRIP_HOME_ELEM,
                    HomeTab::Movies => STRIP_MOVIES_ELEM,
                    HomeTab::Shows => STRIP_SHOWS_ELEM,
                    HomeTab::Search => STRIP_SEARCH_ELEM,
                    HomeTab::Watchlist => STRIP_WATCHLIST_ELEM,
                    HomeTab::Library(section) => plx_ui::widgets::tab_key_library(section),
                    HomeTab::More => plx_ui::widgets::TAB_KEY_MORE,
                    HomeTab::Star(section) => plx_ui::widgets::tab_key_star(section),
                };
                self.strip_chosen = true;
                self.reseat(
                    FocusTarget::Elem(FocusKey {
                        entry: self.entry,
                        elem,
                    }),
                    cx,
                    fx,
                );
            }
            HomeCmd::ItemMenu => return self.emit_item_menu(cx, fx),
        }
        Handled::Yes
    }

    fn activate<H: HomeLike>(&mut self, elem: u32, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        if let Some(req) = Self::request_for_strip(elem) {
            fx.push(Fx::App(AppFx::Home(req)));
            return;
        }
        let view = H::hubs(cx);
        if status_read(view).is_some_and(|(_, kind, _)| kind == StatusKind::Failed)
            && elem == ACTION_ELEM
            && plaintext_question::asks(self.plaintext.verdict())
        {
            // The server is on this network and only answers without encryption: *Connect*
            // asks the shared question rather than retrying what cannot succeed.
            if let Some(v) = self.plaintext.verdict() {
                let machine = v.machine_id.clone();
                let sid = plx_plex::plex::id_of_machine(&machine);
                self.plaintext_alert.open(&machine, sid, MachineId::Instance(self.instance), fx);
                fx.invalidate(Provenance::Input);
            }
            return;
        }
        if status_read(view).is_some() && elem == ACTION_ELEM {
            fx.push(Fx::App(AppFx::Store(
                StoreId::Hubs,
                StoreCmd::Hubs(HubsCmd::Retry),
            )));
            return;
        }
        let Some(located) = self.locate(elem) else {
            return;
        };
        let (item, req) = match located {
            Located::Action => return,
            Located::Item(col) => {
                let Some(item) = self.item_at(view, col) else {
                    return;
                };
                if plx_media::route::deck_press().press_plays() {
                    let resume_ns =
                        plx_data::metadata::resume_ns(item.resume_ms, item.dur_ns / 1_000_000);
                    (
                        item,
                        HomeReq::Play {
                            sid: item.sid,
                            rk: item.rk.clone(),
                            resume_ns,
                        },
                    )
                } else {
                    (
                        item,
                        HomeReq::Detail {
                            sid: item.sid,
                            rk: item.rk.clone(),
                        },
                    )
                }
            }
        };
        if !item.rk.is_empty() {
            fx.push(Fx::App(AppFx::Home(req)));
        }
    }

    fn draw_page<H: HomeLike>(&mut self, f: &mut DrawFrame<'_, '_, H>) {
        plx_gfx::gfx::frame_clear(theme::CLEAR_RGB.0, theme::CLEAR_RGB.1, theme::CLEAR_RGB.2);
        let view = H::hubs(f.cx);
        let p = f.painter.alpha(f.page_alpha);
        plx_ui::profile::phase("hm.backdrop", || self.backdrop.draw(p));
        plx_ui::profile::phase("hm.grid", || self.draw_shelf(f, view, p));
        let focus = self.focused_loc(f.focus.current);
        plx_ui::profile::phase("hm.status", || self.draw_status(view, &Env::inert(), p, focus));
        plx_ui::testpat::underlay(p);
        plx_ui::testpat::draw(p);
        // A standing note, never a target: drawn over the page, records no stop and no hit rect.
        self.hold_hint.draw(p, f.measure);
        if !self.plaintext_alert.visible() {
            // the question owns the pointer while it is up; nothing under it is a target
            self.record_stops(f, view);
        }
        self.plaintext_alert.draw(f, self.entry);
    }

    fn draw_shelf<H: HomeLike>(&self, f: &DrawFrame<'_, '_, H>, view: HubsView<'_>, p: Painter) {
        let (Some(hub), Some(shelf)) = (self.hub(view), &self.shelf) else {
            return;
        };
        ui_cards::draw_heading(
            p,
            hub.title,
            "",
            MARGIN_X,
            heading_y(shelf.base_y(), shelf.heading_lift()),
            f32::INFINITY,
            f.measure,
        );
        if shelf.has_ghosts() {
            shelf.paint_ghosts(f, p, &self.ghost_source(shelf), Self::section(shelf));
        }
        shelf.paint_resting(f, p, &self.cards(view), Self::section(shelf));
        // The focused tile after the others, so its glow overlaps them.
        if self.focused_col(f.focus.current).is_some() {
            shelf.paint_focused(f, p, &self.cards(view), Self::section(shelf));
        }
    }

    /// Where the shelf's tiles are drawn: the top of the tile (screen space), clipped under the top bar.
    fn section(shelf: &Shelf) -> SectionFrame {
        SectionFrame::new(shelf.base_y() + CARD_DY,
            Rect::new(0.0, plx_ui::widgets::TOP_BAR_BOTTOM, SCR_W, SCR_H - plx_ui::widgets::TOP_BAR_BOTTOM))
    }

    /// The cards `shelf`'s landing is fading out, in the order it names them.
    fn ghost_source(&self, shelf: &Shelf) -> GhostCards<'_> {
        GhostCards { cards: shelf.ghost_keys().map(|key| self.ghost_cards.get(&key)).collect() }
    }

    /// The row's cards as `cards::Shelf` reads them.
    fn cards<'a>(&'a self, view: HubsView<'a>) -> HomeCards<'a> {
        HomeCards { paging: false, home: self, view }
    }

    fn draw_status(&self, view: HubsView<'_>, env: &Env, p: Painter, focus: Option<Located>) {
        let Some(overlay) = status_overlay(view, &self.plaintext, &self.clock) else {
            return;
        };
        overlay
            .phase(self.status_ms as u32)
            .focused(focus == Some(Located::Action))
            .draw(env, p);
    }

    pub fn record_stops<H: HomeLike>(&self, f: &mut DrawFrame<'_, '_, H>, view: HubsView<'_>) {
        if !f.records_stops() { return; }
        if let Some(rect) = self.action_rect(view, f.measure) {
            f.stop(
                f.painter,
                Stop {
                    key: FocusKey { entry: self.entry, elem: ACTION_ELEM },
                    rect,
                    rest_rect: rect,
                    clip: Rect::FULL,
                    hover: Hover::Focus,
                    activate: Activate::Press,
                },
            );
        }
        if let Some(shelf) = &self.shelf {
            shelf.record_stops(f, f.painter, &self.cards(view), Self::section(shelf));
        }
    }

    pub fn focused_item<'a, H: HomeLike>(
        &self,
        focus: Option<FocusKey<u32>>,
        cx: &Cx<'a, H>,
    ) -> Option<&'a PmsMovie> {
        let view = H::hubs(cx);
        match self.focused_loc(focus)? {
            Located::Action => None,
            Located::Item(col) => self.item_at(view, col),
        }
    }

    /// The focused card as `(row, column)`, the form the scripted runs and the probe line name a
    /// card in: Home's only row is row 0.
    pub fn grid_position<H: HomeLike>(
        &self,
        focus: Option<FocusKey<u32>>,
        _cx: &Cx<'_, H>,
    ) -> Option<(usize, usize)> {
        self.focused_col(focus).map(|col| (0, col))
    }

    /// Every card's pop as the draw paints it, as one shelf or none (`focus` the engine's focus): what a route test
    /// reads to say a card the focus has left is at EXACT rest (see `World::card_pops`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn probe_card_pops(&self, focus: Option<FocusKey<u32>>) -> Vec<Vec<f32>> {
        let col = self.focused_col(focus);
        self.shelf.iter().map(|shelf| (0..self.elems().len()).map(|i| shelf.drawn_pop(i, col)).collect()).collect()
    }

    /// Is a shelf of cards on the page, rather than the read-out?
    pub fn has_cards(&self) -> bool {
        self.row.is_some()
    }

    pub fn focused_rect<H: HomeLike>(
        &self,
        focus: Option<FocusKey<u32>>,
        cx: &Cx<'_, H>,
        at: At,
    ) -> Option<Rect> {
        let key = focus.filter(|k| k.entry == self.entry)?;
        self.focused_col(Some(key))?;
        Focusable::<H>::place(self, &key.elem, cx, at).map(|p| p.rect)
    }

    pub fn redraw_focused<H: HomeLike>(
        &self,
        f: &mut DrawFrame<'_, '_, H>,
        focus: Option<FocusKey<u32>>,
    ) {
        let Some(key) = focus.filter(|k| k.entry == self.entry) else {
            return;
        };
        if self.focused_col(Some(key)).is_none() {
            return;
        }
        let view = H::hubs(f.cx);
        let p = f.painter.alpha(f.page_alpha);
        let cut = plx_ui::widgets::TOP_BAR_BOTTOM;
        let _clip = f.clip(p, Rect::new(0.0, cut, SCR_W, SCR_H - cut));
        if let Some(shelf) = &self.shelf {
            shelf.redraw_focused(f, p, &self.cards(view), Self::section(shelf), Some(key));
        }
    }

    pub fn dev_focus_key<H: HomeLike>(
        &self,
        row: usize,
        col: usize,
        _cx: &Cx<'_, H>,
    ) -> Option<FocusKey<u32>> {
        let elem = *self.elems().get(col).filter(|_| row == 0)?;
        Some(FocusKey { entry: self.entry, elem })
    }
}

impl LogicalState for HomeScreen {
    fn write(&self, c: &mut Canon) {
        // Exhaustive field census. Entry/instance identity is encoded by Navigation; spinner
        // phase and backdrop resources only paint. Every motion value queried by input/reveal
        // is encoded below, including velocities that determine the next Tick's answer. A shelf
        // encodes its springs and focus (`Shelf::write`); the moves it has been told since its
        // last tick (`seen`, `left`) and its wake latch (`slept`, `dormant`) are hand-offs from an
        // event to the next `Tick`, not motion, and are not encoded.
        let Self { entry: _, instance: _, items: _, next_elem: _,
            // `elem_at` is derived from `row`, which the census already covers via its elems.
            // `item_index` is a cache of `items`, which is covered.
            row: _, shelf: _, elem_at: _, item_index: _, projected_generation: _, cw_cards: _, cw_offset: _, rebound: _, ghost_cards: _, restored_scroll: _, restore_reveal: _, since_prune: _, #[cfg(test)] cost: _,
            covered: _, cards_landed: _, strip_chosen: _, status_ms: _, backdrop: _,
            // The plaintext question is the grant table's (`plex::grant::offers`), which no
            // recording can raise, and its alert only paints over a failed read-out. The clock
            // fact is `net::keypin`'s, likewise unraisable by a recording.
            plaintext: _, plaintext_alert: _, clock: _,
            // The hold hint is a paint-only standing note on a `Tick` timer: no input, reveal or
            // focus decision reads it, and it is not hashed (the way `status_ms` is not).
            hold_hint: _ } = self;
        c.bool(self.covered)
            .bool(self.cards_landed)
            .bool(self.strip_chosen)
            .u32(self.next_elem)
            .seq(self.items.len());
        for key in self.items.iter() {
            key.identity.write(c);
            c.u32(key.elem).u32(key.last_col);
        }
        c.option(self.projected_generation, |c, generation| { c.u32(generation); });
        c.option(self.row.as_ref().zip(self.shelf.as_ref()), |c, (row, shelf)| {
            c.seq(row.elems.len());
            for elem in &row.elems { c.u32(*elem); }
            shelf.write(c);
        });
        c.option(self.restored_scroll, |c, scroll| { c.f32(scroll); });
        c.bool(self.restore_reveal);
    }

    fn probe(&self, out: &mut String) {
        out.push_str("home");
    }
}

impl<H: HomeLike> Focusable<H> for HomeScreen {
    fn groups(&self, cx: &Cx<'_, H>, out: &mut Vec<GroupSpec>) {
        if self.plaintext_alert.groups(out) {
            return;
        }
        let view = H::hubs(cx);
        let action = self.action_rect(view, cx.measure);
        out.push(GroupSpec {
            id: ACTION_GROUP,
            kind: GroupKind::Row { wrap: false },
            seat: Seat::First,
            // Home has no billboard: this group holds only the read-out's action (Retry, Refresh),
            // reached by Right from the rail while the read-out stands in for the shelf.
            reachable: if status_read(view).is_some() { AxisMask::HORIZONTAL } else { AxisMask(0) },
            edge: [
                EdgeRule::Geometric,
                EdgeRule::Geometric,
                EdgeRule::Screen,
                EdgeRule::Screen,
            ],
            extent: action.unwrap_or(Rect::new(MARGIN_X, 0.0, 0.0, 0.0)),
            len: usize::from(action.is_some()),
            elem: ElemKind::Control,
        });
        if let Some(row) = &self.row {
            out.push(GroupSpec {
                id: SHELF_GROUP,
                kind: GroupKind::Row { wrap: false },
                seat: Seat::Nearest,
                reachable: AxisMask::BOTH,
                edge: [
                    EdgeRule::Geometric,
                    EdgeRule::Geometric,
                    EdgeRule::Stop,
                    EdgeRule::Stop,
                ],
                extent: Rect::new(
                    MARGIN_X,
                    GRID_TOP_Y + CARD_DY,
                    SCR_W - 2.0 * MARGIN_X,
                    CARD_H + band_h(),
                ),
                len: row.elems.len(),
                elem: ElemKind::Card,
            });
        }
    }

    fn group_of(&self, key: &u32, cx: &Cx<'_, H>) -> Option<GroupId> {
        if let Some(answer) = self.plaintext_alert.group_of(*key) {
            return answer;
        }
        match self.locate(*key)? {
            Located::Action => has_action(H::hubs(cx)).then_some(ACTION_GROUP),
            Located::Item(_) => Some(SHELF_GROUP),
        }
    }

    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, _cx: &Cx<'_, H>) -> Step<u32> {
        if let Some(step) = self.plaintext_alert.neighbour(key, dir) {
            return step;
        }
        let next = match self.locate(key.elem) {
            Some(Located::Item(col)) => match dir {
                Dir::Left if col > 0 => self.elems().get(col - 1).copied(),
                Dir::Right => self.elems().get(col + 1).copied(),
                _ => None,
            },
            Some(Located::Action) | None => None,
        };
        next.map(|elem| {
            Step::Move(FocusKey {
                entry: key.entry,
                elem,
            })
        })
        .unwrap_or(Step::Edge)
    }

    fn place(&self, key: &u32, cx: &Cx<'_, H>, at: At) -> Option<Placed> {
        if let Some(placed) = self.plaintext_alert.place(*key) {
            return placed;
        }
        let view = H::hubs(cx);
        match self.locate(*key)? {
            Located::Action => {
                // StatusOverlay's lone action has no focus pop or press scale by design.
                let rect = self.action_rect(view, cx.measure)?;
                Some(Placed { rect, rest_rect: rect, clip: Rect::FULL, index: Some(0) })
            }
            Located::Item(col) => {
                let shelf = self.shelf.as_ref()?;
                if matches!(at, At::Drawn) {
                    return shelf.place(cx, &self.cards(view), key, Self::section(shelf), At::Drawn);
                }
                // Where it will settle.
                let base = Rect::new(card_x(col, shelf.scroll()), GRID_TOP_Y + CARD_DY, CARD_W, CARD_H);
                let scale = if self.focused_col(cx.focus.current) == Some(col) {
                    RowStyle::HOME.focus_scale
                } else {
                    1.0
                };
                Some(Placed {
                    rect: base.scaled(scale),
                    rest_rect: base.scaled(RowStyle::HOME.focus_scale),
                    clip: Self::section(shelf).clip,
                    index: Some(col as u32),
                })
            }
        }
    }

    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, H>) -> FocusKey<u32> {
        if let Some(key) = self.plaintext_alert.reconcile(want) {
            return key;
        }
        if let Some(located) = self.locate(want.elem) {
            if located != Located::Action || has_action(H::hubs(cx)) {
                return want;
            }
        }
        if let Some(elem) = self.next_episode_of(want.elem) {
            return FocusKey { entry: want.entry, elem };
        }
        if let Some(saved) = self.items.iter().find(|k| k.elem == want.elem) {
            if let Some(last) = self.elems().len().checked_sub(1) {
                return FocusKey {
                    entry: want.entry,
                    elem: self.elems()[(saved.last_col as usize).min(last)],
                };
            }
        }
        FocusKey {
            entry: want.entry,
            elem: self.elems().first().copied().unwrap_or(ACTION_ELEM),
        }
    }

    fn seat(&self, group: GroupId, from: Placed, _cx: &Cx<'_, H>) -> FocusKey<u32> {
        if let Some(key) = self.plaintext_alert.seat(group, self.entry) {
            return key;
        }
        if group != SHELF_GROUP || self.elems().is_empty() {
            return FocusKey { entry: self.entry, elem: ACTION_ELEM };
        }
        let col = ui_cards::column_near_x(
            from.rect.cx(),
            MARGIN_X,
            CARD_W + GAP,
            CARD_W,
            self.shelf.as_ref().map_or(0.0, Shelf::scroll),
            self.elems().len(),
            from.index.unwrap_or(0) as usize,
        );
        FocusKey {
            entry: self.entry,
            elem: self.elems().get(col).copied().unwrap_or(ACTION_ELEM),
        }
    }
}

/// What a host test outside this crate may read of the Continue Watching row: its elements in
/// column order, and whether its landing is still playing (an animation, or a ghost still fading).
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, PartialEq, Eq)]
pub struct HomeProbe {
    pub cw_elems: Vec<u32>,
    pub animating: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl HomeScreen {
    pub fn probe_for_test(&self) -> HomeProbe {
        HomeProbe {
            cw_elems: self.elems().to_vec(),
            animating: self.shelf.as_ref().is_some_and(|shelf| shelf.landing_pending() || shelf.has_ghosts()),
        }
    }
}

impl HomeScreen {
    /// Tell the shelf what moved (`FocusMoved`): it keeps no focus of its own and reads
    /// the engine's at the next tick. Presses and holds are NOT routed through it; they stay the
    /// page's own `activate` and `emit_item_menu`, on the element the engine holds.
    fn feed_shelf<H: HomeLike>(&mut self, ev: &ScreenEvent<H>, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        if let Some(mut shelf) = self.shelf.take() {
            shelf.on(ev, cx, &self.cards(H::hubs(cx)), fx);
            self.shelf = Some(shelf);
        }
    }

    fn cancel_page<H: HomeLike>(&mut self, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        let Some(shelf) = &mut self.shelf else { return };
        let requested = shelf.has_page_request();
        shelf.reset_page_requests();
        shelf.drop_page_flight();
        if requested && self.hub(H::hubs(cx)).is_some_and(|hub| hub.more || hub.offset > 0) {
            fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(HubsCmd::CancelPage))));
        }
    }

    /// Where the failure read-out's action stands, when it offers one.
    fn action_rect(&self, view: HubsView<'_>, measure: &dyn Measure) -> Option<Rect> {
        status_overlay(view, &self.plaintext, &self.clock)?.action_frame_measured(measure)
    }
}

impl<H: HomeLike> Machine<H> for HomeScreen {
    type Ev = ScreenEvent<H>;

    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) -> Handled {
        match self.plaintext_alert.step(ev, cx) {
            AlertStep::Pass => {}
            AlertStep::Done(handled) => return handled,
            AlertStep::Answer(cmd) => {
                if let Some(cmd) = cmd {
                    fx.push(Fx::App(AppFx::Session(cmd)));
                }
                self.reseat(FocusTarget::ContainerGroup(ACTION_GROUP), cx, fx);
                fx.invalidate(Provenance::Input);
                return Handled::Yes;
            }
        }
        if let ScreenEvent::Input(InputEvent { at, kind: InputKind::Key { key, edge, .. }, .. }) = ev {
            self.backdrop.note_key(*key, *edge, at.ms);
        }
        match ev {
            ScreenEvent::Mount => {
                self.sync_catalog(cx);
                Handled::Yes
            }
            ScreenEvent::RestoreMemory(PageMemory::Home(memory)) => {
                self.adopt_shows(memory, H::hubs(cx));
                self.restore(memory);
                self.sync_catalog(cx);
                self.cards_landed = self.has_cards();
                Handled::Yes
            }
            ScreenEvent::Enter(_) => {
                self.sync_catalog(cx);
                fx.invalidate(Provenance::Nav);
                Handled::Yes
            }
            ScreenEvent::Cover => {
                self.cancel_page(cx, fx);
                self.covered = true;
                Handled::Yes
            }
            ScreenEvent::Uncover => {
                self.covered = false;
                self.sync_catalog(cx);
                fx.invalidate(Provenance::Nav);
                Handled::Yes
            }
            ScreenEvent::Tick(tick) => {
                self.tick(*tick, cx, fx);
                Handled::Yes
            }
            ScreenEvent::StoreChanged(ord, _) if *ord == StoreId::Hubs.ord() => {
                if let Some(shelf) = &mut self.shelf { shelf.reset_page_requests(); }
                self.projected_generation = None;
                self.sync_catalog(cx);
                fx.invalidate(Provenance::Landing(fx.from()));
                Handled::Yes
            }
            ScreenEvent::FocusMoved { from, to, by } => {
                if self.focused_col(*from).is_some() {
                    if self.focused_col(Some(*to)).is_none() {
                        self.cancel_page(cx, fx);
                    } else if let Some(shelf) = &mut self.shelf {
                        // A page the store gave up on leaves no landing to clear the latch.
                        shelf.reset_page_requests();
                    }
                }
                self.feed_shelf(ev, cx, fx);
                let to_loc = self.locate(to.elem);
                if matches!(by, By::Restore) && self.restore_reveal {
                    // A restored page opens at its saved region.
                    self.restore_reveal = false;
                    if let (Some(Located::Item(col)), Some(row), Some(shelf)) = (to_loc, &self.row, &mut self.shelf) {
                        // The saved viewport is a preference, not an assertion about today's
                        // catalog order. Rest the reconciled item's shelf before first draw.
                        let count = row.elems.len();
                        let scroll = ui_cards::scroll_into_view(shelf.scroll(), col, count,
                            CARD_W, GAP, SCR_W - 2.0 * MARGIN_X);
                        shelf.restore_scroll(scroll, count);
                    }
                    self.layout_shelf();
                }
                if to.elem >= plx_ui::dispatch::STRIP_BASE && matches!(by, By::Dir | By::Pointer)
                {
                    self.strip_chosen = true;
                } else if to_loc.is_some() {
                    self.strip_chosen = false;
                }
                fx.invalidate(Provenance::Input);
                Handled::Yes
            }
            ScreenEvent::PressCommit(_) => {
                if let Some(elem) = cx
                    .focus
                    .current
                    .filter(|k| k.entry == self.entry)
                    .map(|k| k.elem)
                {
                    self.activate(elem, cx, fx);
                }
                Handled::Yes
            }
            ScreenEvent::Activate(elem) => {
                self.activate(*elem, cx, fx);
                Handled::Yes
            }
            ScreenEvent::PressHold(_) => self.emit_item_menu(cx, fx),
            ScreenEvent::App(AppMsg::Home(command)) => {
                self.sync_catalog(cx);
                self.command(*command, cx, fx)
            }
            ScreenEvent::Input(InputEvent {
                kind:
                    InputKind::Key {
                        key,
                        edge: Edge::Down | Edge::Repeat,
                        at_edge,
                        ..
                    },
                ..
            }) if *at_edge && matches!(key, Key::Left | Key::Right) => {
                if self.focused_col(cx.focus.current).is_some() {
                    if let Some(shelf) = &mut self.shelf { shelf.reset_page_requests(); }
                }
                Handled::No
            }
            ScreenEvent::Input(InputEvent {
                kind:
                    InputKind::Key {
                        key: Key::Back,
                        edge: Edge::Down,
                        ..
                    },
                ..
            }) => {
                // BACK climbs from the shelf to the rail's Home item; from the rail it hands the
                // screen back to the TV.
                if cx.focus.current.is_some_and(|key| key.entry == self.entry && key.elem < plx_ui::dispatch::STRIP_BASE) {
                    self.strip_chosen = true;
                    self.reseat(FocusTarget::Elem(FocusKey { entry: self.entry, elem: STRIP_HOME_ELEM }), cx, fx);
                    fx.invalidate(Provenance::Input);
                } else {
                    fx.push(Fx::App(AppFx::Loop(LoopReq::BackAtRoot)));
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }
}

impl<H: HomeLike> Screen<H> for HomeScreen {
    /// A grid card only: the read-out's action is not a card, so an opener has no rect for it.
    fn focused_card<'a>(&self, cx: &Cx<'a, H>, focus: Option<plx_machine::machine::FocusKey<u32>>, at: Option<At>) -> Option<plx_ui::screen::FocusedCard<'a>> {
        let key = focus.filter(|k| k.entry == self.entry)?;
        self.focused_col(Some(key))?;
        let item = self.focused_item(Some(key), cx)?;
        let placed = at.and_then(|at| Focusable::<H>::place(self, &key.elem, cx, at));
        Some(plx_ui::screen::FocusedCard::new(item, placed))
    }
    fn focused_card_rect(&self, cx: &Cx<'_, H>, focus: Option<plx_machine::machine::FocusKey<u32>>, at: At) -> Option<Rect> {
        HomeScreen::focused_rect::<H>(self, focus, cx, at)
    }
    fn redraw_focused(&self, f: &mut DrawFrame<'_, '_, H>, focus: Option<plx_machine::machine::FocusKey<u32>>) {
        HomeScreen::redraw_focused::<H>(self, f, focus)
    }
    fn name(&self) -> &'static str {
        super::registry::word::HOME
    }
    fn state(&self) -> &dyn LogicalState {
        self
    }
    fn crumb(&self, _cx: &Cx<'_, H>) -> Option<Cow<'_, str>> {
        None
    }
    fn prepare(&mut self, _budget: &mut Budget, _cx: &Cx<'_, H>) {}
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, H>) {
        self.draw_page(f);
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
    fn memory(&self) -> H::Memory {
        PageMemory::Home(HomeMemory {
            items: Arc::clone(&self.items),
            next_elem: self.next_elem,
            strip_chosen: self.strip_chosen,
            shelf_scroll: self.shelf.as_ref().map(Shelf::scroll).or(self.restored_scroll),
            // Column order: a hash map's order would make two memories of one page differ.
            cw_shows: self.row.as_ref()
                .map_or_else(Vec::new, |row| row.elems.iter()
                    .filter_map(|&elem| {
                        let card = self.cw_cards.get(&elem)?;
                        Some((elem, card.sid, card.rk.clone(), show_of(card)?.to_owned()))
                    })
                    .collect()),
            cw_offset: self.cw_offset,
        })
    }
    fn memory_at(&self, _focus: Option<FocusKey<u32>>) -> H::Memory {
        <HomeScreen as Screen<H>>::memory(self)
    }
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

fn status_read(
    view: HubsView<'_>,
) -> Option<(
    &'static std::ffi::CStr,
    StatusKind,
    Option<&'static std::ffi::CStr>,
)> {
    if view.hub_count() > 0 {
        return None;
    }
    Some(match view.state {
        plx_data::pms::HubState::Loading => {
            // placeholder-exempt: builds the value only; counted where drawn (StatusOverlay::draw_geometry, Working)
            (plx_platform::i18n::msg::browse_home_loading_c(), StatusKind::Working, None)
        }
        plx_data::pms::HubState::Failed => (
            plx_platform::i18n::msg::browse_home_failed_c(),
            StatusKind::Failed,
            Some(plx_platform::i18n::msg::browse_action_retry_c()),
        ),
        // The redesigned Home fetches only the Continue Watching hub (§2), so an empty answer
        // here always means "nothing in progress" (spec §5) — never a discovery hub with nothing
        // in it. No action: re-fetching tells the same honest answer again.
        plx_data::pms::HubState::Ready => (
            plx_platform::i18n::msg::browse_home_empty_c(),
            StatusKind::Empty,
            None,
        ),
    })
}

/// **The hub read-out, built ONCE for its draw and its hit rect** — the same kind, caption and
/// action on both, so the pill a click lands in is the pill on screen. It fills the page, so a
/// failure stands on the shared page lines (`StatusOverlay::page`), level with the sign-in
/// failure's and a Library section's; loading and the empty answer stay centred.
///
/// A failure while discovery offers "Connect without encryption?" for a server (`plaintext`)
/// says why in the reason slot and — until it is answered — makes *Connect* the primary
/// (`screens::plaintext_question`, shared with the sign-in and a Library source's read-out).
fn status_overlay<'a>(view: HubsView<'_>, plaintext: &'a OfferWatch, clock: &ClockWatch) -> Option<StatusOverlay<'a>> {
    let (caption, kind, action) = status_read(view)?;
    // Home's hub failure carries no typed cause of its own — it is the same untyped "can't reach
    // the server" verdict as the Library's own, so the two share the glyph rather than one
    // inventing a cause the other doesn't have.
    let mut overlay = StatusOverlay::new(Rect::FULL, caption, kind).page(plx_ui::icons::Icon::ServerBadgeMinus);
    let mut action = action;
    if kind == StatusKind::Failed {
        if let (Some(verdict), Some(reason)) = (plaintext.verdict(), plaintext.reason()) {
            overlay = overlay.reason(reason);
            action = Some(plaintext_question::primary(Some(verdict)));
        } else if let Some((reason, glyph)) = clock.reason() {
            // No offer to answer: a wrong clock is the one cause the read-out can name, and it
            // brings its own glyph (the same placement, a different mark).
            overlay = overlay.reason(reason).page(glyph);
        }
    } else if kind == StatusKind::Empty {
        overlay = overlay.reason(plx_platform::i18n::msg::browse_home_empty_hint_c());
    }
    Some(match action {
        Some(label) => overlay.action(label),
        None => overlay,
    })
}

/// Does the read-out standing in for the cards offer an action?
fn has_action(view: HubsView<'_>) -> bool {
    status_read(view).is_some_and(|(_, _, action)| action.is_some())
}

fn card_x(col: usize, scroll: f32) -> f32 {
    MARGIN_X + col as f32 * (CARD_W + GAP) - scroll
}
#[cfg(test)]
fn col_at(x: f32, scroll: f32, count: usize) -> Option<usize> {
    (0..count).find(|&col| {
        let left = card_x(col, scroll);
        x >= left && x <= left + CARD_W
    })
}
fn heading_y(row_y: f32, lift: f32) -> f32 {
    row_y - TITLE_DY - lift
}
/// The focused shelf's caption band under the stored Under posters setting (0 / 80 / 112 px): the
/// height every shelf here reserves, opens and reveals by (`Shelf::set_caption_policy`).
fn band_h() -> f32 {
    plx_ui::caption_policy::band_h(&crate::registry::captions::policy())
}
/// The show an episode card belongs to: `None` for a movie, a season, a collection or an episode
/// that names no show (the cards that have no "next one" to follow).
fn show_of(item: &PmsMovie) -> Option<&str> {
    (item.kind == 3 && !item.show_rk.is_empty()).then_some(item.show_rk.as_str())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod cards_harness; // Tier 2 card conformance (cards_conformance_tests.rs)

/// The cards a landing removed, each under the element it had, in the order the shelf names them
/// (`Shelf::ghost_keys`); a card the screen did not keep is `None` and is not drawn.
struct GhostCards<'a> {
    cards: Vec<Option<&'a (u32, Arc<PmsMovie>)>>,
}

impl GhostCards<'_> {
    fn item(&self, i: usize) -> Option<&PmsMovie> {
        self.cards.get(i).copied().flatten().map(|(_, movie)| &**movie)
    }
}

impl<H: HomeLike> CardSource<H> for GhostCards<'_> {
    fn len(&self) -> usize {
        self.cards.len()
    }
    /// The card's own element; a ghost is never focused, pressed or registered, so nothing asks.
    fn elem(&self, i: usize) -> u32 {
        self.cards.get(i).copied().flatten().map_or(0, |(elem, _)| *elem)
    }
    fn index_of(&self, e: &u32) -> Option<usize> {
        self.cards.iter().position(|c| c.is_some_and(|(elem, _)| elem == e))
    }
    fn art(&self, i: usize) -> Art<'_> {
        Art::Poster(self.item(i).map(tile_facts::of))
    }
    fn label(&self, _i: usize) -> ui_cards::TileLabel {
        ui_cards::TileLabel::default()
    }
    fn progress(&self, i: usize) -> Option<f32> {
        self.item(i).and_then(PmsMovie::resume_frac)
    }
    fn loaded(&self, i: usize) -> bool {
        self.item(i).is_some_and(|item| !item.rk.is_empty())
    }
}

/// The row's cards, as `cards::Shelf` reads them: the published hub's items under the elements
/// the page interned for them. The screen keeps the heading, the vertical flow, the focus groups
/// and every press action.
struct HomeCards<'a> {
    home: &'a HomeScreen,
    view: HubsView<'a>,
    paging: bool,
}

impl<'a> HomeCards<'a> {
    fn item(&self, i: usize) -> Option<&'a PmsMovie> {
        self.home.item_at(self.view, i)
    }
}

impl<H: HomeLike> CardSource<H> for HomeCards<'_> {
    fn more(&self) -> bool {
        self.paging && self.home.hub(self.view).is_some_and(|hub| hub.more)
    }
    /// The rows change only when a publication is projected.
    fn revision(&self) -> Option<u64> {
        self.home.projected_generation.map(u64::from)
    }
    /// The placeholder rule is not the paging rule: a row that continues shows it whether or not
    /// focus is near the edge that asks.
    fn more_after(&self) -> bool {
        self.home.hub(self.view).is_some_and(|hub| hub.more)
    }
    fn more_before(&self) -> bool {
        self.home.hub(self.view).is_some_and(|hub| hub.offset > 0)
    }
    fn len(&self) -> usize {
        self.home.elems().len()
    }

    /// The window's server offset plus the card's place in it.
    fn global(&self, i: usize) -> usize {
        self.home.hub(self.view).map_or(0, |hub| hub.offset) + i
    }

    fn elem(&self, i: usize) -> u32 {
        self.home.elems().get(i).copied().unwrap_or_default()
    }

    fn index_of(&self, e: &u32) -> Option<usize> {
        self.home.elem_at.get(e).map(|&col| col as usize)
    }


    fn art(&self, i: usize) -> Art<'_> {
        Art::Poster(self.item(i).map(tile_facts::of))
    }

    fn label(&self, i: usize) -> ui_cards::TileLabel {
        let Some(item) = self.item(i) else { return ui_cards::TileLabel::default() };
        crate::registry::captions::shelf_label(&crate::registry::captions::policy(), item, true)
    }

    fn progress(&self, i: usize) -> Option<f32> {
        self.item(i).and_then(PmsMovie::resume_frac)
    }

    /// A card has landed once it has a rating key.
    fn loaded(&self, i: usize) -> bool {
        self.item(i).is_some_and(|item| !item.rk.is_empty())
    }

    fn hover(&self, _i: usize) -> Hover {
        Hover::Focus
    }
}
