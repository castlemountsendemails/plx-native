//! Owned Home page for restructure phase 8.
//!
//! The instance owns render motion. The input engine owns the only focus and
//! every group cursor; this module reads them through `Cx::focus` and never mirrors them. Catalog
//! reads come exclusively from the rig-retained `HubsView`, and stable provider/item identities
//! are interned into `HomeMemory` so reorder and eviction preserve meaning rather than position.
//! Shared top chrome is container-owned: Home declares the strip doors and handles semantic strip
//! activation, but neither draws the bar nor stores a bar cursor.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use plx_data::pms::{HubIdentity, HubRef, HubsView, PmsMovie};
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
use plx_ui::{on_axis, Env, Painter, Rect, Spring, View};

use super::clock_readout::ClockWatch;

/// A paging command for a hub, when the hub has a listing identity to page by.
fn hub_page_cmd(hub: &HubRef<'_>,
    make: impl FnOnce(plx_plex::plex::ServerId, String, String) -> HubsCmd) -> Option<HubsCmd> {
    match hub.identity {
        Some(HubIdentity::Identifier { sid, id, key }) => Some(make(sid, id.into(), key.into())),
        // The merged deck is every server's lane, so the ask names no server of its own: the store
        // reads whichever lanes the move needs. Any card's server fills the slot the command has.
        Some(HubIdentity::ContinueWatching) => hub.items.first()
            .map(|m| make(m.sid, "home.continue".into(), String::new())),
        _ => None,
    }
}
use super::plaintext_question::{self, AlertStep, Near, OfferWatch, PlaintextAlert};
use super::registry::{
    key_cap, tile_facts, unlive_excess, Compaction, EvictOrder, KEY_PRUNE_BATCH, AppFx, AppMsg, HomeCmd, HomeGroupKey, HomeHubIdentity, HomeItemIdentity, HomeItemKey, HomeLike,
    HomeMemory, HomeReq, HomeTab, LoopReq, PageMemory, RowDiff, RowSeats,
};

const ACTION_GROUP: GroupId = GroupId(0);
const FIRST_HUB_GROUP: u32 = 0x100;
const ACTION_ELEM: u32 = 0;
const FIRST_ITEM_ELEM: u32 = 0x1000;
/// "Connect without encryption?" over the failure read-out (`screens::plaintext_question`): its
/// group sits below the first hub's, its two answers below the first item key.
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
/// **How much of a resting shelf's posters must stand above the bottom margin for the pointer to take
/// focus onto them**, from the poster's top (0..1). The page rests the focused shelf at one fixed
/// line (`rest_scroll`), so the shelf below it stands cut by the bottom margin by a few tens of px
/// and the shelf above it is off the top: a rule that wanted a shelf WHOLE on screen
/// left the pointer nothing it could take focus onto (a shelf cut by the TOP still never takes it,
/// so one passing under the pointer on its way off does not steal focus). The wheel moves the
/// focus shelf by shelf either way (`bridge::wheel_input`, an Up or Down key).
const POINTER_REACH: f32 = 0.5;

/// How near its target (px) a shelf's horizontal glide and the page's vertical reveal have to be
/// before the focused tile counts as RESTED for the hold hint's dwell.
const HINT_REST_PX: f32 = 0.5;

/// Each row's `motion` bytes are its `Shelf`'s (`Shelf::write`), the L0 row's motion write unchanged
/// (`base_y` included), so the text, `SCREEN_SHAPES_PIN` and the replay anchors stay what they were;
/// the primitive's name is split only so the `cards` gate does not read a shape string as a use of it.
pub const SHAPE: &str = concat!("HomeScreen{covered:bool,cards_landed:bool,strip_chosen:bool,next_group:u32,next_elem:u32,groups:[HomeGroupKey{identity:HomeHubIdentity,group:u32}],items:[HomeItemKey{identity:HomeItemIdentity,elem:u32,last_row:u32,last_col:u32}],projected_generation:Option<u32>,grid:{scroll_y:{pos:f32,vel:f32},scroll_target:f32,rows:[{identity:HomeHubIdentity,group:u32,elems:[u32],motion:Card", "Row{scale:[Spring;24],overflow:Spring,scroll_x:Spring,lift:Spring,band:Spring,focus:i32,base_y:f32}}]},restored_scroll:[(group:u32,scroll:f32)],restore_reveal:bool}");

/// Work a sync did: `elem_at` writes.
#[cfg(test)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct SyncCost {
    elem_at_writes: usize,
}

#[derive(Clone)]
struct HubProjection {
    identity: HomeHubIdentity,
    group: GroupId,
    elems: Vec<u32>,
    /// The row is a descriptor: its `elems` are placeholder slots, minted when the ring released it.
    placeholders: bool,
    title: String,
    /// The cards the projection was made from (an `Arc` clone each, none for a descriptor): the row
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
    Item(usize, usize),
}

struct Grid {
    /// One shelf per published row: `shelves.len() == rows.len()` once `sync_catalog` returns.
    shelves: Vec<Shelf>,
    scroll_y: Spring,
    scroll_target: f32,
}

impl Grid {
    fn new() -> Self {
        Self {
            shelves: Vec::new(),
            scroll_y: Spring::at(0.0),
            scroll_target: 0.0,
        }
    }

    /// The y the layout gave row `row` (a stale row index reads a shelf at rest).
    fn base_y(&self, row: usize) -> f32 {
        self.shelves.get(row).map_or(0.0, Shelf::base_y)
    }

    /// How far the row's heading has risen to clear the focused tile.
    fn lift(&self, row: usize) -> f32 {
        self.shelves.get(row).map_or(0.0, Shelf::heading_lift)
    }

    fn under_band(&self, row: usize) -> f32 {
        self.shelves.get(row).map_or(0.0, Shelf::under_band)
    }

    fn scroll_x(&self, row: usize) -> f32 {
        self.shelves.get(row).map_or(0.0, Shelf::scroll)
    }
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

/// One hub's entries in the key table: positions in `HomeScreen::items`.
#[derive(Default)]
struct HubKeys {
    by_rk: HashMap<Arc<str>, Vec<(plx_plex::plex::ServerId, usize)>>,
    slots: HashMap<(u32, u32), usize>,
}

impl HubKeys {
    fn is_empty(&self) -> bool {
        self.by_rk.is_empty() && self.slots.is_empty()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.by_rk.values().map(Vec::len).sum::<usize>() + self.slots.len()
    }
}

pub struct HomeScreen {
    entry: EntryId,
    instance: InstanceId,

    groups: Vec<HomeGroupKey>,
    /// Shared with `memory()`: an unchanged republication leaves it shared, and only a real
    /// write (a new key, a moved card, a prune) copies it. Mutate through `Arc::make_mut`.
    items: Arc<Vec<HomeItemKey>>,
    next_group: u32,
    next_elem: u32,
    rows: Vec<HubProjection>,
    /// `elem` -> `(row, col)` for every card in `rows`, so [`HomeScreen::locate`] is a lookup
    /// rather than a scan of every row. Derived in `sync_catalog`; not canon.
    elem_at: HashMap<u32, (u32, u32)>,
    /// `items` / `groups` looked up by identity, so keying a card is a hash probe rather than a
    /// scan of the whole table. Positions into the two `Vec`s; kept in step by `push_item` /
    /// `push_group`, the only places either grows, and followed IN PLACE when a prune compacts the
    /// tables (`registry::Compaction`: no key is cloned or re-hashed for the entries that stay).
    /// `rebuild_indexes` rebuilds both whole, for the rare edit that rewrites identities in place.
    /// Derived, not canon.
    item_index: HashMap<HomeHubIdentity, HubKeys>,
    group_index: HashMap<HomeHubIdentity, usize>,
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
    restored_scroll: Vec<(u32, f32)>,
    restore_reveal: bool,
    /// The rows held in the store (`HubsCmd::Hold`): the command goes out only when the rows in
    /// view outgrow the band last sent (`ui_cards::HoldBand`). Derived from what is on screen; not
    /// canon.
    hold: ui_cards::HoldBand,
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
    grid: Grid,
}

impl HomeScreen {
    pub fn new(entry: EntryId, id: InstanceId) -> Self {
        Self {
            entry,
            instance: id,
            groups: Vec::new(),
            items: Arc::default(),
            next_group: FIRST_HUB_GROUP,
            next_elem: FIRST_ITEM_ELEM,
            rows: Vec::new(),
            elem_at: HashMap::new(),
            item_index: HashMap::new(),
            group_index: HashMap::new(),
            projected_generation: None,
            cw_cards: HashMap::new(),
            cw_offset: 0,
            rebound: HashSet::new(),
            ghost_cards: HashMap::new(),
            restored_scroll: Vec::new(),
            restore_reveal: false,
            hold: ui_cards::HoldBand::default(),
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
            grid: Grid::new(),
        }
    }

    pub fn restore(&mut self, memory: &HomeMemory) {
        let mut taken_groups: HashSet<u32> = self.groups.iter().map(|k| k.group).collect();
        for saved in &memory.groups {
            if self.find_group(&saved.identity).is_none() {
                assert!(taken_groups.insert(saved.group), "restored Home group collision");
                self.push_group(saved.clone());
            }
        }
        let mut taken_elems: HashSet<u32> = self.items.iter().map(|k| k.elem).collect();
        for saved in memory.items.iter() {
            if let Some(index) = self.find_item(&saved.identity) {
                let existing = &self.items[index];
                if (existing.last_row, existing.last_col) != (saved.last_row, saved.last_col) {
                    let existing = &mut Arc::make_mut(&mut self.items)[index];
                    existing.last_row = saved.last_row;
                    existing.last_col = saved.last_col;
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
        self.next_group = self.next_group.max(memory.next_group).max(FIRST_HUB_GROUP);
        self.next_elem = self.next_elem.max(memory.next_elem).max(FIRST_ITEM_ELEM);
        self.strip_chosen = memory.strip_chosen;
        self.grid.scroll_y.jump(memory.scroll_y);
        self.grid.scroll_target = memory.scroll_y;
        self.restored_scroll = memory.row_scroll.clone();
        self.restore_reveal = true;
        // The saved places overwrote the ones the fresh page's keys remember, and `adopt_shows`
        // may have handed elements on: every row is projected again from the table as it stands.
        self.invalidate_projection();
    }

    /// Make the next [`sync_catalog`](Self::sync_catalog) project EVERY row again, whatever the
    /// publication holds. A row whose identity and cards are unchanged is otherwise kept whole,
    /// and a key table edited from outside a projection (a restore, an adopted show) would then
    /// disagree with the rows kept over it: a tile listing an element that now names another
    /// card, a key remembering the place of the instance it came from.
    fn invalidate_projection(&mut self) {
        self.projected_generation = None;
        for row in &mut self.rows {
            row.stale = true;
        }
    }

    fn hub_identity(view: HubsView<'_>, row: usize, hub: HubRef<'_>) -> HomeHubIdentity {
        match hub.identity {
            Some(HubIdentity::ContinueWatching) => HomeHubIdentity::ContinueWatching,
            Some(HubIdentity::Identifier { sid, id, key }) => HomeHubIdentity::Identifier {
                sid,
                id: id.into(),
                key: key.into(),
            },
            Some(HubIdentity::Key { sid, key }) => HomeHubIdentity::Key {
                sid,
                key: key.into(),
            },
            None => HomeHubIdentity::Ephemeral {
                generation: view.generation,
                ordinal: row as u32,
            },
        }
    }

    fn find_group(&self, identity: &HomeHubIdentity) -> Option<usize> {
        self.group_index.get(identity).copied()
    }

    fn push_group(&mut self, key: HomeGroupKey) {
        Self::index_group(&mut self.group_index, &key, self.groups.len());
        self.groups.push(key);
    }

    /// First wins, as the scan this replaced did.
    fn index_group(index: &mut HashMap<HomeHubIdentity, usize>, key: &HomeGroupKey, at: usize) {
        index.entry(key.identity.clone()).or_insert(at);
    }

    fn group_for(&mut self, identity: &HomeHubIdentity) -> GroupId {
        if let Some(index) = self.find_group(identity) {
            return GroupId(self.groups[index].group);
        }
        let group = self.next_group.max(FIRST_HUB_GROUP);
        self.next_group = group
            .checked_add(1)
            .expect("Home group-key space exhausted");
        self.push_group(HomeGroupKey {
            identity: identity.clone(),
            group,
        });
        GroupId(group)
    }

    /// Where `identity` sits in `items`. A probe by borrowed parts: no `String` is cloned.
    fn find_item(&self, identity: &HomeItemIdentity) -> Option<usize> {
        match identity {
            HomeItemIdentity::Item { hub, sid, rk } => self.item_slot(hub, ItemRef::Item { sid: *sid, rk }),
            HomeItemIdentity::Slot { hub, generation, ordinal } => {
                self.item_slot(hub, ItemRef::Slot { generation: *generation, ordinal: *ordinal })
            }
        }
    }

    fn item_slot(&self, hub: &HomeHubIdentity, item: ItemRef<'_>) -> Option<usize> {
        let keys = self.item_index.get(hub)?;
        match item {
            ItemRef::Item { sid, rk } => keys.by_rk.get(rk)?.iter().find(|(s, _)| *s == sid).map(|&(_, i)| i),
            ItemRef::Slot { generation, ordinal } => keys.slots.get(&(generation, ordinal)).copied(),
        }
    }

    fn push_item(&mut self, key: HomeItemKey) {
        Self::index_item(&mut self.item_index, &key, self.items.len());
        Arc::make_mut(&mut self.items).push(key);
    }

    /// First wins, as the scan this replaced did.
    fn index_item(index: &mut HashMap<HomeHubIdentity, HubKeys>, key: &HomeItemKey, at: usize) {
        match &key.identity {
            HomeItemIdentity::Item { hub, sid, rk } => {
                let sids = index.entry(hub.clone()).or_default().by_rk.entry(rk.clone()).or_default();
                if !sids.iter().any(|(s, _)| s == sid) {
                    sids.push((*sid, at));
                }
            }
            HomeItemIdentity::Slot { hub, generation, ordinal } => {
                index.entry(hub.clone()).or_default().slots.entry((*generation, *ordinal)).or_insert(at);
            }
        }
    }

    /// Both indexes from the tables, after an edit that rewrote identities in place (a rebind of a
    /// finished episode's key). A prune does not come here: it follows the positions it moved.
    fn rebuild_indexes(&mut self) {
        self.item_index.clear();
        self.group_index.clear();
        for (at, key) in self.items.iter().enumerate() {
            Self::index_item(&mut self.item_index, key, at);
        }
        for (at, key) in self.groups.iter().enumerate() {
            Self::index_group(&mut self.group_index, key, at);
        }
    }

    /// The position of `item`'s key, minting one if the card has none.
    fn item_registration(&mut self, hub: &HomeHubIdentity, item: ItemRef<'_>) -> usize {
        if let Some(index) = self.item_slot(hub, item) {
            return index;
        }
        let elem = self.next_elem.max(FIRST_ITEM_ELEM);
        self.next_elem = elem
            .checked_add(1)
            .expect("Home element-key space exhausted");
        let identity = match item {
            ItemRef::Item { sid, rk } => HomeItemIdentity::Item { hub: hub.clone(), sid, rk: rk.into() },
            ItemRef::Slot { generation, ordinal } => HomeItemIdentity::Slot { hub: hub.clone(), generation, ordinal },
        };
        self.push_item(HomeItemKey { identity, elem, last_row: 0, last_col: 0 });
        self.items.len() - 1
    }

    /// Record where `index`'s card sits and return its elem. The table is written only when the
    /// slot moved, so an unchanged republication leaves it shared with `memory()`.
    fn place_item(&mut self, index: usize, row: u32, col: u32) -> u32 {
        let key = &self.items[index];
        if (key.last_row, key.last_col) != (row, col) {
            let key = &mut Arc::make_mut(&mut self.items)[index];
            key.last_row = row;
            key.last_col = col;
        }
        self.items[index].elem
    }

    #[cfg(test)]
    fn elem_for(&mut self, identity: HomeItemIdentity) -> u32 {
        let (hub, item) = match &identity {
            HomeItemIdentity::Item { hub, sid, rk } => (hub, ItemRef::Item { sid: *sid, rk }),
            HomeItemIdentity::Slot { hub, generation, ordinal } => {
                (hub, ItemRef::Slot { generation: *generation, ordinal: *ordinal })
            }
        };
        let index = self.item_registration(hub, item);
        self.items[index].elem
    }

    /// Project the published catalog onto the page's rows, keys and shelves. **The cost follows the
    /// change, not the catalog**: the ring moves a row on or off its cards on every press of a long
    /// page, and a row whose identity, title and cards (or descriptor size) are the ones it was
    /// projected from keeps its projection, its shelf and its entries in `elem_at` untouched, so a
    /// landing that changes two of 170 rows registers and maps two rows. A row inserted or removed
    /// above the rest moves them, and then every row from there on is projected again (`last_row`
    /// is where a card's key remembers it sat).
    fn sync_catalog<H: HomeLike>(&mut self, cx: &Cx<'_, H>) {
        let view = H::hubs(cx);
        if self.projected_generation == Some(view.generation) {
            return;
        }
        let mut rows = Vec::with_capacity(view.hub_count());
        // Where a row was, by identity: at the same position first (the ring changes a row's
        // cards, not its place), then by the map of the old rows. The matching is the registry's,
        // shared with the Library's Recommended page.
        let mut seats: RowSeats<HubProjection, HomeHubIdentity> =
            RowSeats::new(std::mem::take(&mut self.rows), view.hub_count());
        for row in 0..view.hub_count() {
            let Some(hub) = view.hub(row) else { continue };
            let placeholders = !hub.items.is_empty() && hub.items.len() <= MAX_ITEMS && hub.items.iter().all(|item| item.rk.is_empty());
            let same_place = hub.identity.is_some()
                && seats.at(row).is_some_and(|old| old.identity.borrowed() == hub.identity);
            // A descriptor that is still a descriptor of the same size keeps the slots it has: its
            // cards are nowhere on screen or near it, so a ring move costs nothing per such row.
            // A row of cards keeps them while they are the same cards.
            if same_place && seats.at(row).is_some_and(|old|
                !old.stale && old.placeholders == placeholders && old.title == hub.title
                    && if placeholders {
                        old.elems.len() == hub.items.len()
                    } else {
                        old.cards.len() == hub.items.len().min(MAX_ITEMS)
                            && old.cards.iter().zip(hub.items).all(|(a, b)| Arc::ptr_eq(a, b))
                    }) {
                rows.push(seats.keep(row));
                continue;
            }
            let identity = Self::hub_identity(view, row, hub);
            let old_index = seats.locate(row, same_place, hub.identity.is_some().then_some(&identity),
                |old| old.identity.clone());
            let group = self.group_for(&identity);
            if identity == HomeHubIdentity::ContinueWatching && !placeholders {
                let old = old_index.and_then(|at| seats.at(at));
                self.rebind_shows(&identity, hub.items, hub.offset, old);
            }
            let reused = placeholders.then(|| old_index.and_then(|at| seats.at(at)))
                .flatten().filter(|old| !old.stale && old.placeholders && old.elems.len() == hub.items.len()).map(|old| old.elems.clone());
            let elems = match reused {
                Some(elems) => elems,
                None => {
                    let mut elems = Vec::with_capacity(hub.items.len().min(MAX_ITEMS));
                    for (col, item) in hub.items.iter().take(MAX_ITEMS).enumerate() {
                        let item_ref = if item.rk.is_empty() {
                            ItemRef::Slot { generation: view.generation, ordinal: col as u32 }
                        } else {
                            ItemRef::Item { sid: item.sid, rk: &item.rk }
                        };
                        let index = self.item_registration(&identity, item_ref);
                        elems.push(self.place_item(index, row as u32, col as u32));
                    }
                    elems
                }
            };
            seats.rebuilt(old_index);
            rows.push(HubProjection {
                identity,
                group,
                elems,
                placeholders,
                title: hub.title.to_owned(),
                cards: if placeholders { Vec::new() } else { hub.items.iter().take(MAX_ITEMS).cloned().collect() },
                stale: false,
            });
        }
        // `unclaimed` is the old rows that were not kept whole, by position, for the element map.
        // `same_rows`: every row is the old row at its own position, so nothing moved, the shelves
        // stand and the element map is patched for the rows projected again.
        let RowDiff { same_rows, matched, rebuilt: reprojected, unclaimed: left } = seats.finish();
        if !same_rows {
            let mut old_shelves: Vec<Option<Shelf>> = std::mem::take(&mut self.grid.shelves).into_iter().map(Some).collect();
            self.grid.shelves = Vec::with_capacity(rows.len());
            for (row, projection) in rows.iter().enumerate() {
                // a shelf stays with its identity, wherever the row went
                let kept = matched[row].and_then(|old| old_shelves.get_mut(old)?.take());
                let shelf = kept.unwrap_or_else(|| Shelf::new(self.entry, &RowStyle::HOME).cull_margin(GLOW_PAD)
                    .animate_landings(projection.identity == HomeHubIdentity::ContinueWatching));
                self.grid.shelves.push(shelf);
            }
        }
        if !self.restored_scroll.is_empty() {
            for (row, projection) in rows.iter().enumerate() {
                if let Some(&(_, scroll)) = self.restored_scroll.iter().find(|(group, _)| *group == projection.group.0) {
                    self.grid.shelves[row].restore_scroll(scroll, projection.elems.len());
                }
            }
        }
        debug_assert_eq!(self.grid.shelves.len(), rows.len());
        // A fresh shelf rests at `base_y = 0`, and this runs on events (`Mount`, `StoreChanged`,
        // `Uncover`) as well as on the `Tick` whose `update_grid` lays the grid out. A frame drawn
        // between the two showed the new rows at the top of the screen.
        self.layout_grid();
        let mut removed: HashSet<u32> = HashSet::new();
        // The patch is exact while every row is its own hub. A publication can carry one hub twice
        // (the store does not dedupe `(hubIdentifier, key)`): the two rows share their keys, the map
        // keeps the first row's place for a shared element, and a first row that changed while the
        // second was kept would take the element away from the second. Two rows of one group are
        // that case, and it maps the page again (a pass over the groups, no hashing of identities).
        if same_rows && (reprojected.is_empty() || Self::groups_are_distinct(&rows)) {
            // the changed rows only: forget what each held, map what it holds now
            for &row in &reprojected {
                if let Ok(found) = left.binary_search_by_key(&row, |(at, _)| *at) {
                    let old = &left[found].1;
                    for &elem in &old.elems {
                        if self.elem_at.get(&elem).is_some_and(|&(r, _)| r as usize == row) {
                            self.elem_at.remove(&elem);
                            removed.insert(elem);
                        }
                    }
                }
            }
            for &row in &reprojected {
                for (col, &elem) in rows[row].elems.iter().enumerate() {
                    // First row wins, as the scan this replaces did.
                    #[cfg(test)]
                    { self.cost.elem_at_writes += 1; }
                    self.elem_at.entry(elem).or_insert((row as u32, col as u32));
                }
            }
            removed.retain(|elem| !self.elem_at.contains_key(elem));
        } else {
            let was = std::mem::take(&mut self.elem_at);
            for (row, hub) in rows.iter().enumerate() {
                for (col, &elem) in hub.elems.iter().enumerate() {
                    #[cfg(test)]
                    { self.cost.elem_at_writes += 1; }
                    self.elem_at.entry(elem).or_insert((row as u32, col as u32));
                }
            }
            removed.extend(was.keys().filter(|elem| !self.elem_at.contains_key(elem)));
        }
        self.rows = rows;
        self.restored_scroll.retain(|(group, _)| {
            view.state != plx_data::pms::HubState::Ready
                && !self.rows.iter().any(|row| row.group.0 == *group)
        });
        self.projected_generation = Some(view.generation);
        self.stash_removed_continue_watching(view);
        self.prune_keys(&removed, view.generation, cx.focus.current.map(|key| key.elem), &cx.focus.remembered);
    }

    /// Whether every row has a group of its own, which is to say every row is its own hub.
    fn groups_are_distinct(rows: &[HubProjection]) -> bool {
        let mut seen: HashSet<u32> = HashSet::with_capacity(rows.len());
        rows.iter().all(|row| seen.insert(row.group.0))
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
    /// Narrow on purpose. Only the Continue Watching row (the one that animates its landings);
    /// only episodes of a show (a movie has no show, so it keeps the clamp); the match includes
    /// the server (the same rating key and the same show on a friend's server are different
    /// cards); a card that is already keyed does not inherit (it is not new); one old key goes to
    /// one new card, pairs taken in column order (two tiles of one show); and never across a
    /// window that slid (`offset`), where a card leaving is paging, not a replacement.
    fn rebind_shows(
        &mut self,
        hub: &HomeHubIdentity,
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
            if item.rk.is_empty() || self.item_slot(hub, ItemRef::Item { sid: item.sid, rk: &item.rk }).is_some() {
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
                key.identity = HomeItemIdentity::Item { hub: hub.clone(), sid, rk: rk.into() };
                self.rebound.insert(elem);
            }
        }
        self.rebuild_indexes();
    }

    /// **The finished episode's focus goes to the show's next episode when it is already in the
    /// row** (owner rule: "the next-episode tile, else the same index"). A tile the row removed
    /// (a ghost while its landing plays) names an episode; if the Continue Watching row holds
    /// another card of the same show on the same server, that tile is where focus goes.
    /// `rebind_shows` covers the other case, where the next episode is new and inherits the element.
    fn next_episode_of(&self, gone: u32) -> Option<u32> {
        let (_, card) = self.ghost_cards.values().find(|(elem, _)| *elem == gone)?;
        let show = show_of(card)?;
        let row = self.rows.iter().find(|r| r.identity == HomeHubIdentity::ContinueWatching)?;
        row.elems.iter().copied().find(|elem| self.cw_cards.get(elem)
            .is_some_and(|held| held.sid == card.sid && show_of(held) == Some(show)))
    }

    /// The return half of [`Self::rebind_shows`]. A page that was left and comes back is mounted
    /// on the CURRENT catalog before its memory arrives, so a show whose next episode replaced the
    /// one it remembers (the hold on the return from the player lets that land first) holds a
    /// fresh element for the new card while the memory names the old. Hand the remembered element
    /// to the new card, so the tile, and the focus on it, are the same; a fresh key that held that
    /// element takes the displaced one's number (both are fresh). The rows were projected from the
    /// numbers before the swap, so a swap invalidates the projection
    /// ([`Self::invalidate_projection`]) and the next sync projects every row again from the keys. Same rules as `rebind_shows`: the same server and show, a card the
    /// row no longer holds, and not a window that slid.
    fn adopt_shows(&mut self, memory: &HomeMemory, view: HubsView<'_>) {
        if memory.cw_shows.is_empty() { return }
        let Some(hub) = self.rows.iter().position(|r| r.identity == HomeHubIdentity::ContinueWatching)
            .and_then(|row| self.hub(view, row)) else { return };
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
                HomeItemIdentity::Item { hub, sid, rk } if *hub == HomeHubIdentity::ContinueWatching && *sid == item.sid && **rk == *item.rk);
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
        // The elements were swapped between keys, not their identities or places: the indexes
        // stand, and the rows, which list the elements the keys held a moment ago, do not.
        if changed { self.invalidate_projection(); }
    }

    /// Keep the Continue Watching cards the projection just removed (by element, so a later
    /// publication cannot make a ghost show another card) and remember the row's cards for the next.
    fn stash_removed_continue_watching(&mut self, view: HubsView<'_>) {
        let now: HashMap<u32, Arc<PmsMovie>> = self.rows.iter().position(|r| r.identity == HomeHubIdentity::ContinueWatching)
            .and_then(|row| Some((self.hub(view, row)?, &self.rows[row])))
            .map(|(hub, row)| row.elems.iter().copied().zip(hub.items.iter().cloned()).collect())
            .unwrap_or_default();
        for (elem, movie) in std::mem::take(&mut self.cw_cards) {
            if !now.contains_key(&elem) {
                self.ghost_cards.insert(ui_cards::elem_key(&elem), (elem, movie));
            }
        }
        self.cw_cards = now;
        self.cw_offset = self.rows.iter().position(|r| r.identity == HomeHubIdentity::ContinueWatching)
            .and_then(|row| self.hub(view, row)).map_or(0, |hub| hub.offset);
    }

    /// Bound the key tables. A key is only needed while its card is shown, was just shown (so a
    /// focus on a card that rotated out can recover to its row), or is the focus. Volatile keys
    /// (a `Slot` item, an item of an `Ephemeral` hub) carry their generation and can never match
    /// again once their publication is gone, so those go in the next sweep, which runs once
    /// [`KEY_PRUNE_BATCH`] keys have left the page (closing the gaps moves every key behind them,
    /// so a sync that changed a row or two does not pay for it) or the table is over its bound;
    /// stable keys stay until the table outgrows twice the shown cards plus 256, then the oldest
    /// go (elems are minted in order).
    /// An `Ephemeral` group of an older generation is never projected again. A remembered cursor
    /// older than what is retained recovers to the first row (`reconcile`). A Home whose hubs are
    /// stable and whose cards carry rating keys, under the cap, drops nothing.
    ///
    /// Each row's remembered card (`remembered`, the engine's cursor per group) is kept whether or
    /// not the row holds cards now: a row the ring released is a row of placeholders, and the card
    /// the user left in it must still be the card they return to. One key per row.
    fn prune_keys(&mut self, removed: &HashSet<u32>, generation: u32, focus: Option<u32>,
        remembered: &[(GroupId, u32)]) {
        let now = &self.elem_at;
        self.since_prune += removed.len();
        let stale: Vec<usize> = self.groups.iter().enumerate()
            .filter(|(_, key)| matches!(key.identity, HomeHubIdentity::Ephemeral { generation: g, .. } if g != generation))
            .map(|(at, _)| at).collect();
        // The sweep of the item keys is batched (`KEY_PRUNE_BATCH`): a sync that changed a row or
        // two only leaves a handful of keys behind, and closing their gaps moves every key after
        // them, in the table and in the position indexes. It runs when enough have left the page,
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
                    let volatile = match &key.identity {
                        HomeItemIdentity::Slot { .. } => true,
                        HomeItemIdentity::Item { hub, .. } => matches!(hub, HomeHubIdentity::Ephemeral { .. }),
                    };
                    // a placeholder's key is a pure function of its publication: never worth keeping
                    volatile && !shown(key.elem)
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
        // The tables compact in place and the indexes follow the positions they moved: no identity
        // is cloned or hashed again for the entries that stay.
        // (a table shared with the memory is detached only when something goes)
        let moved = if drop.is_empty() { None } else { Compaction::remove(Arc::make_mut(&mut self.items), drop) };
        if let Some(moved) = moved {
            self.item_index.retain(|_, keys| {
                keys.by_rk.retain(|_, held| {
                    held.retain_mut(|(_, at)| moved.follow_in_place(at));
                    !held.is_empty()
                });
                keys.slots.retain(|_, at| moved.follow_in_place(at));
                !keys.is_empty()
            });
        }
        if let Some(moved) = Compaction::remove(&mut self.groups, stale) {
            self.group_index.retain(|_, at| moved.follow_in_place(at));
        }
    }

    fn locate(&self, elem: u32) -> Option<Located> {
        if elem == ACTION_ELEM {
            return Some(Located::Action);
        }
        self.elem_at
            .get(&elem)
            .map(|&(row, col)| Located::Item(row as usize, col as usize))
    }

    fn focused_loc(&self, focus: Option<FocusKey<u32>>) -> Option<Located> {
        focus
            .filter(|k| k.entry == self.entry)
            .and_then(|k| self.locate(k.elem))
    }

    fn focused_grid(&self, focus: Option<FocusKey<u32>>) -> Option<(usize, usize)> {
        match self.focused_loc(focus)? {
            Located::Item(row, col) => Some((row, col)),
            Located::Action => None,
        }
    }

    /// The row whose label band is open (or opening) for `focus`: the focused card's row, else
    /// `fallback`.
    fn band_row(&self, focus: Option<FocusKey<u32>>, fallback: usize) -> usize {
        self.focused_grid(focus).map_or(fallback, |(row, _)| row)
    }

    fn hub<'a>(&self, view: HubsView<'a>, row: usize) -> Option<HubRef<'a>> {
        (row < self.rows.len()).then(|| view.hub(row)).flatten()
    }

    fn item_at<'a>(&self, view: HubsView<'a>, row: usize, col: usize) -> Option<&'a PmsMovie> {
        self.hub(view, row)?.items.get(col).map(|m| &**m)
    }

    fn layout_grid(&mut self) {
        let policy = Some(crate::registry::captions::policy());
        for shelf in &mut self.grid.shelves {
            shelf.set_caption_policy(policy);
        }
        let mut flow = 0.0;
        for shelf in &mut self.grid.shelves {
            shelf.set_base_y(GRID_TOP_Y + flow - self.grid.scroll_y.pos);
            flow += ui_cards::ROW_PITCH_FIXED + shelf.under_band();
        }
    }

    fn update_grid<H: HomeLike>(&mut self, view: HubsView<'_>, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>, t: Tick) {
        let dt = t.dt();
        let focused = self.focused_grid(cx.focus.current);
        let mut shelves = std::mem::take(&mut self.grid.shelves);
        let mut on_screen: Option<(usize, usize)> = focused.map(|(row, _)| (row, row));
        for (row, shelf) in shelves.iter_mut().enumerate() {
            let top = heading_y(shelf.base_y(), shelf.heading_lift());
            let bottom = shelf.base_y() + CARD_H + shelf.under_band();
            let visible = on_axis(top, bottom - top, SCR_H, 0.0);
            if visible {
                on_screen = Some(on_screen.map_or((row, row), |(lo, hi)| (lo.min(row), hi.max(row))));
            }
            let mut src = self.cards(view, row);
            src.paging = visible && focused.is_some_and(|(r, col)|
                r == row && col.saturating_add(ui_cards::PAGE_EDGE_CARDS) >= self.rows[row].elems.len());
            // The shelf skips a row at exact rest with nothing focused, and parks one that has
            // settled once focus left it.
            let want = shelf.on(&ScreenEvent::Tick(t), cx, &src, fx);
            let offset = self.hub(view, row).map_or(0, |hub| hub.offset);
            let wanted = matches!(want, Some(ui_cards::CardEvent::Want(_)));
            if shelf.page_cancel(cx, &src, offset, visible).is_some() {
                if let Some(cmd) = self.hub(view, row).and_then(|hub| hub_page_cmd(&hub,
                    |sid, id, key| HubsCmd::CancelPage { sid, id, key })) {
                    fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(cmd))));
                }
            }
            if let Some(edge) = shelf.page_ask(cx, &src, wanted, offset, visible) {
                let before = edge == ui_cards::PageEdge::Before;
                if let Some(cmd) = self.hub(view, row).and_then(|hub| hub_page_cmd(&hub,
                    |sid, id, key| HubsCmd::Page { sid, id, key, before, seen: view.generation })) {
                    fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(cmd))));
                }
            }
        }
        self.grid.shelves = shelves;
        if !self.ghost_cards.is_empty() && !self.grid.shelves.iter().any(Shelf::landing_pending) {
            self.ghost_cards.clear();
        }
        // The store holds cards for the rows in view and `HOLD_MARGIN` either side (`HoldBand` asks
        // for `HOLD_SLACK` more, once, so a scroll does not re-send the band on every row); the rest
        // keep a descriptor.
        if !self.rows.is_empty() {
            let (lo, hi) = on_screen.unwrap_or((0, 0));
            if let Some(hold) = self.hold.next((lo, hi), self.rows.len()) {
                fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(HubsCmd::Hold { lo: hold.0, hi: hold.1 }))));
            }
        }
        if let Some((row, _)) = focused.filter(|(row, _)| *row < self.rows.len()) {
            self.grid.scroll_target = rest_scroll(row, self.rows.len());
        }
        self.grid
            .scroll_y
            .step(self.grid.scroll_target, K_SCROLL, dt);
        self.layout_grid();
    }

    /// The two screen-specific answers the hold hint needs (`ui::hold_hint`, "Adopting it"): which
    /// SHELF TILE focus is resting on (`None` for the rail, the read-out's action, a
    /// covered page — a menu or modal is up — or the plaintext question), and whether everything
    /// under it has stopped moving. The press clock is passed straight through.
    fn hint_input<H: HomeLike>(&self, cx: &Cx<'_, H>) -> HintInput {
        let tile = cx.focus.current.filter(|key| key.entry == self.entry);
        let focused = tile.and_then(|key| self.focused_grid(Some(key)).map(|at| (key.elem, at)));
        let Some((elem, (row, col))) = focused.filter(|_| !self.covered && !self.plaintext_alert.is_open())
        else {
            return HintInput::default();
        };
        let count = self.rows.get(row).map_or(0, |r| r.elems.len());
        let glide = self
            .grid
            .shelves
            .get(row)
            .map_or(0.0, |shelf| shelf.settle_lag(count, col));
        // The screenshot pipeline pins every free-running, time-driven animation (`stillclock`,
        // `motion::phase_clocks_held`): a hint that stands up 1.5 s after a scene settles is one,
        // and would put itself into every documentation figure that rests on a card. A real hold
        // is input, not a clock, so it is not pinned.
        let settled = !plx_machine::motion::phase_clocks_held()
            && glide.abs() < HINT_REST_PX
            && (self.grid.scroll_y.pos - self.grid.scroll_target).abs() < HINT_REST_PX;
        HintInput::new(Some(elem), settled, cx.press.held_ms)
    }

    fn tick<H: HomeLike>(&mut self, t: Tick, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        let dt = t.dt();
        self.sync_catalog(cx);
        let view = H::hubs(cx);
        // Arrival: the first Continue Watching card once there is one, unless the reader chose
        // the rail; with nothing in progress, the rail's Home item.
        let cards_landed = !self.rows.is_empty();
        let on_action = matches!(self.focused_loc(cx.focus.current), Some(Located::Action));
        if cards_landed
            && !self.cards_landed
            && !self.strip_chosen
            && cx
                .focus
                .current
                .is_none_or(|key| on_action || key.elem >= plx_ui::dispatch::STRIP_BASE)
        {
            self.reseat(FocusTarget::FirstInGroup(self.rows[0].group), cx, fx);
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
        self.update_grid(view, cx, fx, t);
        let grid_item = self
            .focused_grid(cx.focus.current)
            .and_then(|(r, c)| self.item_at(view, r, c));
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
        self.cards_landed = !self.rows.is_empty();
        fx.push(Fx::Deliver(
            MachineId::Instance(self.instance),
            Delivery::Screen(ScreenEvent::Enter(Enter::Fresh { focus })),
        ));
    }

    fn emit_item_menu<H: HomeLike>(&self, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) -> Handled {
        let Some((row, col)) = self.focused_grid(cx.focus.current) else {
            return Handled::No;
        };
        let Some(item) = self.item_at(H::hubs(cx), row, col) else {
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
                let target = match self.rows.first() {
                    Some(row) => FocusTarget::FirstInGroup(row.group),
                    None => FocusTarget::Elem(FocusKey { entry: self.entry, elem: STRIP_HOME_ELEM }),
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
            Located::Item(row, col) => {
                let Some(item) = self.item_at(view, row, col) else {
                    return;
                };
                if self
                    .rows
                    .get(row)
                    .is_some_and(|h| h.identity == HomeHubIdentity::ContinueWatching)
                    && plx_media::route::deck_press().press_plays()
                {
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
        plx_ui::profile::phase("hm.grid", || self.draw_grid(f, view, p));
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

    /// Whether shelf `row` overlaps the screen vertically. The shelf spans from its heading's
    /// line — ABOVE the cards — to the bottom of its label band. Culling by the card rect alone
    /// left a heading already on screen undrawn until the first card pixel crossed the bottom
    /// edge, so it popped in mid-scroll.
    fn shelf_on_screen(&self, row: usize) -> bool {
        let base_y = self.grid.base_y(row);
        let top = heading_y(base_y, self.grid.lift(row));
        let bottom = base_y + CARD_H + self.grid.under_band(row);
        on_axis(top, bottom - top, SCR_H, 0.0)
    }

    fn draw_grid<H: HomeLike>(&self, f: &DrawFrame<'_, '_, H>, view: HubsView<'_>, p: Painter) {
        for row in 0..self.rows.len() {
            let Some(hub) = self.hub(view, row) else {
                continue;
            };
            if !self.shelf_on_screen(row) {
                continue;
            }
            let row_y = self.grid.base_y(row);
            // The heading rides the page under the chrome, which stays: it fades by where it is
            // DRAWN (`scroll_chrome`'s clearance, at the place the lift leaves it) and is gone
            // before it reaches the chip, so no ink of it ever stands over the chip's rows. The
            // focused row's heading rests whole: its drawn place is clear of the ramp.
            let alpha = plx_ui::scroll_chrome::clearance_under_shown_chrome(heading_y(row_y, self.grid.lift(row)));
            ui_cards::draw_heading(
                p.alpha(alpha),
                hub.title,
                hub.source,
                MARGIN_X,
                heading_y(row_y, self.grid.lift(row)),
                f32::INFINITY,
                f.measure,
            );
            if let Some(shelf) = self.grid.shelves.get(row) {
                if shelf.has_ghosts() {
                    shelf.paint_ghosts(f, p, &self.ghost_source(shelf), self.section(row));
                }
                shelf.paint_resting(f, p, &self.cards(view, row), self.section(row));
            }
        }
        // The focused tile after every row, so its glow overlaps the neighbouring rows.
        if let Some((row, _)) = self.focused_grid(f.focus.current) {
            if let (Some(shelf), Some(_)) = (self.grid.shelves.get(row), self.hub(view, row)) {
                shelf.paint_focused(f, p, &self.cards(view, row), self.section(row));
            }
        }
    }

    /// Where row `row`'s tiles are drawn: the top of the tile (screen space), clipped under the top bar.
    fn section(&self, row: usize) -> SectionFrame {
        SectionFrame {
            y: self.grid.base_y(row) + CARD_DY,
            clip: Rect::new(0.0, plx_ui::widgets::TOP_BAR_BOTTOM, SCR_W, SCR_H - plx_ui::widgets::TOP_BAR_BOTTOM),
            // what stands under this row's caption is the next shelf's heading, as it is drawn
            below_rise: self.grid.lift(row + 1),
        }
    }

    /// The cards `shelf`'s landing is fading out, in the order it names them.
    fn ghost_source(&self, shelf: &Shelf) -> GhostCards<'_> {
        GhostCards { cards: shelf.ghost_keys().map(|key| self.ghost_cards.get(&key)).collect() }
    }

    /// Row `row`'s cards as `cards::Shelf` reads them.
    fn cards<'a>(&'a self, view: HubsView<'a>, row: usize) -> HomeCards<'a> {
        HomeCards { paging: false, home: self, view, row, hover: Hover::Focus }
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
        let focus = f.focus.current;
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
        let focused_row = self.focused_grid(focus).map(|(row, _)| row);
        for row_index in 0..self.rows.len() {
            // Keep the whole focused row hoverable while vertical reveal is in flight.
            // Other partially visible rows must not steal focus as they pass the pointer.
            let row_focused = focused_row == Some(row_index);
            // A row off screen has nothing to hit; only the focused one keeps its stops.
            if !row_focused && !self.shelf_on_screen(row_index) {
                continue;
            }
            // Every tile of the row shares one y, so one answer says whether a pointer passing
            // over the row may take its focus: its posters stand clear of the top margin and
            // their upper part clears the bottom one ([`POINTER_REACH`]), which is what the shelf
            // below the focused one is at rest.
            let rest = Rect::new(0.0, self.grid.base_y(row_index) + CARD_DY, CARD_W, CARD_H)
                .scaled(RowStyle::HOME.focus_scale);
            let pointable = rest.y >= 40.0 && rest.y + rest.h * POINTER_REACH <= SCR_H - 20.0;
            let src = HomeCards {
                hover: if pointable || row_focused { Hover::Focus } else { Hover::OnlyIfFocused },
                ..self.cards(view, row_index)
            };
            if let Some(shelf) = self.grid.shelves.get(row_index) {
                shelf.record_stops(f, f.painter, &src, self.section(row_index));
            }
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
            Located::Item(row, col) => self.item_at(view, row, col),
        }
    }

    pub fn grid_position<H: HomeLike>(
        &self,
        focus: Option<FocusKey<u32>>,
        _cx: &Cx<'_, H>,
    ) -> Option<(usize, usize)> {
        self.focused_grid(focus)
    }

    /// Every card's pop as the draw paints it, shelf by shelf (`focus` the engine's focus): what a route test
    /// reads to say a card the focus has left is at EXACT rest (see `World::card_pops`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn probe_card_pops(&self, focus: Option<FocusKey<u32>>) -> Vec<Vec<f32>> {
        let at = self.focused_grid(focus);
        self.rows.iter().enumerate().map(|(row, projection)| {
            let col = at.filter(|&(r, _)| r == row).map(|(_, c)| c);
            let Some(shelf) = self.grid.shelves.get(row) else { return Vec::new() };
            (0..projection.elems.len()).map(|i| shelf.drawn_pop(i, col)).collect()
        }).collect()
    }

    /// Is a shelf of cards on the page, rather than the read-out?
    pub fn has_cards(&self) -> bool {
        !self.rows.is_empty()
    }

    pub fn focused_rect<H: HomeLike>(
        &self,
        focus: Option<FocusKey<u32>>,
        cx: &Cx<'_, H>,
        at: At,
    ) -> Option<Rect> {
        let key = focus.filter(|k| k.entry == self.entry)?;
        self.focused_grid(Some(key))?;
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
        let Some((row, _)) = self.focused_grid(Some(key)) else {
            return;
        };
        let view = H::hubs(f.cx);
        let p = f.painter.alpha(f.page_alpha);
        let cut = plx_ui::widgets::TOP_BAR_BOTTOM;
        let _clip = f.clip(p, Rect::new(0.0, cut, SCR_W, SCR_H - cut));
        if let Some(shelf) = self.grid.shelves.get(row) {
            shelf.redraw_focused(f, p, &self.cards(view, row), self.section(row), Some(key));
        }
    }

    pub fn dev_focus_key<H: HomeLike>(
        &self,
        row: usize,
        col: usize,
        _cx: &Cx<'_, H>,
    ) -> Option<FocusKey<u32>> {
        Some(FocusKey {
            entry: self.entry,
            elem: *self.rows.get(row)?.elems.get(col)?,
        })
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
        let Self { entry: _, instance: _, groups: _, items: _, next_group: _, next_elem: _,
            // `elem_at` is derived from `rows`, which the census already covers via its elems.
            // `item_index` / `group_index` are caches of `items` / `groups`, which are covered.
            rows: _, elem_at: _, item_index: _, group_index: _, projected_generation: _, cw_cards: _, cw_offset: _, rebound: _, ghost_cards: _, restored_scroll: _, restore_reveal: _, hold: _, since_prune: _, #[cfg(test)] cost: _,
            covered: _, cards_landed: _, strip_chosen: _, status_ms: _, backdrop: _, grid: _,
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
            .u32(self.next_group)
            .u32(self.next_elem)
            .seq(self.groups.len());
        for key in &self.groups {
            write_hub_identity(&key.identity, c);
            c.u32(key.group);
        }
        c.seq(self.items.len());
        for key in self.items.iter() {
            write_item_identity(&key.identity, c);
            c.u32(key.elem).u32(key.last_row).u32(key.last_col);
        }
        c.option(self.projected_generation, |c, generation| { c.u32(generation); });
        c.f32(self.grid.scroll_y.pos).f32(self.grid.scroll_y.vel)
            .f32(self.grid.scroll_target).seq(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            write_hub_identity(&row.identity, c);
            c.u32(row.group.0).seq(row.elems.len());
            for elem in &row.elems { c.u32(*elem); }
            // a row with no shelf yet (the grid trails the rows by a sync) hashes as a resting one
            match self.grid.shelves.get(index) {
                Some(shelf) => shelf.write(c),
                None => Shelf::new(self.entry, &RowStyle::HOME).write(c),
            }
        }
        c.seq(self.restored_scroll.len());
        for &(group, scroll) in &self.restored_scroll { c.u32(group).f32(scroll); }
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
        let band_row = self.band_row(cx.focus.current, 0);
        for (row, projection) in self.rows.iter().enumerate() {
            let top = GRID_TOP_Y + shelf_top_settled(row, band_row) - self.grid.scroll_target;
            out.push(GroupSpec {
                id: projection.group,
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
                    top + CARD_DY,
                    SCR_W - 2.0 * MARGIN_X,
                    CARD_H + band_h(),
                ),
                len: projection.elems.len(),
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
            Located::Item(row, _) => self.rows.get(row).map(|r| r.group),
        }
    }

    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, _cx: &Cx<'_, H>) -> Step<u32> {
        if let Some(step) = self.plaintext_alert.neighbour(key, dir) {
            return step;
        }
        let next = match self.locate(key.elem) {
            Some(Located::Item(row, col)) => match dir {
                Dir::Left if col > 0 => self
                    .rows
                    .get(row)
                    .and_then(|r| r.elems.get(col - 1))
                    .copied(),
                Dir::Right => self
                    .rows
                    .get(row)
                    .and_then(|r| r.elems.get(col + 1))
                    .copied(),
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
            Located::Item(row, _) => {
                let shelf = self.grid.shelves.get(row)?;
                if matches!(at, At::Drawn) {
                    return shelf.place(cx, &self.cards(view, row), key, self.section(row), At::Drawn);
                }
                // Where it will settle.
                let col = self.item_col(row, *key)?;
                let focus_row = self
                    .focused_grid(cx.focus.current)
                    .map(|(r, _)| r)
                    .unwrap_or(row);
                let y = GRID_TOP_Y + shelf_top_settled(row, focus_row) - self.grid.scroll_target;
                let base = Rect::new(
                    card_x(col, self.grid.scroll_x(row)),
                    y + CARD_DY,
                    CARD_W,
                    CARD_H,
                );
                let scale = if self.focused_grid(cx.focus.current) == Some((row, col)) {
                    RowStyle::HOME.focus_scale
                } else {
                    1.0
                };
                Some(Placed {
                    rect: base.scaled(scale),
                    rest_rect: base.scaled(RowStyle::HOME.focus_scale),
                    clip: self.section(row).clip,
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
            let hub_identity = match &saved.identity {
                HomeItemIdentity::Item { hub, .. } | HomeItemIdentity::Slot { hub, .. } => hub,
            };
            if let Some(row) = self.rows.iter().find(|r| &r.identity == hub_identity)
                .or_else(|| self.rows.get((saved.last_row as usize).min(self.rows.len().saturating_sub(1)))) {
                let col = (saved.last_col as usize).min(row.elems.len().saturating_sub(1));
                if let Some(&elem) = row.elems.get(col) {
                    return FocusKey {
                        entry: want.entry,
                        elem,
                    };
                }
            }
        }
        self.rows
            .iter()
            .find_map(|r| r.elems.first().copied())
            .map(|elem| FocusKey {
                entry: want.entry,
                elem,
            })
            .unwrap_or(FocusKey {
                entry: want.entry,
                elem: ACTION_ELEM,
            })
    }

    fn seat(&self, group: GroupId, from: Placed, _cx: &Cx<'_, H>) -> FocusKey<u32> {
        if let Some(key) = self.plaintext_alert.seat(group, self.entry) {
            return key;
        }
        if group == ACTION_GROUP {
            return FocusKey {
                entry: self.entry,
                elem: ACTION_ELEM,
            };
        }
        let Some((row_index, row)) = self.rows.iter().enumerate().find(|(_, r)| r.group == group)
        else {
            return FocusKey {
                entry: self.entry,
                elem: ACTION_ELEM,
            };
        };
        let col = ui_cards::column_near_x(
            from.rect.cx(),
            MARGIN_X,
            CARD_W + GAP,
            CARD_W,
            self.grid.scroll_x(row_index),
            row.elems.len(),
            from.index.unwrap_or(0) as usize,
        );
        FocusKey {
            entry: self.entry,
            elem: row.elems.get(col).copied().unwrap_or(ACTION_ELEM),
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
        let row = self.rows.iter().position(|r| r.identity == HomeHubIdentity::ContinueWatching);
        HomeProbe {
            cw_elems: row.map(|row| self.rows[row].elems.clone()).unwrap_or_default(),
            animating: row.is_some_and(|row| self.grid.shelves[row].landing_pending() || self.grid.shelves[row].has_ghosts()),
        }
    }
}

impl HomeScreen {
    /// The column of `elem` in row `row`.
    fn item_col(&self, row: usize, elem: u32) -> Option<usize> {
        self.elem_at.get(&elem).filter(|&&(r, _)| r as usize == row).map(|&(_, c)| c as usize)
    }

    /// Tell every row's shelf what moved (`FocusMoved`): it keeps no focus of its own and reads
    /// the engine's at the next tick. Presses and holds are NOT routed through it; they stay the
    /// page's own `activate` and `emit_item_menu`, on the element the engine holds.
    fn feed_shelves<H: HomeLike>(&mut self, ev: &ScreenEvent<H>, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        let view = H::hubs(cx);
        let mut shelves = std::mem::take(&mut self.grid.shelves);
        for (row, shelf) in shelves.iter_mut().enumerate() {
            shelf.on(ev, cx, &self.cards(view, row), fx);
        }
        self.grid.shelves = shelves;
    }

    fn cancel_row_page<H: HomeLike>(&mut self, row: usize, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) {
        let requested = self.grid.shelves.get(row).is_some_and(ui_cards::Shelf::has_page_request);
        if let Some(shelf) = self.grid.shelves.get_mut(row) { shelf.reset_page_requests(); shelf.drop_page_flight(); }
        if !requested { return; }
        if let Some(hub) = self.hub(H::hubs(cx), row).filter(|hub| hub.more || hub.offset > 0) {
            if let Some(cmd) = hub_page_cmd(&hub, |sid, id, key| HubsCmd::CancelPage { sid, id, key }) {
                fx.push(Fx::App(AppFx::Store(StoreId::Hubs, StoreCmd::Hubs(cmd))));
            }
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
                self.cards_landed = !self.rows.is_empty();
                Handled::Yes
            }
            ScreenEvent::Enter(_) => {
                self.sync_catalog(cx);
                fx.invalidate(Provenance::Nav);
                Handled::Yes
            }
            ScreenEvent::Cover => {
                for row in 0..self.rows.len() { self.cancel_row_page(row, cx, fx); }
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
                for shelf in &mut self.grid.shelves { shelf.reset_page_requests(); }
                self.projected_generation = None;
                self.sync_catalog(cx);
                fx.invalidate(Provenance::Landing(fx.from()));
                Handled::Yes
            }
            ScreenEvent::FocusMoved { from, to, by } => {
                if let Some((row, _)) = self.focused_grid(*from) {
                    if self.focused_grid(Some(*to)).is_none_or(|(next, _)| next != row) {
                        self.cancel_row_page(row, cx, fx);
                    } else if let Some(shelf) = self.grid.shelves.get_mut(row) {
                        // A page the store gave up on leaves no landing to clear the latch.
                        shelf.reset_page_requests();
                    }
                }
                self.feed_shelves(ev, cx, fx);
                let to_loc = self.locate(to.elem);
                if matches!(by, By::Restore) && self.restore_reveal {
                    // A restored page opens at its saved region.
                    self.restore_reveal = false;
                    if let Some(Located::Item(row, col)) = to_loc {
                        // The saved viewport is a preference, not an assertion about today's
                        // catalog order. Rest the reconciled item's shelf before first draw.
                        if let (Some(shelf), Some(hub)) =
                            (self.grid.shelves.get_mut(row), self.rows.get(row))
                        {
                            let count = hub.elems.len();
                            let scroll = ui_cards::scroll_into_view(shelf.scroll(), col, count,
                                CARD_W, GAP, SCR_W - 2.0 * MARGIN_X);
                            shelf.restore_scroll(scroll, count);
                        }
                        self.grid.scroll_target = rest_scroll(row, self.rows.len());
                        self.grid.scroll_y.jump(self.grid.scroll_target);
                    }
                    self.layout_grid();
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
                if let Some((row, _)) = self.focused_grid(cx.focus.current) {
                    if let Some(shelf) = self.grid.shelves.get_mut(row) { shelf.reset_page_requests(); }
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
        self.focused_grid(Some(key))?;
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
            groups: self.groups.clone(),
            items: Arc::clone(&self.items),
            next_group: self.next_group,
            next_elem: self.next_elem,
            strip_chosen: self.strip_chosen,
            scroll_y: self.grid.scroll_y.pos,
            row_scroll: self.rows.iter().enumerate()
                .map(|(index, row)| (row.group.0, self.grid.scroll_x(index)))
                .chain(self.restored_scroll.iter().copied()).collect(),
            // Column order: a hash map's order would make two memories of one page differ.
            cw_shows: self.rows.iter().find(|r| r.identity == HomeHubIdentity::ContinueWatching)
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

fn write_hub_identity(identity: &HomeHubIdentity, c: &mut Canon) {
    match identity {
        HomeHubIdentity::ContinueWatching => {
            c.u32(0);
        }
        HomeHubIdentity::Identifier { sid, id, key } => {
            c.u32(1).u32(u32::from(sid.raw())).str(id).str(key);
        }
        HomeHubIdentity::Key { sid, key } => {
            c.u32(2).u32(u32::from(sid.raw())).str(key);
        }
        HomeHubIdentity::Ephemeral {
            generation,
            ordinal,
        } => {
            c.u32(3).u32(*generation).u32(*ordinal);
        }
    }
}

fn write_item_identity(identity: &HomeItemIdentity, c: &mut Canon) {
    match identity {
        HomeItemIdentity::Item { hub, sid, rk } => {
            c.u32(0);
            write_hub_identity(hub, c);
            c.u32(u32::from(sid.raw())).str(rk);
        }
        HomeItemIdentity::Slot {
            hub,
            generation,
            ordinal,
        } => {
            c.u32(1);
            write_hub_identity(hub, c);
            c.u32(*generation).u32(*ordinal);
        }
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
/// How far the focused band carries the rows below it down.
fn band_open() -> f32 {
    ui_cards::band_open_for(band_h())
}
/// **The scroll a focused shelf RESTS at: the Library's rest rule** (`poster_grid::rest_scroll`,
/// `ui_cards::grid_rest_scroll`): the shelf's top comes to `GRID_TOP_Y`, the first shelf's own
/// resting line, and the document's end holds the last shelves lower. Every shelf above it has
/// scrolled off, so no heading but the focused one stands in the top band.
///
/// It was the NEAREST scroll that showed the focused shelf with its caption band open
/// (`ui_cards::reveal` between a `lo` and the shelf's top): Down came to rest at `lo`, which is
/// the caption's reach short of the bottom margin, so the focused shelf's y followed the Under
/// posters band (531 / 563 / 603 for 112 / 80 / 0) and the heading of the shelf above rested at
/// 22 / 54 / 94 with it, under the account chip at the two smaller bands, while Up came to rest at
/// the shelf's top. A rest that depends on the band and on the direction of the last move is not a
/// rest a heading can be kept out of the chrome by.
fn rest_scroll(row: usize, rows: usize) -> f32 {
    ui_cards::grid_rest_scroll(row, ui_cards::ROW_PITCH_FIXED + ui_cards::LABEL_BAND_COLLAPSED, 0.0, grid_max_scroll(rows))
}
fn grid_max_scroll(rows: usize) -> f32 {
    let n = rows.max(1);
    let h = ui_cards::settled_top_for(n, Some(n - 1), ui_cards::ROW_PITCH_FIXED, band_open());
    (h - (SCR_H - CONTENT_Y) + 60.0).max(0.0)
}
fn shelf_top_settled(row: usize, focus_row: usize) -> f32 {
    ui_cards::settled_top_for(row, Some(focus_row), ui_cards::ROW_PITCH_FIXED, band_open())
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

/// One row's cards, as `cards::Shelf` reads them: the published hub's items under the elements
/// the page interned for them. The screen keeps the heading, the vertical flow, the focus groups
/// and every press action.
struct HomeCards<'a> {
    home: &'a HomeScreen,
    view: HubsView<'a>,
    row: usize,
    /// How the row's stops treat a passing pointer (one answer for the row, it shares one y).
    hover: Hover,
    paging: bool,
}

impl<'a> HomeCards<'a> {
    fn item(&self, i: usize) -> Option<&'a PmsMovie> {
        self.home.item_at(self.view, self.row, i)
    }
}

impl<H: HomeLike> CardSource<H> for HomeCards<'_> {
    fn more(&self) -> bool {
        self.paging && self.home.hub(self.view, self.row).is_some_and(|hub| hub.more)
    }
    fn page_epoch(&self) -> u32 {
        self.home.hub(self.view, self.row).map_or(0, |hub| hub.epoch)
    }
    /// The rows change only when a publication is projected.
    fn revision(&self) -> Option<u64> {
        self.home.projected_generation.map(u64::from)
    }
    /// The placeholder rule is not the paging rule: a row that continues shows it whether or not
    /// focus is near the edge that asks.
    fn more_after(&self) -> bool {
        self.home.hub(self.view, self.row).is_some_and(|hub| hub.more)
    }
    fn more_before(&self) -> bool {
        self.home.hub(self.view, self.row).is_some_and(|hub| hub.offset > 0)
    }
    fn len(&self) -> usize {
        self.home.rows.get(self.row).map_or(0, |r| r.elems.len())
    }

    /// The window's server offset plus the card's place in it.
    fn global(&self, i: usize) -> usize {
        self.home.hub(self.view, self.row).map_or(0, |hub| hub.offset) + i
    }

    fn elem(&self, i: usize) -> u32 {
        self.home.rows.get(self.row).and_then(|r| r.elems.get(i)).copied().unwrap_or_default()
    }

    fn index_of(&self, e: &u32) -> Option<usize> {
        self.home.item_col(self.row, *e)
    }


    fn art(&self, i: usize) -> Art<'_> {
        Art::Poster(self.item(i).map(tile_facts::of))
    }

    fn label(&self, i: usize) -> ui_cards::TileLabel {
        let Some(item) = self.item(i) else { return ui_cards::TileLabel::default() };
        let deck = self.home.rows[self.row].identity == HomeHubIdentity::ContinueWatching;
        crate::registry::captions::shelf_label(&crate::registry::captions::policy(), item, deck)
    }

    fn progress(&self, i: usize) -> Option<f32> {
        self.item(i).and_then(PmsMovie::resume_frac)
    }

    /// A card has landed once it has a rating key; the ring's placeholder slot is an empty movie.
    fn loaded(&self, i: usize) -> bool {
        self.item(i).is_some_and(|item| !item.rk.is_empty())
    }

    fn hover(&self, _i: usize) -> Hover {
        self.hover
    }
}
