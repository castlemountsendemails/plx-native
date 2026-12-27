//! Semantic deferred transactions for the grid fade scope.

use plx_data::stores::browse::ListingView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GridTarget {
    pub epoch: u32,
    pub sid: plx_plex::plex::ServerId,
    pub section: i64,
    pub query: u32,
}

impl GridTarget {
    pub(super) fn from_view(view: ListingView<'_>) -> Option<Self> {
        let id = view.id()?;
        Some(Self { epoch: id.epoch, sid: id.sid, section: id.section, query: id.query })
    }

    pub(super) fn matches(&self, view: ListingView<'_>) -> bool {
        Self::from_view(view).as_ref() == Some(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GridAction {
    Sort { key: String, desc: bool },
    Unwatched { desired: bool },
    Genre { id: Option<String> },
    LibraryType(plx_data::browse::LibraryType),
}

#[derive(Clone, Debug, Default)]
pub(super) struct PendingTransactions {
    grid: Option<(GridTarget, GridAction)>,
}

impl PendingTransactions {
    pub(super) fn grid(&self) -> Option<&(GridTarget, GridAction)> { self.grid.as_ref() }

    pub(super) fn request_grid(&mut self, target: GridTarget, action: GridAction) {
        self.grid = Some((target, action));
    }

    pub(super) fn cancel(&mut self) {
        self.grid = None;
    }

    pub(super) fn flush(&mut self) -> Option<(GridTarget, GridAction)> {
        self.grid.take()
    }
}

pub(super) const SHAPE: &str = "PendingTransactions{grid:Option<{target:{epoch:u32,sid:u32,section:u64,query:u32},action:Sort{key:str,desc:bool}|Unwatched{desired:bool}|Genre{id:Option<str>}|LibraryType{code:u32}}>}";

impl plx_machine::machine::LogicalState for PendingTransactions {
    fn write(&self, c: &mut plx_machine::machine::Canon) {
        let Self { grid } = self;
        c.option(grid.as_ref(), |c, (target, action)| {
            let GridTarget { epoch, sid, section, query } = target;
            c.u32(*epoch).u32(u32::from(sid.raw())).u64(*section as u64).u32(*query);
            match action {
                GridAction::Sort { key, desc } => { c.u32(0).str(key).bool(*desc); }
                GridAction::Unwatched { desired } => { c.u32(1).bool(*desired); }
                GridAction::Genre { id } => { c.u32(2).option(id.as_deref(), |c, id| { c.str(id); }); }
                GridAction::LibraryType(kind) => { c.u32(3).u32(kind.code()); }
            }
        });
    }
    fn probe(&self, out: &mut String) { out.push_str("library_pending"); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(query: u32) -> GridTarget {
        GridTarget {
            epoch: 7,
            sid: plx_plex::plex::ServerId::from_raw(2),
            section: 42,
            query,
        }
    }

    #[test]
    fn newest_request_supersedes_the_one_before_it() {
        let mut pending = PendingTransactions::default();
        pending.request_grid(grid(9), GridAction::Genre { id: Some("7".into()) });
        pending.request_grid(grid(9), GridAction::Sort { key: "titleSort".into(), desc: true });
        assert_eq!(pending.grid(), Some(&(grid(9), GridAction::Sort { key: "titleSort".into(), desc: true })));
    }

    #[test]
    fn unwatched_action_records_desired_value_not_a_toggle() {
        assert_ne!(
            GridAction::Unwatched { desired: true },
            GridAction::Unwatched { desired: false }
        );
    }
}
