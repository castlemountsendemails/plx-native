//! The saved-setup rows on Favorite libraries: Save and Restore in Settings, and Restore on the
//! first-run list when this profile has a setup. Requests go out as `PreferenceCmd`; the answer
//! returns on a channel that [`SetupRows::poll`] reads each tick. Each row's sub-line shows how
//! its last press went.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use plx_appkit::source_list::SrcTarget;
use plx_data::stores::browse::DirectoryView;
use plx_plex::plex::saved_setup::{self, DeviceLib, Matched, SavedLib};
use plx_platform::i18n::msg;
use plx_ui::form::{Form, FormSection, RowKind};
use plx_ui::table::Row;

use super::super::registry::{PreferenceCmd, SetupReply};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// Nothing pressed yet: the row's own description.
    Idle,
    Working,
    Saved,
    SaveFailed,
    Nowhere,
    Nothing,
    RestoreFailed,
    Restored { skipped: usize },
    NoneFound { skipped: usize },
}

impl Note {
    fn line(self, idle: &str) -> String {
        match self {
            Note::Idle => idle.to_string(),
            Note::Working => msg::settings_setup_working().to_string(),
            Note::Saved => msg::settings_setup_saved().to_string(),
            Note::SaveFailed => msg::settings_setup_save_failed().to_string(),
            Note::Nowhere => msg::settings_setup_nowhere().to_string(),
            Note::Nothing => msg::settings_setup_nothing().to_string(),
            Note::RestoreFailed => msg::settings_setup_restore_failed().to_string(),
            Note::Restored { skipped: 0 } => msg::settings_setup_restored().to_string(),
            Note::Restored { skipped } => msg::settings_setup_restored_skipped(skipped as i64),
            Note::NoneFound { skipped } => msg::settings_setup_none_found(skipped as i64),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Save,
    /// Restore pressed: a found setup opens the confirm.
    Restore,
    /// First run checking whether there is a setup to offer.
    Probe,
}

/// Where a setup is saved: the profile's own server, and one of its libraries for a playlist that
/// has to be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Home {
    pub(super) server: plx_plex::plex::ServerId,
    pub(super) section: i64,
    pub(super) kind: &'static str,
}

pub(super) fn home(directory: DirectoryView<'_>) -> Option<Home> {
    let facts = directory.section_facts();
    directory.sections().iter().zip(facts).find_map(|(section, fact)| {
        let server = section.sid.filter(|_| fact.household && !fact.machine_id.is_empty())?;
        Some(Home { server, section: section.key, kind: section.kind.wire() })
    })
}

/// The favorites as the screen shows them: the draft's answers laid over the stored pins. Those
/// still in the stored rail keep its order; a library turned On since goes after them.
pub(super) fn favorites(directory: DirectoryView<'_>, draft: &[(usize, bool)]) -> Vec<SavedLib> {
    let sections = directory.sections();
    let facts = directory.section_facts();
    let stored = directory.favorite_order();
    let on = |i: usize| {
        sections.get(i).is_some_and(|section| {
            draft.iter().find(|(id, _)| *id == section.row.section).map_or(section.row.pinned, |&(_, on)| on)
        })
    };
    let rail = stored.iter().copied().filter(|&i| on(i));
    let added = (0..sections.len()).filter(|&i| on(i) && !stored.contains(&i));
    rail.chain(added)
        .filter_map(|i| {
            let (section, fact) = (sections.get(i)?, facts.get(i)?);
            (!fact.machine_id.is_empty()).then(|| SavedLib {
                server: fact.machine_id.clone(),
                key: section.key,
                name: section.row.title.clone(),
                kind: section.kind.wire().to_string(),
            })
        })
        .collect()
}

pub(super) fn matched(saved: &[SavedLib], directory: DirectoryView<'_>) -> Matched {
    let facts = directory.section_facts();
    let device: Vec<DeviceLib<'_>> = directory
        .sections()
        .iter()
        .enumerate()
        .map(|(i, section)| DeviceLib {
            server: facts.get(i).map_or("", |fact| fact.machine_id.as_str()),
            key: section.key,
            name: section.row.title.as_str(),
            kind: section.kind.wire(),
        })
        .collect();
    let found = saved_setup::match_saved(saved, &device);
    // Indices into the device table are the section indices the store reads.
    let on = found.on.iter().map(|&i| directory.sections()[i].row.section).collect();
    Matched { on, skipped: found.skipped }
}

/// What a press or an answer asks the screen to do.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Then {
    Nothing,
    /// A note or the first-run row changed: rebuild the form.
    Redraw,
    /// A setup was read for Restore: ask before applying it.
    Confirm(Vec<SavedLib>),
}

pub(super) struct SetupRows {
    first_run: bool,
    save: Note,
    restore: Note,
    out: Option<(Ask, Receiver<SetupReply>)>,
    /// First run: the setup found on the server, which is what shows the row.
    offered: Option<Vec<SavedLib>>,
    probed: bool,
}

impl SetupRows {
    pub(super) fn new(first_run: bool) -> Self {
        Self { first_run, save: Note::Idle, restore: Note::Idle, out: None, offered: None, probed: false }
    }

    fn send(&mut self, ask: Ask, cmd: impl FnOnce(std::sync::mpsc::Sender<SetupReply>) -> PreferenceCmd) -> PreferenceCmd {
        let (reply, answer) = channel();
        self.out = Some((ask, answer));
        cmd(reply)
    }

    pub(super) fn probe(&mut self, directory: DirectoryView<'_>) -> Option<PreferenceCmd> {
        if !self.first_run || self.probed || self.out.is_some() {
            return None;
        }
        let home = home(directory)?;
        self.probed = true;
        Some(self.send(Ask::Probe, |reply| PreferenceCmd::ReadSetup { server: home.server, reply }))
    }

    /// OK on Save setup. Ignored while a request is out.
    pub(super) fn press_save(&mut self, directory: DirectoryView<'_>, draft: &[(usize, bool)]) -> (Then, Option<PreferenceCmd>) {
        if self.first_run || self.out.is_some() {
            return (Then::Nothing, None);
        }
        let Some(home) = home(directory) else {
            self.save = Note::Nowhere;
            return (Then::Redraw, None);
        };
        self.save = Note::Working;
        let summary = saved_setup::encode(&favorites(directory, draft));
        let cmd = self.send(Ask::Save, |reply| PreferenceCmd::SaveSetup {
            server: home.server,
            summary,
            section: home.section,
            kind: home.kind,
            reply,
        });
        (Then::Redraw, Some(cmd))
    }

    /// OK on the restore row. First run already holds the setup it offered; Settings reads it now.
    pub(super) fn press_restore(&mut self, directory: DirectoryView<'_>) -> (Then, Option<PreferenceCmd>) {
        if self.out.is_some() {
            return (Then::Nothing, None);
        }
        if let Some(saved) = &self.offered {
            return (Then::Confirm(saved.clone()), None);
        }
        let Some(home) = home(directory) else {
            self.restore = Note::Nothing;
            return (Then::Redraw, None);
        };
        self.restore = Note::Working;
        let cmd = self.send(Ask::Restore, |reply| PreferenceCmd::ReadSetup { server: home.server, reply });
        (Then::Redraw, Some(cmd))
    }

    pub(super) fn poll(&mut self) -> Then {
        let Some((ask, answer)) = &self.out else { return Then::Nothing };
        let reply = match answer.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return Then::Nothing,
            Err(TryRecvError::Disconnected) => SetupReply::Failed,
        };
        let ask = *ask;
        self.out = None;
        self.answered(ask, reply)
    }

    fn answered(&mut self, ask: Ask, reply: SetupReply) -> Then {
        let found = |reply: &SetupReply| match reply {
            SetupReply::Found(text) => saved_setup::decode(text).filter(|libs| !libs.is_empty()),
            _ => None,
        };
        match ask {
            Ask::Save => {
                self.save = if reply == SetupReply::Saved { Note::Saved } else { Note::SaveFailed };
                Then::Redraw
            }
            Ask::Probe => match found(&reply) {
                Some(libs) => {
                    self.offered = Some(libs);
                    Then::Redraw
                }
                None => Then::Nothing,
            },
            Ask::Restore => match (found(&reply), reply) {
                (Some(libs), _) => {
                    self.restore = Note::Idle;
                    Then::Confirm(libs)
                }
                (None, SetupReply::Failed) => {
                    self.restore = Note::RestoreFailed;
                    Then::Redraw
                }
                (None, _) => {
                    self.restore = Note::Nothing;
                    Then::Redraw
                }
            },
        }
    }

    /// The confirm was answered Restore and the match applied (or not, when nothing matched).
    pub(super) fn restored(&mut self, found: &Matched) {
        self.restore = if found.on.is_empty() {
            Note::NoneFound { skipped: found.skipped }
        } else {
            Note::Restored { skipped: found.skipped }
        };
    }

    #[cfg(test)]
    pub(super) fn restore_note(&self) -> Note {
        self.restore
    }

    /// The aside's form, empty when first run has no setup to offer.
    pub(super) fn form(&self) -> Form<SrcTarget, SrcTarget, std::convert::Infallible> {
        match rows(self.first_run, self.offered.is_some(), self.save, self.restore) {
            Some(section) => Form::new().section(section),
            None => Form::new(),
        }
    }
}

/// The saved-setup section: Save and Restore in Settings, Restore saved setup on first run only
/// when a setup was found.
pub(super) fn rows(first_run: bool, offered: bool, save: Note, restore: Note)
    -> Option<FormSection<SrcTarget, SrcTarget, std::convert::Infallible>> {
    let row = |label: &str, note: Note, idle: &str| Row::new(label).detail(note.line(idle));
    let section = FormSection::new(msg::settings_setup_section());
    if first_run {
        return offered.then(|| section.item(
            SrcTarget::RestoreSetup,
            RowKind::Button,
            SrcTarget::RestoreSetup,
            row(msg::settings_setup_restore_saved(), restore, msg::settings_setup_restore_detail()),
        ));
    }
    Some(
        section
            .item(SrcTarget::SaveSetup, RowKind::Button, SrcTarget::SaveSetup,
                row(msg::settings_setup_save(), save, msg::settings_setup_save_detail()))
            .item(SrcTarget::RestoreSetup, RowKind::Button, SrcTarget::RestoreSetup,
                row(msg::settings_setup_restore(), restore, msg::settings_setup_restore_detail())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Vec<SavedLib> {
        vec![SavedLib { server: "m".into(), key: 1, name: "Movies".into(), kind: "movie".into() }]
    }

    fn answer(rows: &mut SetupRows, reply: SetupReply) -> Then {
        let (ask, _) = rows.out.take().expect("a request is out");
        rows.answered(ask, reply)
    }

    fn out_with(rows: &mut SetupRows, ask: Ask) {
        let (_reply, answer) = channel();
        rows.out = Some((ask, answer));
    }

    #[test]
    fn a_save_answer_lands_on_the_save_row() {
        let mut rows = SetupRows::new(false);
        out_with(&mut rows, Ask::Save);
        assert_eq!(answer(&mut rows, SetupReply::Saved), Then::Redraw);
        assert_eq!(rows.save, Note::Saved);
        out_with(&mut rows, Ask::Save);
        answer(&mut rows, SetupReply::Failed);
        assert_eq!(rows.save, Note::SaveFailed);
        assert_eq!(rows.restore, Note::Idle, "the other row is untouched");
    }

    #[test]
    fn restore_opens_the_confirm_only_for_a_readable_setup() {
        let mut rows = SetupRows::new(false);
        out_with(&mut rows, Ask::Restore);
        assert_eq!(answer(&mut rows, SetupReply::Found(saved_setup::encode(&setup()))), Then::Confirm(setup()));
        out_with(&mut rows, Ask::Restore);
        assert_eq!(answer(&mut rows, SetupReply::Nothing), Then::Redraw);
        assert_eq!(rows.restore, Note::Nothing, "nothing saved skips the confirm");
        out_with(&mut rows, Ask::Restore);
        answer(&mut rows, SetupReply::Found("not a setup".into()));
        assert_eq!(rows.restore, Note::Nothing, "an unreadable summary is nothing saved");
        out_with(&mut rows, Ask::Restore);
        answer(&mut rows, SetupReply::Failed);
        assert_eq!(rows.restore, Note::RestoreFailed);
    }

    #[test]
    fn first_run_offers_restore_only_once_a_setup_is_found() {
        let mut first = SetupRows::new(true);
        assert!(rows(true, false, Note::Idle, Note::Idle).is_none(), "no row before a setup is found");
        out_with(&mut first, Ask::Probe);
        assert_eq!(answer(&mut first, SetupReply::Nothing), Then::Nothing);
        assert!(first.offered.is_none());
        out_with(&mut first, Ask::Probe);
        assert_eq!(answer(&mut first, SetupReply::Found(saved_setup::encode(&setup()))), Then::Redraw);
        let directory = DirectoryView::empty_for_test();
        let (then, cmd) = first.press_restore(directory);
        assert_eq!(then, Then::Confirm(setup()), "the offered setup is not read again");
        assert!(cmd.is_none());
        assert!(rows(true, true, Note::Idle, Note::Idle).is_some());
    }

    #[test]
    fn a_press_while_a_request_is_out_is_ignored() {
        let mut rows = SetupRows::new(false);
        out_with(&mut rows, Ask::Save);
        let directory = DirectoryView::empty_for_test();
        let (then, cmd) = rows.press_save(directory, &[]);
        assert_eq!(then, Then::Nothing);
        assert!(cmd.is_none());
        let (then, cmd) = rows.press_restore(directory);
        assert_eq!(then, Then::Nothing);
        assert!(cmd.is_none());
    }

    #[test]
    fn with_no_server_of_its_own_save_says_so_and_sends_nothing() {
        let mut rows = SetupRows::new(false);
        let directory = DirectoryView::empty_for_test();
        let (then, cmd) = rows.press_save(directory, &[]);
        assert_eq!(then, Then::Redraw);
        assert!(cmd.is_none());
        assert_eq!(rows.save, Note::Nowhere);
        let (then, cmd) = rows.press_restore(directory);
        assert_eq!(then, Then::Redraw);
        assert!(cmd.is_none());
        assert_eq!(rows.restore, Note::Nothing);
    }

    #[test]
    fn a_dropped_request_reads_as_failed() {
        let mut rows = SetupRows::new(false);
        out_with(&mut rows, Ask::Save);
        assert_eq!(rows.poll(), Then::Redraw, "the sender was dropped with the request");
        assert_eq!(rows.save, Note::SaveFailed);
    }

    #[test]
    fn the_restored_note_counts_what_was_skipped() {
        let mut rows = SetupRows::new(false);
        rows.restored(&Matched { on: vec![0], skipped: 0 });
        assert_eq!(rows.restore, Note::Restored { skipped: 0 });
        rows.restored(&Matched { on: vec![0], skipped: 2 });
        assert_eq!(rows.restore, Note::Restored { skipped: 2 });
        assert!(Note::Restored { skipped: 2 }.line("").contains('2'));
        rows.restored(&Matched { on: vec![], skipped: 3 });
        assert_eq!(rows.restore, Note::NoneFound { skipped: 3 });
    }

    #[test]
    fn every_setup_line_fits_its_column_in_every_language() {
        use plx_platform::i18n::{language_on_this_thread_for_test, SHIPPED};
        use plx_ui::form::FormTable;
        let _g = plx_base::testlock::serial();
        let frame_w = plx_ui::route_screen::RouteLayout::screen().narrative.w;
        let notes = [
            Note::Idle, Note::Working, Note::Saved, Note::SaveFailed, Note::Nowhere, Note::Nothing,
            Note::RestoreFailed, Note::Restored { skipped: 0 }, Note::Restored { skipped: 12 },
            Note::NoneFound { skipped: 12 },
        ];
        let mut out = Vec::new();
        for language in SHIPPED {
            let _guard = language_on_this_thread_for_test(language);
            for note in notes {
                for first_run in [false, true] {
                    let form = rows(first_run, true, note, note).map(|s| Form::new().section(s)).unwrap();
                    let mut table = FormTable::<SrcTarget, SrcTarget, std::convert::Infallible>::new(plx_ui::table_screen::BAND_BASE);
                    table.set(form, None);
                    out.extend(table.table.app_fit_failures(frame_w, &format!("{} {note:?}", language.tag())));
                }
            }
        }
        plx_ui::table::assert_no_fit_failures(&out);
    }
}
