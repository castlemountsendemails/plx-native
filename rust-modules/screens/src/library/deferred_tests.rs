//! Ports of the legacy deferred-transaction assertions through the owned screen and store.
use super::*;
use plx_data::stores::browse::QueryEdit;
use plx_ui::fixture::{FixtureArg, FixtureMeasure};
use plx_machine::machine::{Host, InputOwner, Stamped, Tick};

struct TestHost;

#[derive(Clone, Copy)]
struct Views<'a> {
    listing: plx_data::stores::browse::ListingView<'a>,
    directory: plx_data::stores::browse::DirectoryView<'a>,
    hubs: plx_data::stores::browse::HubsView<'a>,
}
impl Host for TestHost {
    type Arg = FixtureArg;
    type Fx = AppFx;
    type Msg = AppMsg;
    type Elem = u32;
    type Views<'a> = Views<'a>;
    type Init = FixtureArg;
    type Memory = PageMemory;
}
impl LibraryLike for TestHost {
    fn listing<'a>(cx: &Cx<'a, Self>) -> plx_data::stores::browse::ListingView<'a> {
        cx.views.listing
    }
    fn directory<'a>(cx: &Cx<'a, Self>) -> plx_data::stores::browse::DirectoryView<'a> {
        cx.views.directory
    }
    fn section_hubs<'a>(cx: &Cx<'a, Self>) -> plx_data::stores::browse::HubsView<'a> {
        cx.views.hubs
    }
}
struct Fixture {
    stores: plx_data::stores::Stores,
    listing: plx_data::stores::browse::ListingSnapshot,
    directory: plx_data::stores::browse::DirectorySnapshot,
    hubs: plx_data::stores::browse::HubsSnapshot,
    sids: [plx_plex::plex::ServerId; 2],
    _session: plx_plex::plex::session::TempSession,
}
impl Fixture {
    fn new() -> Self {
        let session = plx_plex::plex::session::TempSession::new("library-deferred-ports");
        session.watching("u-library-deferred-ports");
        plx_plex::plex::reset_servers_for_test();
        let own =
            plx_plex::plex::register_for_test("deferred-own", "127.0.0.1", 9, "synthetic", "fixture");
        let shared = plx_plex::plex::register_for_test(
            "deferred-shared",
            "127.0.0.1",
            10,
            "synthetic",
            "fixture",
        );
        let mut fixture = Self {
            stores: plx_data::stores::Stores::default(),
            listing: plx_data::stores::browse::ListingSnapshot::empty_for_test(),
            directory: Default::default(),
            hubs: plx_data::stores::browse::HubsSnapshot::empty_for_test(),
            sids: [own, shared],
            _session: session,
        };
        fixture.rebuild();
        fixture
    }
    fn rebuild(&mut self) {
        self.stores.browse_run(BrowseCmd::Reset);
        self.stores.browse.borrow_mut().seed_registered_table_for_test(self.sids);
        self.stores.capture_browse(&mut self.directory);
        self.stores.browse_run(BrowseCmd::SetCur(0));
        self.stores.browse.borrow_mut().seed_items_for_test(12);
        self.capture();
        assert_eq!(self.directory.view().current(), Some(0));
    }
    fn capture(&mut self) {
        let publication = self.stores.capture_browse(&mut self.directory);
        self.listing = publication.listing;
        self.hubs = publication.section_hubs;
    }
    fn cx(&self) -> Cx<'_, TestHost> {
        Cx {
            views: Views {
                listing: self.listing.view(),
                directory: self.directory.view(),
                hubs: self.hubs.view(),
            },
            tick: Tick::default(),
            measure: &FixtureMeasure,
            focus: Default::default(),
            press: Default::default(),
            owner: InputOwner::Entry(EntryId(81)),
        }
    }
    fn screen(&self) -> LibraryScreen {
        let mut page = LibraryScreen::new(EntryId(81), InstanceId(19), SecKind::Movie);
        page.sync(&self.cx());
        page
    }
    fn address(&self, index: usize) -> SectionAddress {
        let view = self.directory.view();
        let section = &view.sections()[index];
        SectionAddress {
            epoch: view.epoch().unwrap(),
            sid: section.sid.unwrap(),
            section: section.key,
        }
    }
    fn step(
        &self,
        page: &mut LibraryScreen,
        event: ScreenEvent<TestHost>,
    ) -> Vec<Stamped<TestHost>> {
        let mut out = Vec::new();
        let mut present = plx_machine::present::Present::new();
        page.step(
            &event,
            &self.cx(),
            &mut Effects::new(&mut out, MachineId::Instance(InstanceId(19)), &mut present),
        );
        out
    }
    /// The rail's choice as the application performs it: the store moves to the library, then the
    /// page enters it. Returns what the store answered to the commands the page raised.
    fn choose_on_the_rail(&mut self, page: &mut LibraryScreen, index: usize) -> Vec<bool> {
        self.stores.browse_run(BrowseCmd::SetCur(index));
        self.stores.browse.borrow_mut().seed_items_for_test(12);
        self.capture();
        let kind = self.directory.view().sections()[index].kind;
        let out = self.step(page, ScreenEvent::App(AppMsg::Library(LibraryCmd::Enter(kind))));
        let results = apply(&mut self.stores, self.directory.view(), out);
        self.capture();
        results
    }
    fn flush(&mut self, page: &mut LibraryScreen) -> Vec<bool> {
        let out = self.step(
            page,
            ScreenEvent::WillLeave(plx_machine::machine::Leave::Deeper),
        );
        let directory = self.directory.view();
        let results = apply(&mut self.stores, directory, out);
        self.capture();
        assert!(
            page.pending.grid().is_none(),
            "leaving drains the queued edit"
        );
        results
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        plx_plex::plex::reset_servers_for_test();
    }
}
fn apply(
    stores: &mut plx_data::stores::Stores,
    directory: plx_data::stores::browse::DirectoryView<'_>,
    out: Vec<Stamped<TestHost>>,
) -> Vec<bool> {
    // Pump the real synchronous StoreCmd drain; no asynchronous worker is needed to grade
    // selection/query acceptance. The retained fixture views refresh only after this drain.
    // Only `Browse` ever actually flows through this fixture's screen, but the match stays
    // exhaustive over every store rather than silently dropping a command a future test adds.
    out.into_iter()
        .filter_map(|effect| match effect.fx {
            Fx::App(AppFx::Store(_, StoreCmd::Browse(command))) => {
                Some(stores.browse_run(command))
            }
            Fx::App(AppFx::Store(_, StoreCmd::Hubs(command))) => {
                Some(stores.hubs.run(command).changed)
            }
            Fx::App(AppFx::Store(_, StoreCmd::Metadata(command))) => {
                Some(stores.metadata.run(command))
            }
            Fx::App(AppFx::Store(_, StoreCmd::Person(command))) => {
                Some(stores.person.run(command))
            }
            Fx::App(AppFx::Store(_, StoreCmd::Search(command))) => {
                Some(stores.search_run(command, directory))
            }
            Fx::App(AppFx::Store(_, StoreCmd::ViewState(command))) => {
                Some(stores.viewstate_run(command, directory))
            }
            _ => None,
        })
        .collect()
}
fn back() -> ScreenEvent<TestHost> {
    ScreenEvent::Input(plx_machine::machine::InputEvent {
        at: Tick::default(),
        source: plx_machine::machine::Source::Script,
        kind: InputKind::Key {
            key: Key::Back,
            sym: 0,
            wcode: 0,
            edge: Edge::Down,
            at_edge: false,
        },
    })
}

#[test]
fn a_queued_grid_edit_never_reaches_the_library_chosen_on_the_rail() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    let original = page.filter_active(&fixture.cx());
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: fixture.address(0),
            edit: QueryEdit::Unwatched(true),
        }),
    );
    assert_ne!(page.filter_active(&fixture.cx()), original);
    assert_eq!(
        fixture.choose_on_the_rail(&mut page, 2),
        vec![false],
        "the edit was addressed to the library that was left"
    );
    assert!(page.pending.grid().is_none());
    assert_eq!(page.view_section(&fixture.cx()), Some(2));
    assert_eq!(page.filter_active(&fixture.cx()), original);
    assert!(fixture.flush(&mut page).is_empty());
    assert_eq!(fixture.directory.view().current(), Some(2));
    assert!(
        !fixture.listing.view().unwatched(),
        "discarded grid work cannot alter the arriving query"
    );
}

#[test]
fn a_grid_edit_made_while_the_chosen_library_fades_in_commits_to_it() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    assert!(fixture.choose_on_the_rail(&mut page, 2).is_empty());
    assert!(page.page_fade.is_swapping(), "premise: the chosen library is still fading in");
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: fixture.address(2),
            edit: QueryEdit::Unwatched(true),
        }),
    );
    assert_eq!(fixture.flush(&mut page), vec![true]);
    assert_eq!(fixture.directory.view().current(), Some(2));
    assert!(fixture.listing.view().unwatched());
}

#[test]
fn a_target_that_moves_after_the_press_is_refused_at_the_store_drain() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    let old = fixture.address(0);
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: old,
            edit: QueryEdit::Unwatched(true),
        }),
    );
    fixture.stores.browse_run(BrowseCmd::SetCur(2));
    fixture.stores.browse.borrow_mut().seed_items_for_test(12);
    fixture.capture();
    assert_eq!(fixture.directory.view().current(), Some(2));
    assert_eq!(
        old.epoch,
        fixture.address(2).epoch,
        "the target guard, not epoch refusal, must protect this case"
    );
    assert_ne!(old.sid, fixture.address(2).sid);
    let query = fixture.listing.view().id().unwrap().query;
    assert_eq!(fixture.flush(&mut page), vec![false]);
    assert_eq!(fixture.directory.view().current(), Some(2));
    assert_eq!(fixture.listing.view().id().unwrap().query, query);
    assert!(!fixture.listing.view().unwatched());
}

#[test]
fn foreign_grid_targets_neither_relabel_chips_nor_mutate_the_current_query() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    for index in [1, 2] {
        let mut page = fixture.screen();
        let before = page.filter_active(&fixture.cx());
        let query = fixture.listing.view().id().unwrap().query;
        fixture.step(
            &mut page,
            ScreenEvent::App(AppMsg::LibraryEdit {
                target: fixture.address(index),
                edit: QueryEdit::Unwatched(true),
            }),
        );
        assert_eq!(page.filter_active(&fixture.cx()), before);
        assert_eq!(fixture.flush(&mut page), vec![false]);
        assert!(!fixture.listing.view().unwatched());
        assert_eq!(fixture.listing.view().id().unwrap().query, query);
        assert_eq!(fixture.directory.view().current(), Some(0));
    }
}

#[test]
fn queued_grid_epoch_is_refused_even_when_the_section_identity_still_matches() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: fixture.address(0),
            edit: QueryEdit::Unwatched(true),
        }),
    );
    assert_eq!(fixture.flush(&mut page), vec![true]);
    assert!(
        fixture.listing.view().unwatched(),
        "positive control must reach the real query"
    );
    fixture.rebuild();
    let mut page = fixture.screen();
    let old = fixture.address(0);
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: old,
            edit: QueryEdit::Unwatched(true),
        }),
    );
    fixture.rebuild();
    assert_eq!(
        (old.sid, old.section),
        (fixture.address(0).sid, fixture.address(0).section)
    );
    assert_ne!(old.epoch, fixture.address(0).epoch);
    assert_eq!(fixture.flush(&mut page), vec![false]);
    assert!(!fixture.listing.view().unwatched());
}

#[test]
fn back_before_commit_cancels_the_queued_edit_and_its_outgoing_fade() {
    let _guard = plx_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    fixture.step(
        &mut page,
        ScreenEvent::App(AppMsg::LibraryEdit {
            target: fixture.address(0),
            edit: QueryEdit::Unwatched(true),
        }),
    );
    assert!(page.pending.grid().is_some());
    assert!(page.grid_fade.is_swapping(), "an edit fades the grid only; the header stays");
    assert!(!page.page_fade.is_swapping());
    let out = fixture.step(&mut page, back());
    assert!(
        out.is_empty(),
        "BACK cancels here, rather than requesting Home"
    );
    assert!(page.pending.grid().is_none());
    assert!(
        !page.page_fade.cancel() && !page.grid_fade.cancel(),
        "the outgoing phases have already reversed"
    );
    for frame in 1..40 {
        let out = fixture.step(
            &mut page,
            ScreenEvent::Tick(Tick {
                ms: frame * 16,
                dt_us: 16_000,
            }),
        );
        assert!(
            !out.iter().any(|effect| matches!(
                &effect.fx,
                Fx::App(AppFx::Store(
                    _,
                    StoreCmd::Browse(BrowseCmd::Addressed {
                        work: LibraryWork::Commit { .. },
                        ..
                    })
                ))
            )),
            "the return animation must not commit cancelled work"
        );
    }
    assert!(!page.page_fade.is_swapping() && !page.grid_fade.is_swapping());
    assert!(fixture.flush(&mut page).is_empty());
    assert_eq!(fixture.directory.view().current(), Some(0));
    assert!(!fixture.listing.view().unwatched());
}
