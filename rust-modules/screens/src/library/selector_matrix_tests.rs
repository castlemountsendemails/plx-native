//! The library selector across connection tier x ownership x library/source count — see each
//! test's doc comment for the cell it pins.
use super::*;
use super::tests::Fixture;

fn sid(n: u16) -> plx_plex::plex::ServerId {
    plx_plex::plex::ServerId::from_raw(n)
}

fn group(name: &str, handle: &str, state: plx_data::browse::SourceState,
    tier: Option<plx_plex::plex::probe::Location>) -> plx_data::browse::SrcGroup {
    plx_data::browse::SrcGroup { name: name.into(), handle: handle.into(), state, tier }
}

fn section(source: plx_plex::plex::ServerId, key: i64, index: usize, title: &str, current: bool)
    -> plx_data::browse::view::SectionView {
    plx_data::browse::view::SectionView { sid: Some(source), key, kind: SecKind::Movie,
        row: plx_data::browse::SrcRow { section: index, title: title.into(), pinned: true, current,
            ..Default::default() } }
}

/// The owner's handle branch in `library_label` (toolbar.rs:27-37): a nonempty `SrcGroup.handle`
/// suffixes the pill, an empty one leaves the title bare. A managed/Guest profile's own household
/// library arrives `owned:false` from plex.tv but still gets an EMPTY handle
/// (`owner_credit`/`is_household`, servers.rs:247-290) — so that case must render exactly like an
/// ordinary owned library, never like a share.
#[test]
fn a_pill_carries_its_owners_handle_and_a_household_library_carries_none() {
    let _guard = plx_base::testlock::serial();
    use plx_data::browse::SourceState;
    let friend = sid(0);
    let own = sid(1);
    let household_as_managed_guest = sid(2);
    let mut fixture = Fixture::new();
    fixture.directory = plx_data::browse::view::DirectorySnapshot::fixture_with_sources(1, 0,
        vec![
            (friend, group("Friend's cinema", "friend", SourceState::Reachable, None)),
            (own, group("Cinema server", "", SourceState::Reachable, None)),
            (household_as_managed_guest, group("Family room", "", SourceState::Reachable, None)),
        ],
        vec![
            section(friend, 1, 0, "Films", true),
            section(own, 1, 1, "Films", false),
            section(household_as_managed_guest, 1, 2, "Films", false),
        ]);
    let page = fixture.screen();
    let cx = fixture.cx(None);
    assert_eq!(page.library_label(0, &cx), "Films friend",
        "a share's handle suffixes the pill");
    assert_eq!(page.library_label(1, &cx), "Films",
        "your own server's empty handle leaves the title bare");
    assert_eq!(page.library_label(2, &cx), "Films",
        "a managed/Guest profile's own household library is `owned:false` yet still bare — \
         there is no handle for it to carry");
}

/// **Pinned as a known wart, not endorsed.** `toolbar.rs:29-32` builds the pill purely from the
/// section title plus the owner handle; it never consults the server NAME (`SrcGroup.name`) to
/// disambiguate two same-titled libraries on two different owned servers. If both are truly
/// "Movies" on two of your own servers, the pills read as identical to the viewer today — do not
/// "fix" this from a test; it is pinned so a future change to it is a deliberate, reviewed one.
#[test]
fn two_owned_servers_with_the_same_library_title_draw_two_identical_pills() {
    let _guard = plx_base::testlock::serial();
    use plx_data::browse::SourceState;
    let a = sid(0);
    let b = sid(1);
    let mut fixture = Fixture::new();
    fixture.directory = plx_data::browse::view::DirectorySnapshot::fixture_with_sources(1, 0,
        vec![(a, group("Cinema server", "", SourceState::Reachable, None)),
            (b, group("Home cinema", "", SourceState::Reachable, None))],
        vec![section(a, 1, 0, "Movies", true), section(b, 1, 1, "Movies", false)]);
    let page = fixture.screen();
    let cx = fixture.cx(None);
    assert_eq!(page.libraries.len(), 2);
    let label_a = page.library_label(0, &cx);
    let label_b = page.library_label(1, &cx);
    assert_eq!(label_a, "Movies");
    assert_eq!(label_a, label_b, "two owned servers with the same library title draw indistinguishable pills");
}
