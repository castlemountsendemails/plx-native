# Changelog

## [1.5.2] - 2026-12-29

### Fixed
- On Samsung phones and tablets, Android's status and navigation bars no longer stay over the app after it has been resumed while the device is upright, such as from a top and bottom split screen. Checked on the Galaxy S26+. A similar one-off fault on the Tab A 8.0 has not come back, but it isn't confirmed fixed.

## [1.5.1] - 2026-12-29

### Added
- A description cut short at the top of a movie or show page now ends in MORE and can be opened in full, with the remote (Up, then OK) or a tap. The same works for titles that aren't on your server. This applies to all Android devices and the LG. Checked in automated tests only; not yet tried on a device.

## [1.5.0] - 2026-12-29

### Fixed
- DVD subtitles now go away when their line ends, instead of staying up until the next one appears.
- Picture subtitles (such as DVD and Blu-ray ones) switched on in the middle of a movie now show from the next line. Before, nothing could show for about a minute.

Both apply to all Android devices and the LG. Checked on the Galaxy Tab S9 FE; not yet on the other Samsungs, a Fire stick or the LG.

## [1.4.0] - 2026-12-29

### Fixed
- Movies with non-square pixels, such as many DVDs, now show in their true shape instead of too wide or too narrow. This applies to all Android devices and the LG.
- Picture subtitles (such as DVD subtitles) are no longer stretched on 4:3 movies.
- Subtitles are now placed against the movie's own picture, so they sit correctly when there are bars above, below or at the sides. On the tablets, text subtitles now sit a little further in from the edge.

Checked on the Galaxy S26+, Tab S9 FE and Tab A 8.0; not yet on a Fire stick or the LG.

## [1.3.9] - 2026-12-29

### Updated
- On the Galaxy S26+, movie, show and collection pages and the Watchlist now show seven posters across instead of spreading fewer with wide gaps.
- On the S26+, the left menu and its pages sit clear of the camera, and the A–Z letters are back at the right edge.

### Fixed
- Full-screen artwork on the S26+ keeps its top, so heads are no longer cut off.
- On the Tab S9 FE and Tab A 8.0, the player's chapter strip and the profile picker now sit in the right place. Full-page messages are centred too, checked in automated tests only.

Checked on all three Samsungs, apart from a collection page and a full-page message. TV-shaped screens are laid out as before; this build has not yet been tried on a Fire stick or the LG.

## [1.3.8] - 2026-12-28

### Updated
- The app now fills the whole screen on the Galaxy S26+, Tab S9 FE and Tab A 8.0, instead of keeping a TV-shaped picture with bars. Checked on all three. Some pages are not yet arranged for the new shape, such as wider gaps between posters on the S26+.
- Changing the display size or font size no longer restarts the app. Checked on all three Samsungs, not yet on a Fire stick.

## [1.3.7] - 2026-12-27

### Updated
- On a Samsung, DTS and other sound that isn't AAC, AC-3 or E-AC-3 is now converted by the server to AAC rather than AC-3, with the picture left alone. If the Samsung's Dolby decoder fails, the server is asked to convert that movie's sound so it doesn't play silently. DTS conversion was checked on all three Samsungs; the fallback for a failed Dolby decoder has not happened on a device. The Fire sticks and LG behave as before.

## [1.3.6] - 2026-12-27

### Updated
- On a Samsung, 10-bit video the device cannot decode is now converted by the server instead of played directly, and the movie's page says it converts. Checked on all three Samsungs. The Fire sticks and LG behave as before.

## [1.3.5] - 2026-12-27

### Added
- Movies now play on the Galaxy S26+, Tab S9 FE and Tab A 8.0 using each device's own decoders. Movies with AC-3 or E-AC-3 sound stayed in sync, and HEVC plays on the S26+ and Tab S9 FE. 5.1 sound plays as stereo. The Fire sticks and LG work as before, checked on a Stick 4K and the LG.

## [1.3.4] - 2026-12-26

### Fixed
- Choosing another library on the nav rail now keeps your place in the one you left, so you return to the same title. Confirmed in automated tests; not yet tried on a device. Shared code: the LG app gets the same.

## [1.3.3] - 2026-12-25

### Removed
- Home no longer downloads the rows it stopped showing (the banner and every row but Continue Watching), so it asks your server for less. Nothing should look different. Not yet tried on a device. Shared code: the LG app gets the same.

## [1.3.2] - 2026-12-25

### Updated
- Home's Continue Watching now shows every part-watched movie and show, including ones in libraries switched off in Favorite libraries, and that screen's wording says so. Translations not yet checked by a native speaker. Not yet tried on a device. Shared code: the LG app gets the same.

### Fixed
- When a server gives the app a new sign-in token, Continue Watching now starts from its beginning instead of keeping the previous place. Confirmed in automated tests; not yet tried on a device. Shared code: the LG app gets the same.

## [1.3.1] - 2026-12-25

### Removed
- Home's empty, error and loading screens no longer have the old banner's dark gradient behind them. Not yet tried on a device. Shared code: the LG app gets the same.

## [0.2.50] - 2026-12-25

### Fixed
- On a library's Recommended page, pressing Right from the nav rail should now go into the rows. Before, it did nothing if you had pressed Up while the page was still loading. Confirmed in automated tests; not yet tried on a device. Shared code: the LG app gets the same.

## [0.2.49] - 2026-12-25

### Fixed
- On Home, the highlight should no longer go onto an invisible Play button, where OK started the first Continue Watching title straight away. It now goes to the first card, or to Home on the nav rail when there are no cards. Confirmed in automated tests; not yet tried on a device. Shared code: the LG app gets the same.

## [0.2.48] - 2026-12-25

### Fixed
- When the app is recognizing your server by its saved key (for example because the device clock is wrong), seeking in a video should no longer be refused. Confirmed in automated tests; not yet tried on a device.

## [0.2.47] - 2026-12-25

### Updated
- On Samsung phones and tablets the app now sits centered at its 16:9 shape, with bars around it where the screen is a different shape, and taps are scaled to match. Fire TV and LG are unchanged. Not yet tried on a device.

## [0.2.46] - 2026-12-25

### Updated
- On Samsung phones and tablets the app signs in to Plex as "PlxNative (your device's name)", with Samsung and the model number, instead of as an Amazon Fire TV. Fire TV and LG are unchanged. Not yet tried on a device.

## [0.2.45] - 2026-12-25

### Added
- CI builds, signs and checks an Android app package for Samsung phones and tablets (arm64, Android 11 and later) beside the Fire TV one. Not released and not yet tried on any device; playback on these devices is not expected to work yet.

## [0.2.44] - 2026-11-29

### Updated
- About credits the Fire TV adaptation (Samuel Shlozberg) alongside the original author, links the fork's source, and names Amazon Fire TV in the subtitle, trademarks and non-affiliation lines.
- Privacy questions and security reports now go to the fork's GitHub issues; the app no longer shows an email address.
- The LG package names Samuel Shlozberg as maintainer (GitHub no-reply address) and the fork as its homepage.
- The translation help link and QR code under Settings > Language open the fork's localization guide.
- The privacy page's note on removing the app now covers Fire TV, where uninstalling deletes everything including the sign-in.

## [0.2.43] - 2026-11-28

### Fixed
- Holding Up in a screen opened from the nav rail, such as Settings > Favorite libraries, scrolls again; before, it did nothing while holding Down worked. Holding Up on the rail itself still jumps to Home. Checked so far on one Fire TV Stick (3rd gen). Shared code: the LG app gets the same.

## [0.2.42] - 2026-11-28

### Added
- Saved setup: Settings > Favorite libraries has a "Saved setup" section on the left, under the page's description. "Save setup" keeps this profile's favorite libraries as the list shows them, including changes not yet confirmed with Done, in their rail order, on the profile's own Plex server, in a playlist named "PlxNative saved setup (not for viewing)" that matches no titles. "Restore setup" asks first, focused on Cancel ("Replace your favorite libraries with the saved setup?"), then makes the saved libraries the favorites in the saved order and turns every other library on this TV off. A saved library is found by its server and number, else by its name and type on that server; one it cannot find is skipped and counted. Libraries on a server this TV cannot reach keep their answers, and other profiles are untouched. The line under each button says how it went: "Setup saved", "Nowhere to save the setup", "Nothing saved yet", "Restored", "Restored, 2 libraries not found", or that the server could not be reached and nothing changed. The first-run library list shows "Restore saved setup" when this profile has one. Checked so far on one Fire TV Stick (3rd gen). Shared code: the LG app gets the same. The non-English wording is a first draft, not a translator's.

### Changed
- The card menu's Delete confirm now runs on a confirm shared with Restore setup; it looks and behaves as before.

## [0.2.41] - 2026-11-15

### Added
- Nav rail: holding Up for half a second jumps focus to Home from any stop below it, with More open or closed. A tap of Up still steps one stop, and a held Up no longer walks the list. It does nothing on Home or Profile, and a held Down walks the rail as before. Not yet tried on any device. Shared code: the LG app gets the same.

## [0.2.40] - 2026-11-14

### Changed
- Nav rail: Profile (your avatar, which opens the account menu) is now the first item, above Home, instead of at the bottom. Up from Home reaches it; Up from Profile stays put. The account menu opens at the top beside it and hangs down. Favorites and More's list now scroll all the way to the bottom of the screen. Not yet tried on any device. Shared code: the LG app gets the same.

## [0.2.39] - 2026-11-14

### Added
- Scan library: on a library of your own server, the Library page's header row now ends with "Scan library", after Sort & Filter. OK asks the server to look for added and removed files in that library (a plain scan, not a metadata refresh). Once the server accepts, the control reads "Scan requested" for a few seconds; if it refuses or does not answer, it reads "Scan didn't start". Presses meanwhile do nothing. It is not on a shared server's library, the Collections page or the Recommended page. Not yet tried on any device. Shared code: the LG app gets the same. The non-English wording is a first draft, not a translator's.

### Changed
- Library page: when your server reports a movie, show or episode added or removed (by this app's scan, the hourly scan or the automatic one), the open library reads its titles again in place. The grid does not empty, and focus and scroll stay where they were. Not yet tried on any device.

## [0.2.38] - 2026-11-13

### Added
- Delete an item: a movie's or show's card menu ends with Delete, shown only when your Plex server allows deleting media. It asks first ("Delete permanently?", naming the title and, where there is more than one, the versions or episodes), focused on Cancel. Confirming deletes the movie with all its versions, or the show with all its episodes, from the server's disk. The card then leaves wherever it was shown (a shelf, a library, Search, a person's filmography, a collection page, or a Detail page's Related and collection shelves) and a toast says "Deleted"; Home and the other libraries re-read and drop it a moment later. If the server refuses or does not answer, a toast says Plex didn't delete it and why that may be, and the card stays. Episodes and seasons have no Delete row. Not yet tried on any device. Shared code: the LG app gets the same. The non-English wording is a first draft, not a translator's.

## [0.2.37] - 2026-11-13

### Added
- Watchlist: titles your server matched with the older IMDb, TMDB or TVDB agents now get the Watchlist. The bookmark disc is on their Detail page and on the Home hero, and the Add/Remove row is in a card's hold menu, from the first time it opens. The app looks up the title's Plex catalog id when it is first needed. A press made before the answer adds the title once it arrives. A title the Plex catalog does not have loses the disc and the row, and a waiting press shows "Not in the Plex catalog". Not yet tried on any device. Shared code: the LG app gets the same.

### Changed
- Watchlist page: a title your server holds under an older-agent guid used to read "Not on your servers". It now finds the server copy and opens it. Not yet tried on any device. Shared code: the LG app gets the same.

## [0.2.36] - 2026-11-10

### Added
- Release build: a new release workflow, run by a `v*` tag or by hand, builds the webOS package and the release-signed Fire TV app (`com.beb.plxnative`, no developer features, no telemetry) and keeps them as run artifacts; it publishes nothing. Not yet run.

### Changed
- Version bumped to 1.0.0 in the four tracked files.
- Fire TV build: the debug and release APKs now come from one shared workflow; the Fire TV crate gets a `default` feature set so a release build can drop the developer features.

## [0.2.35] - 2026-11-10

### Changed
- Search: the empty search page now looks like stock Plex's. The search box is a box with a thin grey outline that reads "Search", with its text the same size as the chips under it. Recent searches are one row of up to four chips ending in "Clear Search History", with "You can search titles, people, collections and more…" under them. The "Searching <server>" line, the RECENT SEARCHES heading and "Nothing searched yet" are gone, and so is the warning that named a server that couldn't be reached. Tried on the HD, except the box, which is not yet tried on any stick. Shared code: the LG app gets the same page.

## [0.2.34] - 2026-11-09

### Changed
- Fire TV: BACK on a top-level screen now opens the Exit/Cancel prompt; before, it did nothing. Exit closes the app completely, so the next launch from the tile starts fresh; Home still leaves the app running in the background. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.33] - 2026-11-09

### Fixed
- Fire TV: in search, BACK closed the keyboard and it came straight back. The Fire keyboard sends an Enter as it closes, which the search field took as OK. That Enter is now ignored; the keyboard's own Enter key still closes it and saves the search. Tried on the HD, the Stick 4K and the 3rd gen. Fire TV only: the LG app is unchanged.
- Fire TV: the text box at the top of the Fire keyboard stayed empty while typing a search. It now shows the search field as it is: each letter as it is typed, a deleted letter gone, and the current search when the keyboard opens again, after picking a recent search, or after coming back from a result. Tried on the HD, the Stick 4K and the 3rd gen. Shared code: the LG app's search field is unchanged; the code that reads it for the Fire keyboard is built only for Fire TV.

## [0.2.32] - 2026-11-06

### Changed
- Fire TV: the app's log file no longer grows without limit. Each launch starts a new file and keeps the previous launch's beside it; each stops at 1 MB with a final "log truncated" line. The log still goes to logcat in full. "Delete all local data" removes both files. Not yet tried on any stick. Shared code: the LG app writes its log exactly as before; only the delete list gains the new file name.

## [0.2.31] - 2026-11-06

### Added
- Fire TV: the diagnostics panel and the support lines now name the stick and its Android version ("Android 9 · api 28", "AFTSS · mt8695") instead of "unknown OS" and "unknown device". Not yet tried on any stick. Shared code: the LG app prints exactly what it did before.
- Fire TV: the app now follows the stick's language and 12/24-hour clock setting instead of falling back to English. Not yet tried on any stick. Fire TV only: the LG app is unchanged.
- Fire TV: the wrong-clock notice now appears as an on-screen pop-up message, as it does on the LG. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.30] - 2026-11-05

### Fixed
- Fire TV: the app could close by itself during a session, most likely the first time subtitles appeared after it had been running a while. Android lets an app keep only a small number of per-thread memory slots, and the app was spending one on each of over a hundred internal values until none were left. It now keeps all of them in a single slot, and its log notes how many slots are in use at launch and at each film. Not yet tried on any stick. Shared code: the LG app builds those values exactly as before.

## [0.2.29] - 2026-11-05

### Fixed
- Fire TV: pressing Home during a film could close the debug app, so coming back started it fresh at Home instead of in the film. Leaving playback froze the app for up to two seconds, and the debug build's freeze check stopped it at two. The app now shuts down the picture and sound decoders and the audio output in the background, and the next film waits for that to finish before it starts. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.28] - 2026-11-04

### Fixed
- Fire TV: sound vanished partway through some server-converted films on Auto quality, and came back only after a seek. When the stream stepped up to a quality whose sound has a different channel layout (stereo below, 5.1 above), the app kept decoding it as the old layout and played silence. The app now restarts its sound decoder on such a change. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.27] - 2026-11-04

### Fixed
- Subtitles drawn twice when the server converts a film's sound (Fire TV HD with AC-3; the LG with TrueHD or DTS). With an embedded subtitle picked, the server burned it into the picture while the app also drew it, so two lines showed and Off left the burned one on screen. While the app draws the subtitle, the server is now told it's Off, and your pick goes back to the server when playback stops. If the app is force-closed mid-film, that film's subtitle reads Off next time. Passed on the Fire TV HD and Stick 4K; not yet tried on the LG. Shared code: the LG app changes too.

## [0.2.26] - 2026-11-03

### Added
- Fire TV: the app now carries the subtitle renderer (libass, built with the Android toolkit) and the subtitle fonts for every script, so text subtitles have something to draw with. A test start with `--es ass check` lays out one SRT line and reports whether it drew. Nothing plays subtitles yet, and this is not yet tried on any stick. Shared code: the subtitle renderer's library-name list gains one more name, tried last; the LG already finds its own and is unchanged.

## [0.2.25] - 2026-11-03

### Added
- Fire TV: when the TV drops the HDMI link (some TVs do on an input switch), playback now parks at the same spot and frees the audio. Any button press brings it back, and Play resumes it. The app also re-reads what the TV accepts when you return to a parked movie, from Home or after the link drop. If the TV no longer takes the movie's sound (for example, Surround Sound was set to PCM while you were away), the app asks the server again at the same spot. Not yet tried on any stick. Shared code: the LG reads its codec file once at boot, so it never sees a change, and the LG app is unchanged.

## [0.2.24] - 2026-11-02

### Added
- Fire TV: E-AC3 (Dolby Digital Plus, Atmos included) and DTS audio now play, sent to the TV as they are when the TV takes them, where before the picture played in silence. A TV that can't take them gets its audio converted by the server. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.23] - 2026-11-02

### Added
- Fire TV: a movie whose sound runs on past its last picture now ends and returns to the app, instead of stopping on a black screen just short of its length. Fire TV only: the LG app is unchanged.

## [0.2.22] - 2026-11-01

### Added
- Fire TV: a paused seek now shows its one picture in silence, on passthrough and PCM alike, and the sound starts from that picture when you press Play. The real app's video can also show through the UI, as the test harness's could, and a decoder that fails before the first picture now shows the error screen instead of spinning. Not yet tried on any stick. Fire TV only: the LG app is unchanged.

## [0.2.21] - 2026-11-01

### Added
- Fire TV: the app now reads each stick's own video decoders and its TV's audio formats (AC-3, E-AC3, DTS) instead of assuming the LG's. This lets the server transcode 4K for the HD and 3rd gen, and convert audio a TV can't take. It re-reads at every Play and when the app returns from the background. Playback isn't wired up on Fire TV yet, so nothing visible changes today. `--es caps dump` logs what each stick reports. Shared code: the LG app keeps reading its own codec file once at boot and is unchanged.

## [0.2.20] - 2026-10-30

### Fixed
- Fire TV: the debug build no longer dies about 2 seconds after you press Home. Android stops the app's main loop while it's in the background, and the 2-second watchdog took that for a freeze. The watchdog now ignores that pause. The LG app is unchanged.

## [0.2.19] - 2026-10-29

### Changed
- Fire TV: the app's runtime folder is now `run` inside its files folder, because a stick has no `/tmp`. Dev switches such as the Watchlist live switch can now be set on a stick, so the debug build's Watchlist add and remove can be tested there. The LG app is unchanged.

## [0.2.18] - 2026-10-29

### Fixed
- The app no longer freezes while it reads each library's Collections count from a slow or unreachable server. On Fire TV the freeze tripped the 2-second watchdog, which killed the app on the "Which libraries do you want?" question. Shared code: the LG app gets this fix too.

## [0.2.17] - 2026-10-29

### Added
- The Fire TV CI artifact now carries the unstripped `libmain.so` and `libcurl-plx.so` under `symbols/`, so the frames in a crash dump from a stick can be named. The build fails if `libmain.so` has no symbol table.

## [0.2.16] - 2026-10-28

### Fixed
- Home no longer asks your server for a row it doesn't show, several times a second, for as long as the app is open. The loop slowed the app and loaded the server on both the LG (about 3 requests a second) and Fire TV (about 9). Home still shows only Continue Watching.

### Changed
- Shared code, for the LG check: Home's refresh now keeps only the Continue Watching row and drops the server's other Home rows as soon as they arrive. The LG app gets this change too.

## [0.2.15] - 2026-10-28

### Added
- On Fire TV the saved sign-in is now sealed by the Keystore: the account token, server, profiles and their tokens are encrypted, and the language, settings, Home pins, recent searches and client id are kept as plain JSON beside them. A sign-in saved by an earlier Fire TV build is sealed the first time the app starts. Not yet tried on any stick.
- If the Keystore can't open the sealed part (its key is gone, or it fails for the moment), the Fire TV app starts signed out, with no error, and keeps the language and screen resolution, as the LG app does. Signing in again replaces the sealed part. Anything else saved meanwhile leaves the sealed part untouched, so a Keystore failure that passes doesn't cost the sign-in.
- The Fire TV `--es secure remove` test run now deletes the session's Keystore key even when no earlier `--es secure test` blob exists.

### Changed
- Shared code, for the LG check: on Fire TV only, the session file is read and written through the sealed record, and a failed session write is not followed by the fallback `auth.json` copy. The LG app reads and writes its session as before.

## [0.2.14] - 2026-10-28

### Added
- The Fire TV remote now drives the app: D-pad, OK, BACK, play/pause, rewind and fast-forward, and MENU or holding BACK for about a second for Exit. Search can be typed with the Fire keyboard, and its delete key edits the search. BACK closes the keyboard. Not yet tried on any stick.

### Changed
- Shared code, for the LG check: on Fire TV only, key events and typed text are read where stock SDL puts them, the Fire keyboard's per-letter key events are ignored (its text is used), and a keyboard closed by Fire OS ends editing. The LG app reads keys and text as before.

## [0.2.13] - 2026-10-27

### Added
- The Fire TV app now starts the real PlxNative app when it's opened from the Fire TV home screen, or with `am start` and no extras. The test runs (`clip`, `secure`, `net`) still start from their extras. The remote doesn't reach the app yet, so you can't get past the screen after sign-in, and saved sign-ins aren't sealed by the Keystore yet. Not yet tried on any stick.
- On Fire TV the app keeps its sign-in and settings in a `state` folder inside its own storage, and ships all four of the LG app's fonts (Inter regular and bold, Noto Sans CJK, Noto Emoji), copied into storage after each install or update.
- The Fire TV app shows up on plex.tv and on your server as `PlxNative (Fire TV)` (`PlxNative debug (Fire TV)` for the debug build), on platform Android with the stick's Android version and device `Amazon Fire TV`. The LG app's name and details are unchanged.
- The Fire TV licence notice now covers the three extra fonts, nanosvg and the Rust libraries the app brings in.

## [0.2.12] - 2026-10-27

### Added
- The Fire TV app carries its own libcurl 8.23.0 with OpenSSL 3.5.9, and checks server certificates against the Mozilla CA list it ships with (plus the Let's Encrypt roots it already used as a fallback for `*.plex.direct` servers). The first time the app starts after each install or update, it copies both certificate files into its own storage. The LG app is unchanged.
- A Fire TV test run of the network (`--es net check --es server <your server's plex.direct address>`) fetches plex.tv, your server's `/identity` and a site with an expired certificate. It shows a pass or fail line for each on screen and in logcat. It's the only use so far, since sign-in isn't wired up yet, and it hasn't been tried on any stick.
- The Fire TV licence notice now covers libcurl, OpenSSL and the CA list. The curl and MPL-2.0 licence texts are added; they also ship in the LG package, unused there.

## [0.2.11] - 2026-10-27

### Added
- The Fire TV app can now seal a secret with a key held in the Android Keystore, open it again and delete the key. It is not yet reachable from sign-in: only a test run of the app can use it (`--es secure test`, then `open`, then `remove`), which shows a pass or fail line for each step on screen and in logcat. Not yet tried on any stick.
- A saved session can now be marked as sealed by the Android Keystore. The LG app doesn't use this and still opens its own sessions as before.

## [0.2.10] - 2026-10-27

### Fixed
- AAC audio with 7.1 channel configuration 12 (as written by newer ffmpeg) plays with sound instead of silently. The stream's header is now written as the equivalent 8-channel configuration 7. Not yet tried on any stick.

## [0.2.9] - 2026-10-26

### Fixed
- On the Fire TV 4K HEVC test clip, the picture and sound start again after a pause or a jump. The stick's 4K decoder holds only about half a second of video, less than the player waits for before playing again, so the video side now keeps up to about 2 s of video queued in front of the decoder. Not yet tried on any stick.

## [0.2.8] - 2026-10-26

### Fixed
- The Fire TV test clip no longer plays with a frozen picture and stuttering sound. The on-screen label takes about a third of a second to draw and the player is not fed meanwhile, so it is now redrawn once a second instead of four times. Not yet tried on any stick.
- When the clip's sound has all played, the audio clock stops at its end instead of running on past it.

### Added
- Every 10 s the clip harness logs how long the player, drawing the label and handing audio to the track took.

## [0.2.7] - 2026-10-26

### Added
- The Fire TV test clip now plays with sound: AC-3 goes to the TV or receiver as it is (HDMI passthrough) and AAC is decoded on the stick, and the picture is timed against the audio so they stay in step. E-AC-3 and DTS are recognised but still play silent, as does AC-3 on a sink that reports it can't take it. Not yet tried on any stick.
- In the clip harness, Play/Pause pauses and resumes, and D-pad left/right jump 10 s back or forward. A new label line shows how the audio is played and how far the picture is from it (last and largest).
- At each clip start the app logs the audio formats each HDMI output reports, plus the stick's AAC decoders.

## [0.2.6] - 2026-10-25

### Added
- The Fire TV APK now carries its own third-party notice, `THIRD-PARTY-NOTICES-FIRETV.md`, and the licence texts it names, in the app's assets. It covers FFmpeg, SDL2, SDL2_ttf with FreeType, the Inter font, and the Rust crates the APK links. CI generates the crate tables from the Android build and fails a build whose APK is missing the notice or a licence text it names.

## [0.2.5] - 2026-10-25

### Updated
- The Fire TV clip harness takes the clip's own size (`--es size 1920x804`) and tells the player engine, as a real Plex item's size does, so a 1080p H.264 clip is declared at 1080p and not at the widest raster the engine knows.

## [0.2.4] - 2026-10-25

### Updated
- The Fire TV clip decoder now caps the size it opens to what the stick's H.264 decoder reports it supports, instead of always asking for the clip's largest raster (3840x2160). Aimed at the HD and 3rd gen sticks, where the decoder refused to open; not yet confirmed on either stick.

## [0.2.3] - 2026-10-25

### Added
- The Fire TV test clip is now decoded and shown: the stick's own hardware decoder plays the clip's video under the on-screen label, which now names the decoder and counts the frames fed, shown and dropped as late. There is still no sound, and BACK stops it as before.

## [0.2.2] - 2026-10-24

### Added
- The Fire TV APK can be started on a test clip over adb (`am start -S ... --es clip <url>`): the app's own player engine streams it from a plain-http server and shows the clip, its resolution, the position and how much it has read on screen; BACK stops it and returns to the skeleton screen. Nothing is decoded or shown yet; the engine's log goes to logcat. Started without a clip, the app is the skeleton as before.

## [0.2.1] - 2026-10-24

### Added
- The Fire TV APK now carries its own FFmpeg, built for the sticks by CI, and CI fails a build whose APK is missing it. The FFmpeg source and its build script come in the same download as the APK. Nothing in the app uses FFmpeg yet.

## [0.2.0] - 2026-10-23

### Added
- The Fire TV APK is now signed: CI names it `plxnative-0.10.0-dev-firetv-debug.apk` and fails the build unless the APK has the armeabi-v7a library, minSdk 25, targetSdk 28, native libraries extracted at install, backup off, a Leanback launcher entry and the expected signing key. Still not installed on any stick.
- A manual CI run can also build a release-signed, non-debuggable skeleton under `com.beb.plxnative` with a chosen versionCode, for the downgrade test.

## [0.1.9] - 2026-10-23

### Added
- The Fire TV skeleton reacts to the remote: it shows the last key pressed on screen and logs it, mapped as the port's key table says (MENU, or BACK held for a second, is Exit). Still not installed on any stick.

## [0.1.8] - 2026-10-23

### Added
- A Fire TV skeleton APK, built by CI's new `firetv` job: it launches and draws a line of text on a fixed 1920×1080 surface. It has no Plex features yet and is not installed on any stick.

## [0.1.7] - 2026-10-22

### Added
- A favorite whose server hasn't answered yet this run stays in the rail at its saved place, drawn from its saved name. It dims once its server is found offline or refusing access. OK on it does nothing until its server answers.

### Fixed
- Reordering favorites no longer drops the favorites of a server that hasn't answered from the saved order (they used to move to the end when the server came back).

## [0.1.6] - 2026-10-22

### Fixed
- The rail's "Hold OK to reorder" hint still appears after a card's item menu has been opened in the same run.

## [0.1.5] - 2026-10-22

### Fixed
- A library deleted on its server now drops out of the rail, More and the favorites order the next time that server's library list is re-read (e.g. Check shares), rather than lingering until the app restarts.

### Updated
- Moving a favorite in the rail is cancelled, not saved, if the library list is rebuilt while it is being moved.

### Added
- Home's empty Continue Watching reads "Nothing in progress" / "Pick a library from the left." instead of the old discovery-hub wording, with no action — focus stays on the rail.
- A library whose server has refused this account's access (share revoked or grant gone stale) reads "{server} isn't shared with you right now" with a Check shares action, told apart from a server that is simply unreachable.
- A favorite or More group on an unreachable or access-refused server draws dimmed, and More's group header names why ("{server} · offline" / "{server} · not shared").

## [0.1.4] - 2026-10-21

### Added
- Hold OK on a favorite in the nav rail to reorder it: Up/Down move it, OK saves the new order, Back cancels.
- A one-time hint teaches the hold-to-reorder gesture, shown once per install.

## [0.1.3] - 2026-10-21

### Fixed
- The developer frame counter in the top-right corner is gone from this build.
- Home's focused Continue Watching card, and its caption, no longer sit partly behind the collapsed rail.

## [0.1.2] - 2026-10-21

### Added
- A More item on the rail, below the favorites. OK opens a list of every library, grouped by server, in place; OK again closes it. OK on a library opens it, favorite or not.
- Each library in More has a star at its right. Right moves to the star, OK stars or unstars the library, Left goes back, and Right again returns to the page.
- The rail keeps the favorites in a stored order for each profile. A new favorite, from More, Settings or the first-run picks, goes to the end.

### Updated
- Back on the rail closes More's list first.
- A library that is not a favorite marks its row in More as the current page, and Back from it lands there.
- OK on the current page's rail item moves focus back into that page, on Search, Watchlist and library pages too.
- Unstarring the library you are viewing no longer switches the page to another library.

## [0.1.1] - 2026-10-21

### Fixed
- With many favorite libraries, the rail scrolls its library list, while Home, Search, Watchlist and Profile stay put, instead of piling the items on top of each other.
- Back at the end of the chain closes the app on TVs that refuse to show their launcher (such as webOS 4.4), instead of doing nothing.

## [0.1.0] - 2026-10-21

### Added
- A nav rail down the left edge of Home, Search, Watchlist and the library pages: Home, Search, Watchlist, one item per favorite library, and Profile at the bottom (opens the account menu).
- The rail widens with labels while it has focus and pushes the page aside. Left from a page's left edge enters it, and Right returns to where you were.

### Updated
- Home shows only Continue Watching. Focus starts on its first card, or on the rail's Home item when nothing is in progress.
- Back steps onto the rail before leaving Search, Watchlist or a library, then goes to Home. Back from the rail on Home hands the screen back to the TV.
- The account menu opens beside the rail's Profile item.
- Up from the top of a page stays on the page.

### Removed
- The top tab strip and the profile chip.
- Home's hero banner and discovery shelves.
- Library names and "+N" in the library page header (libraries are picked from the rail).
