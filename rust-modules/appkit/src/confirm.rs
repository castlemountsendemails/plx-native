//! A yes/no confirm a screen hosts: a `DecisionAlert` with Cancel focused first, whose two answers
//! form the host's only focus group while it is open. The card menu's Delete and Favorite
//! libraries' Restore setup ask through it.
//!
//! The host routes its events through [`Confirm::step`] first and asks the `Focusable` hooks here
//! before its own; each answers `None` (or `Verdict::Pass`) while the confirm is closed.

use std::borrow::Cow;
use std::cell::Cell;
use std::ffi::CStr;

use plx_machine::machine::{
    Cx, Delivery, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, Host, InputEvent, InputKind, Key, MachineId,
};
use plx_ui::decision_alert::{Answers, Choice, DecisionAlert};
use plx_ui::screen::{
    Activate, AxisMask, Dir, DrawFrame, EdgeRule, ElemKind, Enter, FocusTarget, GroupKind, GroupSpec, Hover, Placed,
    ScreenEvent, Seat, Step, Stop,
};
use plx_ui::{Painter, Rect};

/// What the confirm asks, and where its answers sit in the host's focus space. The group and the
/// two element ids must collide with nothing else the host focuses.
#[derive(Clone, Copy)]
pub struct Spec {
    pub question: &'static CStr,
    pub cancel_label: &'static CStr,
    pub affirm_label: &'static CStr,
    pub group: GroupId,
    pub cancel: u32,
    pub affirm: u32,
}

/// What [`Confirm::step`] made of an event.
pub enum Verdict {
    /// Not the confirm's: the host handles the event as it always does.
    Pass,
    /// The confirm decided the event; return this.
    Done(Handled),
    /// The person answered: `true` is the affirm answer, `false` is Cancel or Back.
    Answer(bool),
}

pub struct Confirm {
    spec: Spec,
    alert: DecisionAlert,
    /// The answers' rects as last drawn; the `Focusable` hooks answer with `&self`.
    frames: Cell<Option<(Rect, Rect)>>,
}

impl Confirm {
    pub const fn new(spec: Spec) -> Self {
        Self { spec, alert: DecisionAlert::new(), frames: Cell::new(None) }
    }

    /// Open: focus belongs to the answers. The input gate.
    pub fn is_open(&self) -> bool {
        self.alert.is_open()
    }

    /// Open or still fading out: the draw and pointer-trap gate.
    pub fn visible(&self) -> bool {
        self.alert.visible()
    }

    fn owns(&self, elem: u32) -> bool {
        elem == self.spec.cancel || elem == self.spec.affirm
    }

    /// Ask, seating focus on Cancel (every `DecisionAlert` open starts there, so an OK held
    /// through the press that opened it never answers yes). `to` is the machine that owns the
    /// host's focus: the host itself on a top-level page, the surface on a Settings page.
    pub fn open<H: Host>(&mut self, body: Vec<Cow<'static, str>>, to: MachineId, fx: &mut Effects<'_, H>) {
        self.alert.open_card(self.spec.question, body, Answers::Two);
        fx.push(Fx::Deliver(
            to,
            Delivery::Screen(ScreenEvent::Enter(Enter::Fresh { focus: FocusTarget::ContainerGroup(self.spec.group) })),
        ));
    }

    pub fn update(&mut self, dt: f32) {
        self.alert.update(dt);
    }

    fn answer(&mut self, affirm: bool) -> Verdict {
        self.alert.dismiss();
        Verdict::Answer(affirm)
    }

    /// Route one screen event through the confirm first. While open it answers its own keys (Back
    /// is Cancel; Up and Down go nowhere), follows focus between its answers and takes the press on
    /// one; while it fades out every key, click and commit is swallowed, so nothing under the
    /// dissolving panel fires through it.
    pub fn step<H: Host<Elem = u32>>(&mut self, ev: &ScreenEvent<H>, cx: &Cx<'_, H>) -> Verdict {
        match ev {
            ScreenEvent::FocusMoved { to, .. } if self.is_open() && self.owns(to.elem) => {
                self.alert.set_choice(if to.elem == self.spec.affirm { Choice::Destructive } else { Choice::Cancel });
                Verdict::Done(Handled::Yes)
            }
            ScreenEvent::Activate(_) if self.visible() => Verdict::Done(Handled::Yes),
            ScreenEvent::PressCommit(_) => match cx.focus.current.map(|k| k.elem) {
                // Gate on still being OPEN: a Back queued ahead of an armed commit has already
                // answered, and the stale focus key must not answer twice.
                Some(elem) if self.owns(elem) && self.is_open() => self.answer(elem == self.spec.affirm),
                _ if self.visible() => Verdict::Done(Handled::Yes),
                _ => Verdict::Pass,
            },
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, edge, .. }, .. }) if self.visible() => {
                if !self.is_open() {
                    return Verdict::Done(Handled::Yes);
                }
                match key {
                    Key::Back if *edge == Edge::Down => self.answer(false),
                    Key::Back | Key::Up | Key::Down => Verdict::Done(Handled::Yes),
                    _ => Verdict::Done(Handled::No),
                }
            }
            _ => Verdict::Pass,
        }
    }

    fn key(entry: EntryId, elem: u32) -> FocusKey<u32> {
        FocusKey { entry, elem }
    }

    fn rect(&self, elem: u32) -> Rect {
        self.frames
            .get()
            .map(|(cancel, affirm)| if elem == self.spec.affirm { affirm } else { cancel })
            .unwrap_or(Rect::FULL)
    }

    /// `Focusable::groups`: while open the answers are the ONLY group; `true` means the host adds none.
    pub fn groups(&self, out: &mut Vec<GroupSpec>) -> bool {
        if !self.is_open() {
            return false;
        }
        out.push(GroupSpec {
            id: self.spec.group,
            kind: GroupKind::Row { wrap: false },
            seat: Seat::First,
            reachable: AxisMask::BOTH,
            edge: [EdgeRule::Stop; 4],
            extent: self.rect(self.spec.cancel).union(self.rect(self.spec.affirm)),
            len: 2,
            elem: ElemKind::Control,
        });
        true
    }

    /// `Focusable::group_of`: `Some(answer)` while open, `Some(None)` for a key that is not an
    /// answer (unfocusable now), `None` when closed (the host's).
    pub fn group_of(&self, key: u32) -> Option<Option<GroupId>> {
        self.is_open().then(|| self.owns(key).then_some(self.spec.group))
    }

    /// `Focusable::neighbour` while open: Left and Right between the two answers.
    pub fn neighbour(&self, key: FocusKey<u32>, dir: Dir) -> Option<Step<u32>> {
        if !self.is_open() {
            return None;
        }
        Some(match dir {
            Dir::Right if key.elem == self.spec.cancel => Step::Move(Self::key(key.entry, self.spec.affirm)),
            Dir::Left if key.elem == self.spec.affirm => Step::Move(Self::key(key.entry, self.spec.cancel)),
            _ => Step::Edge,
        })
    }

    /// `Focusable::place` while open.
    pub fn place(&self, key: u32) -> Option<Option<Placed>> {
        if !self.is_open() {
            return None;
        }
        Some(self.owns(key).then(|| {
            let rect = self.rect(key);
            Placed { rect, rest_rect: rect, clip: Rect::FULL, index: Some((key == self.spec.affirm) as u32) }
        }))
    }

    /// `Focusable::reconcile` while open: a stray key bounces to the answer the alert stands on.
    pub fn reconcile(&self, want: FocusKey<u32>) -> Option<FocusKey<u32>> {
        if !self.is_open() {
            return None;
        }
        if self.owns(want.elem) {
            return Some(want);
        }
        Some(Self::key(want.entry, match self.alert.choice() {
            Choice::Cancel => self.spec.cancel,
            Choice::Destructive => self.spec.affirm,
        }))
    }

    /// `Focusable::seat` for the answers' group: Cancel.
    pub fn seat(&self, g: GroupId, entry: EntryId) -> Option<FocusKey<u32>> {
        (g == self.spec.group).then(|| Self::key(entry, self.spec.cancel))
    }

    /// Draw over the host, and register the answers' stops once the sheet has settled.
    pub fn draw<H: Host<Elem = u32>>(&mut self, f: &mut DrawFrame<'_, '_, H>, entry: EntryId) {
        if !self.alert.visible() {
            return;
        }
        self.alert.draw_scrim();
        self.alert.draw(self.spec.cancel_label, self.spec.affirm_label, f.measure);
        let frames = self.alert.frames(f.measure);
        self.frames.set(Some(frames));
        if self.alert.is_open() && self.alert.settled() {
            for (elem, rect) in [(self.spec.cancel, frames.0), (self.spec.affirm, frames.1)] {
                f.stop(
                    Painter::root(),
                    Stop {
                        key: Self::key(entry, elem),
                        rect,
                        rest_rect: rect,
                        clip: Rect::FULL,
                        hover: Hover::Focus,
                        activate: Activate::Press,
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            question: c"Sure?",
            cancel_label: c"Cancel",
            affirm_label: c"Yes",
            group: GroupId(7),
            cancel: 100,
            affirm: 101,
        }
    }

    /// While closed the confirm claims nothing, so the host's own hooks answer.
    #[test]
    fn closed_it_claims_nothing() {
        let c = Confirm::new(spec());
        let mut out = Vec::new();
        assert!(!c.groups(&mut out) && out.is_empty());
        assert!(c.group_of(100).is_none() && c.place(100).is_none());
        assert!(c.reconcile(FocusKey { entry: EntryId(0), elem: 1 }).is_none());
        assert!(c.neighbour(FocusKey { entry: EntryId(0), elem: 100 }, Dir::Right).is_none());
    }

    /// The seat is Cancel, in the spec's own group only.
    #[test]
    fn the_seat_is_cancel_in_its_own_group() {
        let c = Confirm::new(spec());
        assert_eq!(c.seat(GroupId(7), EntryId(3)).map(|k| k.elem), Some(100));
        assert!(c.seat(GroupId(1), EntryId(3)).is_none());
    }
}
