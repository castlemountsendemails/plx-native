//! The client-side hub-title override rule (issue #12): PMS localizes `Hub.title` server-side by
//! `X-Plex-Language`, but its per-string translation coverage for a tag like `be` is partial
//! (verified live 2026-09-28, `docs/pms-api.md` §3), so a Home screen mixed Belarusian titles
//! with untranslated ones. The fix is an unconditional client-side override for every
//! **standard** hub — one whose `hubIdentifier` is a stable, documented PMS identifier this
//! catalog knows a message for. A hub this table does not recognize (a custom collection shelf,
//! a promoted rail PMS mints with a different id, anything future) keeps `pms_title` verbatim,
//! exactly as before: there is no substitute catalog for server-owned text this app cannot
//! enumerate.
//!
//! Its one caller is `crate::browse::section_hubs::parse_hubs` (a library's own
//! `/hubs/sections/{id}` shelves); Home shows only Continue Watching, which the app names itself.

use plx_platform::i18n::msg;

/// The "Recently Added" hubIdentifier family: the whole-server `home.*.recent` hubs AND the
/// per-library `movie.recentlyadded.<id>` / `show.recentlyadded.<id>` / `tv.recentlyadded.<id>`
/// ones.
pub fn is_recently_added_hub(hub_identifier: &str) -> bool {
    const WHOLE_SERVER: [&str; 5] = [
        "home.movies.recent",
        "home.television.recent",
        "home.music.recent",
        "home.videos.recent",
        "home.photos.recent",
    ];
    const PER_LIBRARY_PREFIXES: [&str; 3] =
        ["movie.recentlyadded.", "show.recentlyadded.", "tv.recentlyadded."];
    WHOLE_SERVER.contains(&hub_identifier)
        || PER_LIBRARY_PREFIXES.iter().any(|p| hub_identifier.starts_with(p))
}

/// The title a library's own shelf is drawn under. A "Recently Added" shelf names no library: the
/// page is already inside one, and PMS itself drops the "in {library}" qualifier there.
pub fn localized_hub_title(hub_identifier: &str, pms_title: &str) -> String {
    if is_recently_added_hub(hub_identifier) {
        return msg::browse_library_hub_recently_added().to_string();
    }
    pms_title.to_string()
}
