//! The confirm the card menu's Delete row opens: the shared `plx_appkit::confirm`, Cancel focused
//! first. The menu does not dismiss on the Delete row; only the Delete answer reports the action.
//! The alert's question must be `'static`, so it is a fixed line and the item's title and what is
//! deleted ride in the body paragraphs.

use std::borrow::Cow;
use std::os::raw::c_int;

use plx_machine::machine::GroupId;
use plx_platform::i18n::msg;

pub use plx_appkit::confirm::Verdict;

/// The menu's confirm.
pub type DeleteConfirm = plx_appkit::confirm::Confirm;

/// The answers' elements. The menu's own group is `GroupId(0)` and its row keys are 1 to 12, so
/// these and `GroupId(1)` collide with nothing.
pub(super) const CANCEL: u32 = 100;
pub(super) const AFFIRM: u32 = 101;

pub fn new() -> DeleteConfirm {
    DeleteConfirm::new(plx_appkit::confirm::Spec {
        question: msg::browse_menu_delete_question_c(),
        cancel_label: msg::settings_cancel_c(),
        affirm_label: msg::settings_delete_c(),
        group: GroupId(1),
        cancel: CANCEL,
        affirm: AFFIRM,
    })
}

/// The body paragraphs: the title, then what is deleted. A movie says how many versions when there
/// are several; a show says how many episodes when the server gave a count.
pub fn paragraphs(title: &str, kind: c_int, versions: u32, leaf_count: Option<u32>) -> Vec<Cow<'static, str>> {
    let scope: Cow<'static, str> = match kind {
        1 => match leaf_count.filter(|&n| n > 0) {
            Some(n) => Cow::Owned(msg::browse_menu_delete_show(i64::from(n))),
            None => Cow::Borrowed(msg::browse_menu_delete_show_all()),
        },
        _ if versions > 1 => Cow::Owned(msg::browse_menu_delete_versions(i64::from(versions))),
        _ => Cow::Borrowed(msg::browse_menu_delete_movie()),
    };
    vec![Cow::Owned(title.to_string()), scope]
}

#[cfg(test)]
mod tests {
    use super::*;
    use plx_machine::machine::{EntryId, FocusKey};

    /// The body names the title first, then what goes: one version says nothing about versions,
    /// several name the count, a show names its episodes (or all of them when the count is unknown).
    #[test]
    fn the_body_names_the_title_and_what_is_deleted() {
        let text = |kind, versions, leaves| {
            paragraphs("Heat", kind, versions, leaves).iter().map(|p| p.to_string()).collect::<Vec<_>>()
        };
        let one = text(0, 1, None);
        assert_eq!(one[0], "Heat");
        assert_eq!(one[1], msg::browse_menu_delete_movie());
        assert_eq!(text(0, 0, None)[1], msg::browse_menu_delete_movie(), "no Media is one version");
        let several = text(0, 3, None);
        assert_eq!(several[1], msg::browse_menu_delete_versions(3));
        assert!(several[1].contains('3'));
        let show = text(1, 0, Some(24));
        assert_eq!(show[1], msg::browse_menu_delete_show(24));
        assert!(show[1].contains("24"));
        assert_eq!(text(1, 0, None)[1], msg::browse_menu_delete_show_all());
        assert_eq!(text(1, 0, Some(0))[1], msg::browse_menu_delete_show_all(), "0 episodes is no count");
    }

    /// While closed the confirm claims nothing, so the menu's own hooks answer.
    #[test]
    fn closed_it_claims_nothing() {
        let c = new();
        let mut out = Vec::new();
        assert!(!c.groups(&mut out) && out.is_empty());
        assert!(c.group_of(CANCEL).is_none() && c.place(CANCEL).is_none() && c.reconcile(FocusKey { entry: EntryId(0), elem: 1 }).is_none());
    }
}
