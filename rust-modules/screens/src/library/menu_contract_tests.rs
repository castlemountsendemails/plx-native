fn menu_arg(kind: LibraryMenuKind, anchor: [u32; 4]) -> LibraryMenuArg {
    LibraryMenuArg {
        host: plx_machine::machine::InstanceId(8),
        target: SectionAddress {
            epoch: 11,
            sid: ServerId::from_raw(1),
            section: 7,
        },
        kind,
        anchor,
        opener: None,
    }
}

fn anchor_bits(rect: Rect) -> [u32; 3] {
    [rect.x.to_bits(), rect.y.to_bits(), rect.w.to_bits()]
}

fn source_cx<'a>(
    listing: &'a plx_data::stores::browse::ListingSnapshot,
    directory: &'a plx_data::stores::browse::DirectorySnapshot,
    hubs: &'a plx_data::stores::browse::HubsSnapshot,
    measure: &'a FixtureMeasure,
    tick: Tick,
) -> Cx<'a, HostFixture> {
    Cx {
        views: Views {
            listing: listing.view(),
            directory: directory.view(),
            hubs: hubs.view(),
        },
        tick,
        measure,
        focus: FocusRead { current: None, ..Default::default() },
        press: PressRead::default(),
        owner: InputOwner::Entry(EntryId(7)),
    }
}

#[test]
fn menu_anchor_is_frozen_and_a_new_open_uses_the_new_anchor() {
    let _guard = plx_base::testlock::serial();
    let session = plx_plex::plex::session::TempSession::new("menu-anchor-contract");
    session.watching("u-menu-anchor-contract");
    let stores = plx_data::stores::Stores::default();
    stores.browse.borrow_mut().seed_two_source_table_for_test();
    stores.browse_run(plx_data::stores::browse::BrowseCmd::SetCur(0));
    let measure = FixtureMeasure;
    let mut first = plx_data::stores::browse::DirectorySnapshot::default();
    let publication = stores.capture_browse(&mut first);
    let listing = publication.listing;
    let hubs = publication.section_hubs;
    let old_anchor = [100.0f32.to_bits(), 400.0f32.to_bits(), 220.0f32.to_bits(), 60.0f32.to_bits()];
    let new_anchor = [760.0f32.to_bits(), 260.0f32.to_bits(), 240.0f32.to_bits(), 60.0f32.to_bits()];
    let mut old = LibraryMenu::new(EntryId(7), menu_arg(LibraryMenuKind::SortFilter, old_anchor));
    let mut output = Vec::new();
    let mut present = plx_machine::present::Present::new();
    let cx_first = source_cx(&listing, &first, &hubs, &measure, Tick { ms: 1, dt_us: 16_000 });
    old.step(
        &ScreenEvent::Tick(Tick { ms: 1, dt_us: 16_000 }),
        &cx_first,
        &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
    );

    let mut old_groups = Vec::new();
    old.groups(&cx_first, &mut old_groups);
    let old_extent = old_groups[0].extent;

    {
        let mut browse = stores.browse.borrow_mut();
        browse.append_section_for_test(1, 3, "New Films", SecKind::Movie);
        browse.set_pinned_for_test(4, true);
    }
    let mut changed = plx_data::stores::browse::DirectorySnapshot::default();
    stores.capture_browse(&mut changed);
    let cx_changed = source_cx(&listing, &changed, &hubs, &measure, Tick { ms: 2, dt_us: 16_000 });
    old.step(
        &ScreenEvent::Tick(Tick { ms: 2, dt_us: 16_000 }),
        &cx_changed,
        &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
    );
    let mut old_after_host_move = Vec::new();
    old.groups(&cx_changed, &mut old_after_host_move);
    assert_eq!(anchor_bits(old_after_host_move[0].extent), anchor_bits(old_extent), "an open menu stays on its frozen host anchor");

    let mut fresh = LibraryMenu::new(EntryId(8), menu_arg(LibraryMenuKind::SortFilter, new_anchor));
    fresh.step(
        &ScreenEvent::Tick(Tick { ms: 3, dt_us: 16_000 }),
        &cx_changed,
        &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(8)), &mut present),
    );
    let mut fresh_groups = Vec::new();
    fresh.groups(&cx_changed, &mut fresh_groups);
    assert_ne!(anchor_bits(fresh_groups[0].extent), anchor_bits(old_extent), "a new open releases the old anchor");
    assert_eq!(fresh_groups[0].extent.x, 760.0 - plx_ui::widgets::PILL_FOCUS_OUTSET,
        "the panel hangs from its control's near edge (the focused pill's outer edge)");
}

#[test]
fn menu_side_actions_keep_sort_and_filter_row_identity() {
    let _guard = plx_base::testlock::serial();
    let mut sort = LibraryMenu::new(EntryId(7), menu_arg(LibraryMenuKind::Sort, [0; 4]));
    let sorts = vec![
        SortEntry { key: "titleSort".into(), desc_key: String::new(), title: "Title".into(), default_desc: false },
        SortEntry { key: "addedAt".into(), desc_key: String::new(), title: "Added".into(), default_desc: true },
    ];
    sort.apply_draft(sort_draft(&sorts, 0, false));
    let sort_key = sort.form.key_at(1).unwrap().0;
    let mut filter = LibraryMenu::new(EntryId(7), menu_arg(LibraryMenuKind::Filter, [0; 4]));
    filter.apply_draft(filter_draft(false, None, true));
    let filter_key = filter.form.key_at(0).unwrap().0;

    with_cx(|cx| {
        assert!(matches!(sort.form.index_of_key(RowKey(sort_key)).and_then(|i| sort.form.binding_at(i)).map(|b| &b.action), Some(Action::Edit(QueryEdit::Sort { key, desc: true })) if key == "addedAt"));
        assert!(matches!(filter.form.index_of_key(RowKey(filter_key)).and_then(|i| filter.form.binding_at(i)).map(|b| &b.action), Some(Action::Edit(QueryEdit::Unwatched(true)))));
        assert!(<LibraryMenu as Focusable<HostFixture>>::place(&sort, &sort_key, cx, At::Drawn).is_some());
        assert!(<LibraryMenu as Focusable<HostFixture>>::place(&filter, &filter_key, cx, At::Drawn).is_some());

        let mut output = Vec::new();
        let mut present = plx_machine::present::Present::new();
        sort.step(
            &ScreenEvent::Activate(sort_key),
            cx,
            &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
        );
        assert!(output.iter().any(|effect| matches!(
            &effect.fx,
            Fx::Deliver(_, Delivery::Screen(ScreenEvent::App(AppMsg::LibraryEdit {
                edit: QueryEdit::Sort { key, desc: true }, ..
            }))) if key == "addedAt"
        )));
        assert!(output.iter().any(|effect| matches!(
            &effect.fx,
            Fx::Nav(NavOp::Dismiss(EntryId(7)))
        )));

        output.clear();
        filter.step(
            &ScreenEvent::Activate(filter_key),
            cx,
            &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
        );
        assert!(output.iter().any(|effect| matches!(
            &effect.fx,
            Fx::Deliver(_, Delivery::Screen(ScreenEvent::App(AppMsg::LibraryEdit {
                edit: QueryEdit::Unwatched(true), ..
            })))
        )));
        assert!(!output
            .iter()
            .any(|effect| matches!(effect.fx, Fx::Nav(NavOp::Dismiss(_)))));
    });
}

#[test]
fn sort_filter_menu_left_is_an_engine_edge_not_an_editor_transition() {
    use plx_ui::focus::{FocusEngine, Outcome};

    let _guard = plx_base::testlock::serial();
    let mut menu = LibraryMenu::new(EntryId(7), menu_arg(LibraryMenuKind::SortFilter, [0; 4]));
    menu.apply_draft(sort_filter_draft(SecKind::Movie, LibraryType::Primary, &[], 0, false, None, false));
    let owner = InputOwner::Entry(EntryId(7));
    with_cx(|cx| {
        let mut engine = FocusEngine::new();
        engine.enter(owner, &menu, plx_ui::screen::FocusTarget::ContainerGroup(GroupId(0)), None, cx);
        let before = engine.current(owner).expect("the menu seats its first row");
        assert!(matches!(engine.move_dir(owner, &menu, &[], Dir::Left, cx), Outcome::Nothing));
        assert_eq!(engine.current(owner), Some(before));

        let mut output = Vec::new();
        let mut present = plx_machine::present::Present::new();
        assert_eq!(
            menu.step(
                &ScreenEvent::Input(plx_machine::machine::InputEvent {
                    at: Tick::default(),
                    source: plx_machine::machine::Source::Script,
                    kind: InputKind::Key {
                        key: Key::Left,
                        sym: 0,
                        wcode: 0,
                        edge: Edge::Down,
                        at_edge: false,
                    },
                }),
                cx,
                &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
            ),
            Handled::No
        );
        assert_eq!(menu.kind, LibraryMenuKind::SortFilter, "LEFT cannot enter an editor");
        assert!(output.is_empty(), "LEFT emits no edit");
    });
}

#[test]
fn an_open_menu_refreshes_its_listing_once_then_settles() {
    let _guard = plx_base::testlock::serial();
    let listing = plx_data::browse::view::ListingSnapshot::fixture(ServerId::from_raw(1), Vec::new(), Vec::new());
    let changed = listing.clone().with_library_type(LibraryType::Collections);
    let directory = plx_data::stores::browse::DirectorySnapshot::default();
    let hubs = plx_data::stores::browse::HubsSnapshot::empty_for_test();
    let measure = FixtureMeasure;
    let mut menu = LibraryMenu::new(EntryId(7), menu_arg(LibraryMenuKind::SortFilter, [0; 4]));
    let mut output = Vec::new();
    let mut present = plx_machine::present::Present::new();
    let mut tick = |menu: &mut LibraryMenu, listing: &plx_data::stores::browse::ListingSnapshot| {
        let cx = source_cx(listing, &directory, &hubs, &measure, Tick { ms: 1, dt_us: 16_000 });
        menu.step(
            &ScreenEvent::Tick(Tick { ms: 1, dt_us: 16_000 }),
            &cx,
            &mut Effects::new(&mut output, MachineId::Instance(plx_machine::machine::InstanceId(7)), &mut present),
        );
    };

    tick(&mut menu, &listing);
    let first_key = menu.form.key_at(0).unwrap().0;
    let first_stamp = menu.stamp.clone();
    assert_eq!(menu.draft_rebuilds, 1);
    tick(&mut menu, &listing);
    assert_eq!(menu.stamp, first_stamp);
    assert_eq!(menu.form.key_at(0).unwrap().0, first_key, "an unchanged open menu settles");
    assert_eq!(menu.draft_rebuilds, 1);

    tick(&mut menu, &changed);
    assert_ne!(menu.stamp, first_stamp, "a changed listing rebuilds the open menu");
    assert_eq!(menu.form.key_at(0).unwrap().0, first_key, "refresh preserves the row identity");
    assert_eq!(menu.draft_rebuilds, 2);
    let changed_stamp = menu.stamp.clone();
    tick(&mut menu, &changed);
    assert_eq!(menu.stamp, changed_stamp, "the changed menu settles after one rebuild");
    assert_eq!(menu.form.key_at(0).unwrap().0, first_key);
    assert_eq!(menu.draft_rebuilds, 2);
}
