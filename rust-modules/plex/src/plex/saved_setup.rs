//! The saved setup: one profile's favorite libraries in rail order, kept as JSON in the summary of
//! one smart playlist on that profile's own server, so another device can restore them.
//!
//! PMS keeps playlists per user, so the playlist a managed profile writes is its own and no other
//! profile reads it. A plain playlist cannot be created empty (`POST /playlists` without `uri` is a
//! 400), so this is a smart playlist whose filter matches nothing. The summary goes in the query
//! string: 16 KB round-tripped on PMS 1.43.5 and 30 KB was refused, so a longer setup is not sent.

use serde::{Deserialize, Serialize};

use super::client::{Client, JsonStatusOutcome, QueryBuilder};

/// The playlist's title, which is also how it is found again.
pub const PLAYLIST_TITLE: &str = "PlxNative saved setup (not for viewing)";
/// A title no library item has, so the smart playlist holds nothing.
const NO_MATCH: &str = "plxnative-saved-setup-matches-nothing";
const FORMAT: u32 = 1;
/// The longest summary sent, under the 16 KB that was seen to work.
const LONGEST_SUMMARY: usize = 12_000;

/// One saved favorite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedLib {
    /// The server's `machineIdentifier`.
    pub server: String,
    /// The section key on that server.
    pub key: i64,
    pub name: String,
    /// The wire type, `movie` or `show`.
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    plxnative_setup: u32,
    libraries: Vec<SavedLib>,
}

/// The summary text for a setup, favorites in rail order.
pub fn encode(libraries: &[SavedLib]) -> String {
    let envelope = Envelope { plxnative_setup: FORMAT, libraries: libraries.to_vec() };
    serde_json::to_string(&envelope).unwrap_or_default()
}

/// The favorites a summary holds, or `None` when it is not a setup this build can read.
pub fn decode(summary: &str) -> Option<Vec<SavedLib>> {
    let envelope: Envelope = serde_json::from_str(summary).ok()?;
    (envelope.plxnative_setup == FORMAT).then_some(envelope.libraries)
}

/// A library on this device, as restore matching sees it.
#[derive(Clone, Copy, Debug)]
pub struct DeviceLib<'a> {
    pub server: &'a str,
    pub key: i64,
    pub name: &'a str,
    pub kind: &'a str,
}

/// What a restore turns on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    /// Indices into the device's libraries, in the saved rail order.
    pub on: Vec<usize>,
    /// Saved favorites with no library here.
    pub skipped: usize,
}

/// Match saved favorites to this device's libraries: by server and section key first, then by
/// name and type on the same server (a rebuilt library gets a new key). A name match with more
/// than one candidate is skipped rather than guessed. Each device library matches at most once.
pub fn match_saved(saved: &[SavedLib], device: &[DeviceLib<'_>]) -> Matched {
    let mut picked: Vec<Option<usize>> = vec![None; saved.len()];
    let mut taken = vec![false; device.len()];
    for (s, lib) in saved.iter().enumerate() {
        let exact = device.iter().position(|d| !d.server.is_empty() && d.server == lib.server && d.key == lib.key);
        if let Some(i) = exact.filter(|&i| !taken[i]) {
            picked[s] = Some(i);
            taken[i] = true;
        }
    }
    for (s, lib) in saved.iter().enumerate() {
        if picked[s].is_some() {
            continue;
        }
        let mut candidates = device.iter().enumerate().filter(|(i, d)| {
            !taken[*i] && !d.server.is_empty() && d.server == lib.server && d.name == lib.name && d.kind == lib.kind
        });
        if let (Some((i, _)), None) = (candidates.next(), candidates.next()) {
            picked[s] = Some(i);
            taken[i] = true;
        }
    }
    let on: Vec<usize> = picked.iter().flatten().copied().collect();
    Matched { skipped: saved.len() - on.len(), on }
}

/// What reading the setup found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Found(String),
    Nothing,
    /// Unreachable, refused, or an answer that would not parse.
    Failed,
}

impl Client {
    /// The setup playlist's `ratingKey`, `Ok(None)` when this profile has none.
    fn find_setup_playlist(&self) -> Result<Option<String>, ()> {
        let path = QueryBuilder::new("/playlists").str("playlistType", "video").build();
        match self.get_json_status(&path) {
            JsonStatusOutcome::Response { status: 200..=299, parsed: Some(container) } => Ok(container
                .metadata
                .into_iter()
                .find(|item| item.title == PLAYLIST_TITLE && !item.rating_key.is_empty())
                .map(|item| item.rating_key)),
            _ => Err(()),
        }
    }

    /// Read this profile's saved setup from this server.
    pub fn read_saved_setup(&self) -> ReadOutcome {
        let rating_key = match self.find_setup_playlist() {
            Ok(Some(rating_key)) => rating_key,
            Ok(None) => return ReadOutcome::Nothing,
            Err(()) => return ReadOutcome::Failed,
        };
        match self.get_json_status(&format!("/playlists/{rating_key}")) {
            JsonStatusOutcome::Response { status: 200..=299, parsed: Some(container) } => {
                match container.metadata.into_iter().next() {
                    Some(item) if !item.summary.is_empty() => ReadOutcome::Found(item.summary),
                    Some(_) => ReadOutcome::Nothing,
                    None => ReadOutcome::Failed,
                }
            }
            JsonStatusOutcome::Response { status: 404, .. } => ReadOutcome::Nothing,
            _ => ReadOutcome::Failed,
        }
    }

    /// Create the empty smart playlist. Its filter names one of this server's libraries
    /// (`section`, of wire type `kind`) because PMS refuses a playlist with no `uri`.
    fn create_setup_playlist(&self, section: i64, kind: &str) -> Option<String> {
        let item_type = if kind == "show" { 2 } else { 1 };
        let uri = format!(
            "server://{}/com.plexapp.plugins.library/library/sections/{section}/all?type={item_type}&title={NO_MATCH}",
            self.machine_id()
        );
        let path = QueryBuilder::new("/playlists")
            .str("type", "video")
            .str("title", PLAYLIST_TITLE)
            .int("smart", 1)
            .str("uri", &uri)
            .build();
        let created = self.post_json(&path)?;
        created.metadata.into_iter().next().map(|item| item.rating_key).filter(|key| !key.is_empty())
    }

    /// Save `summary` as this profile's setup on this server, overwriting the one there.
    /// `section` and `kind` name a library of this server, for a playlist that has to be created.
    pub fn write_saved_setup(&self, summary: &str, section: i64, kind: &str) -> bool {
        if summary.len() > LONGEST_SUMMARY {
            plx_base::eventlog::log(&format!("setup: {} bytes is too long to save", summary.len()));
            return false;
        }
        let rating_key = match self.find_setup_playlist() {
            Ok(Some(rating_key)) => rating_key,
            Ok(None) => match self.create_setup_playlist(section, kind) {
                Some(rating_key) => rating_key,
                None => return false,
            },
            Err(()) => return false,
        };
        let path = QueryBuilder::new(format!("/playlists/{rating_key}")).str("summary", summary).build();
        (200..300).contains(&self.put(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(server: &str, key: i64, name: &str, kind: &str) -> SavedLib {
        SavedLib { server: server.into(), key, name: name.into(), kind: kind.into() }
    }

    fn lib<'a>(server: &'a str, key: i64, name: &'a str, kind: &'a str) -> DeviceLib<'a> {
        DeviceLib { server, key, name, kind }
    }

    #[test]
    fn a_setup_round_trips_and_other_text_is_not_a_setup() {
        let libraries = vec![saved("m1", 3, "Films \"Classic\" é", "movie"), saved("m1", 7, "TV", "show")];
        assert_eq!(decode(&encode(&libraries)), Some(libraries));
        assert_eq!(decode(""), None);
        assert_eq!(decode("A playlist somebody wrote a summary for"), None);
        assert_eq!(decode(r#"{"plxnative_setup":2,"libraries":[]}"#), None, "a newer format is not guessed at");
    }

    #[test]
    fn libraries_match_by_key_first_in_the_saved_order() {
        let device = [lib("m1", 1, "Movies", "movie"), lib("m1", 2, "TV", "show"), lib("m1", 3, "Kids", "movie")];
        let saved = [saved("m1", 3, "Kids", "movie"), saved("m1", 1, "Movies", "movie")];
        assert_eq!(match_saved(&saved, &device), Matched { on: vec![2, 0], skipped: 0 });
    }

    #[test]
    fn a_rebuilt_library_matches_by_name_and_type_on_the_same_server() {
        let device = [lib("m1", 30, "Movies", "movie"), lib("m2", 4, "Movies", "movie")];
        let saved = [saved("m1", 3, "Movies", "movie")];
        assert_eq!(match_saved(&saved, &device), Matched { on: vec![0], skipped: 0 });
        let saved_show = [saved("m1", 3, "Movies", "show")];
        assert_eq!(match_saved(&saved_show, &device).on, Vec::<usize>::new(), "the type must match too");
    }

    #[test]
    fn an_ambiguous_name_is_skipped_and_counted() {
        let device = [lib("m1", 30, "Movies", "movie"), lib("m1", 31, "Movies", "movie")];
        let saved = [saved("m1", 3, "Movies", "movie")];
        assert_eq!(match_saved(&saved, &device), Matched { on: vec![], skipped: 1 });
    }

    #[test]
    fn a_library_this_device_lacks_is_skipped_and_counted() {
        let device = [lib("m1", 1, "Movies", "movie")];
        let saved = [saved("m1", 1, "Movies", "movie"), saved("friend", 1, "Anime", "show"), saved("m1", 9, "Gone", "movie")];
        assert_eq!(match_saved(&saved, &device), Matched { on: vec![0], skipped: 2 });
    }

    #[test]
    fn a_device_library_matches_once_and_an_unnamed_server_never() {
        let device = [lib("m1", 1, "Movies", "movie"), lib("", 2, "TV", "show")];
        let saved = [saved("m1", 1, "Movies", "movie"), saved("m1", 1, "Movies", "movie"), saved("", 2, "TV", "show")];
        assert_eq!(match_saved(&saved, &device), Matched { on: vec![0], skipped: 2 });
    }
}
