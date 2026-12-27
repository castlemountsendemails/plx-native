//! Finite UI workloads that grade work deferred during motion and completed at rest.
//! Focus is seeded, then ordinary navigation keys drive measured motion. No media
//! activation or Plex viewing-history write is performed.
use crate::app::{bridge::Bridge, App};
use plx_screens::registry::{AppArg, LibraryCmd};
use plx_ui::card_motion_metrics::{self as metrics, Stats};

// The mock warm window demanded more than 8 MiB (persistent 44/50 ready probes).
// 12 MiB fits that window while evicting old windows before 64 source slots recycle.
const PRESSURE_MIB: usize = 12;

/// The eviction scene's ceiling once its warm window has been measured: room for one window and a
/// half, never more than [`PRESSURE_MIB`]. A deeper grid window shows more cards than the head one
/// under its heading band — measured on the dev set, a 6.1 MiB head window against an 8.6 MiB
/// mid-grid one (1.42x) — so one and a half still holds any single window, while the seeds' newer
/// windows push the head's art out. The fixed 12 MiB alone was sized
/// for seeds six rows apart; on a shallow catalog, whose seeds are closer and bring fewer new bytes,
/// it holds nearly the whole grid, and the reversal crosses no evicted art until focus has already
/// landed. Authored bytes in and out, as [`plx_ui::tex::scene_residency_budget`] takes.
fn pressure_ceiling(window_bytes: usize) -> usize {
    (window_bytes + window_bytes / 2).min(PRESSURE_MIB << 20)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Settle, Eviction }
impl Mode {
    fn word(self) -> &'static str { match self { Self::Settle => "settle", Self::Eviction => "eviction" } }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stage { name: &'static str, row: usize, seed: bool, sweep: Option<(usize, usize)>, min_ms: u32, max_ms: u32, needs_art: bool }
impl Stage {
    fn sweep_row(self, elapsed: u32) -> Option<usize> {
        self.sweep.map(|(from, to)| {
            let step = (elapsed / ROW_MS) as usize;
            if from <= to { (from + step).min(to) } else { from.saturating_sub(step).max(to) }
        })
    }
    fn completion(self, elapsed: u32, reached: bool, full: bool) -> Option<bool> {
        let ready = reached && (!self.needs_art || full);
        if elapsed < self.min_ms || !ready && elapsed < self.max_ms { None } else { Some(ready) }
    }
}
const fn hold(name: &'static str, row: usize, seed: bool) -> Stage {
    Stage { name, row, seed, sweep: None, min_ms: 900, max_ms: 8000, needs_art: true }
}
/// A fast sweep of whole rows at one remote-repeat per row, then a grace for its last command.
const fn sweep(name: &'static str, from: usize, to: usize) -> Stage {
    let rows = if from <= to { to - from } else { from - to } as u32;
    Stage { name, row: from, seed: false, sweep: Some((from, to)),
        min_ms: rows * ROW_MS, max_ms: rows * ROW_MS + SWEEP_GRACE_MS, needs_art: false }
}

// The scenes are sized to the catalog they are given, never to one a test server happens to have.
// These are the CAPS they were written against; a larger catalog changes nothing, and a smaller one
// moves the targets in to rows and columns that exist.
const SETTLE_END_ROW: usize = 18;
const EVICTION_END_ROW: usize = 12;
/// One remote key-repeat per row: the sweep's pace, whatever its length.
const ROW_MS: u32 = 125;
/// How long after a sweep's last row its endpoint command may take to land.
const SWEEP_GRACE_MS: u32 = 1000;
/// The Library grid the scene booted into: its rows, and how many rows one screenful spans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Content { rows: usize, per_screen: usize }

/// The catalog is too small for the scene to prove its property at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unfit { what: &'static str, have: usize, need: usize }

fn plan_for(mode: Mode, Content { rows, per_screen }: Content) -> Result<Vec<Stage>, Unfit> {
    match mode {
        Mode::Settle => settle_plan(rows, per_screen),
        Mode::Eviction => eviction_plan(rows, per_screen),
    }
}

/// Warm the grid's head, sweep fast to the deepest row available (at most 18), settle there.
/// The settled window must be art the warm head never put on screen, or the settle's requests
/// and uploads could be answered from the warm window's residents and prove nothing.
fn settle_plan(rows: usize, per_screen: usize) -> Result<Vec<Stage>, Unfit> {
    let end = SETTLE_END_ROW.min(rows.saturating_sub(1));
    if end < per_screen { return Err(Unfit { what: "library-rows", have: rows, need: per_screen + 1 }); }
    Ok(vec![hold("warm", 0, true), sweep("move", 0, end), hold("settle", end, false)])
}

/// Warm three windows — the head, a middle row and the deepest row available (at most 12) — under
/// the pressure ceiling, sweep fast back to the head, and settle there. Each seed must bring a
/// screenful the head never drew, so it is new bytes the ceiling can only admit by evicting.
fn eviction_plan(rows: usize, per_screen: usize) -> Result<Vec<Stage>, Unfit> {
    let end = EVICTION_END_ROW.min(rows.saturating_sub(1));
    let mid = end.div_ceil(2);
    if mid < per_screen || mid >= end { return Err(Unfit { what: "library-rows", have: rows, need: 2 * per_screen }); }
    Ok(vec![
        hold("warm", 0, true), hold("seed1", mid, true), hold("seed2", end, true),
        sweep("reverse", end, 0), hold("settle", 0, false),
    ])
}

#[derive(Default)]
pub(crate) struct Scene {
    checked: bool,
    mode: Option<Mode>,
    stage: usize,
    started: Option<u32>,
    finished: bool,
    /// Derived once, from the catalog the scene actually booted into; empty until it has rows.
    plan: Vec<Stage>,
    /// The texture LRU clock taken after the previous `advance`, i.e. before that iteration's draws.
    mark: u64,
    /// The bytes the last iteration that drew anything used: the working set of the frame a
    /// completion judges. A settled page is not redrawn every iteration, so "since the previous
    /// iteration" alone would usually read zero.
    drawn_bytes: usize,
}
impl Scene {
    fn plan(&self) -> &[Stage] { &self.plan }
    /// What the catalog on screen lets this scene address, once it has arrived.
    fn content(app: &App) -> Option<Content> {
        Bridge::library_grid_extent(&app.pages).map(|(rows, per_screen)| Content { rows, per_screen })
    }
    /// Size the plan to the catalog, or refuse by name a catalog too small to prove anything.
    /// Returns false while the plan cannot run (content not arrived yet, or refused).
    fn derive(&mut self, app: &App, mode: Mode) -> bool {
        if !self.plan.is_empty() { return true; }
        let Some(content) = Self::content(app) else { return false };
        match plan_for(mode, content) {
            Ok(plan) => {
                let targets: Vec<String> = plan.iter().map(|stage| format!("{}@row{}", stage.name, stage.row)).collect();
                plx_base::eventlog::log(&format!("poster-gate: kind={} phase=planned content={content:?} stages={}", mode.word(), targets.join(",")));
                self.plan = plan;
                true
            }
            Err(Unfit { what, have, need }) => {
                self.finished = true;
                plx_base::eventlog::log(&format!("poster-gate: kind={} phase=unfit what={what} have={have} need={need}", mode.word()));
                false
            }
        }
    }
    fn arm(&mut self) {
        if self.checked { return; }
        self.checked = true;
        self.mode = match plx_base::devtrig::read("postergate").as_deref().map(str::trim) {
            Some("settle") => Some(Mode::Settle), Some("eviction") => Some(Mode::Eviction), _ => None,
        };
        if let Some(mode) = self.mode {
            metrics::arm();
            // The measured pressure ceiling fits the warm window, but evicts old windows before
            // the source's 64 identities recycle. This is the real cache's byte-LRU
            // transition, not a test setter manufacturing P_EVICTED slots. The eviction scene
            // tightens it to its measured window once warm (pressure_ceiling).
            if mode != Mode::Settle { plx_ui::tex::scene_residency_budget(PRESSURE_MIB << 20); }
            plx_base::eventlog::log(&format!("poster-gate: kind={} phase=armed budget_mib={}", mode.word(), if mode == Mode::Settle { plx_ui::tex::TEX_RESIDENT_BYTES_MAX >> 20 } else { PRESSURE_MIB }));
        }
    }
    fn positioned(app: &App, row: usize) -> bool {
        Bridge::library_grid_position(&app.pages).is_some_and(|(r, _)| r == row)
    }
    fn drive(app: &mut App, row: usize, seed: bool, now: u32) {
        if Self::positioned(app, row) { return; }
        if seed {
            Bridge::library_command(&mut app.pages, LibraryCmd::FocusGrid { row, col: 0 });
            return;
        }
        use plx_machine::machine::{Key, Tick};
        if let Some((current, _)) = Bridge::library_grid_position(&app.pages) {
            let key = if current < row { Key::Down } else { Key::Up };
            app.inputs.extend(crate::app::bridge::script_key(key, Tick { ms: now, dt_us: 0 }));
        }
    }
    fn start_stage(&mut self, now: u32) -> u32 {
        *self.started.get_or_insert_with(|| {
            metrics::arm();
            now
        })
    }
    fn finish_stage(&mut self, now: u32) {
        self.stage += 1;
        self.started = None;
        if self.stage == self.plan().len() {
            // The final report includes the last completed present. Later draws
            // are outside this finite scene; there is no successor to reset for.
            self.finished = true;
            plx_base::eventlog::log(&format!("poster-gate: kind={} phase=done", self.mode.unwrap().word()));
        } else {
            // advance() reports before this iteration draws. Transfer ownership
            // now: waiting until the next tick would erase the intervening
            // requests, uploads and present from both phases' reports.
            metrics::arm();
            self.started = Some(now);
        }
    }
    fn advance(&mut self, app: &mut App, now: u32) {
        self.arm();
        let Some(mode) = self.mode else { return };
        if self.finished { return; }
        if !matches!(app.route(), AppArg::Library) || !self.derive(app, mode) { return; }
        let stage = self.plan()[self.stage];
        let start = self.start_stage(now);
        let elapsed = now.wrapping_sub(start);
        let row = stage.sweep_row(elapsed).unwrap_or(stage.row);
        // Seed only warm windows. All measured movement and the final natural
        // settle follow the same key path as a remote; reseating would jump scroll.
        Self::drive(app, row, stage.seed, now);
        let stats = metrics::snapshot();
        let reached = Self::positioned(app, row);
        let Some(ready) = stage.completion(elapsed, reached, stats.full()) else { return };
        let window = self.drawn_bytes / plx_ui::tex::render_area();
        report(mode.word(), stage.name, elapsed, stats, ready, window);
        if !ready {
            self.finished = true;
            plx_base::eventlog::log(&format!("poster-gate: kind={} phase=failed reason=target-or-art", mode.word()));
            return;
        }
        if mode == Mode::Eviction && self.stage == 0 {
            // Size the pressure to the window the catalog actually drew (see pressure_ceiling).
            // Still the real cache's byte-LRU: the seeds' own uploads are what evict.
            let ceiling = pressure_ceiling(window);
            plx_ui::tex::scene_residency_budget(ceiling);
            plx_base::eventlog::log(&format!("poster-gate: kind={} phase=ceiling window_kib={} budget_kib={}", mode.word(), window >> 10, ceiling >> 10));
        }
        self.finish_stage(now);
    }
}
fn report(kind: &str, phase: &str, ms: u32, s: Stats, complete: bool, window: usize) {
    plx_base::eventlog::log(&format!("poster-gate: kind={kind} phase={phase} ms={ms} frames={} draws={} ready={} moving={} moving_frames={} moving_ms={} unknown={} requested={} requested_moving={} refused_new={} refused_evicted={} refused_retry={} rearmed={} uploads={} lost={} last_draws={} last_ready={} complete={} window_kib={} resident_kib={}",
        s.frames, s.draws, s.ready, s.moving, s.moving_frames, s.moving_last_ms.wrapping_sub(s.moving_first_ms), s.unknown,
        s.requested, s.requested_moving, s.refused_new, s.refused_evicted, s.refused_retry, s.rearmed, s.uploads, s.lost, s.last_draws, s.last_ready, complete as u8,
        window >> 10, (plx_ui::tex::resident_bytes() / plx_ui::tex::render_area()) >> 10));
}
pub(crate) fn tick(app: &mut App, now: u32) {
    let mut scene = std::mem::take(&mut app.scenarios.poster_gate);
    if scene.mode.is_some() && !scene.finished {
        let used = plx_ui::tex::bytes_used_since(scene.mark);
        if used > 0 { scene.drawn_bytes = used; }
    }
    scene.advance(app, now);
    if scene.mode.is_some() && !scene.finished { scene.mark = plx_ui::tex::use_clock(); }
    app.scenarios.poster_gate = scene;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn boundary_frame(now: u32) {
        metrics::frame();
        let _scope = plx_ui::card_motion::Scope::moving_for_test();
        for _ in 0..6 { metrics::draw(true); }
        // Deliberately inject forbidden fast work. A gate must retain it even
        // when this is the first draw after a phase reports its completion.
        metrics::request();
        metrics::refused(metrics::Refused::Evicted);
        metrics::rearmed();
        metrics::upload();
        metrics::evicted();
        metrics::presented(now);
    }
    /// A catalog at least as large as every cap: the plans the scenes were written against.
    fn large(mode: Mode) -> Vec<Stage> {
        plan_for(mode, Content { rows: 26, per_screen: 3 }).unwrap()
    }
    #[test]
    fn every_phase_owns_its_handoff_draw_before_the_next_tick() {
        for mode in [Mode::Settle, Mode::Eviction] {
            let mut scene = Scene { checked: true, mode: Some(mode), plan: large(mode), ..Scene::default() };
            for stage in 0..scene.plan().len() - 1 {
                scene.stage = stage;
                scene.started = None;
                scene.start_stage(1000);
                boundary_frame(1016);
                let previous = metrics::snapshot();
                assert_eq!(previous.frames, 1);
                scene.finish_stage(1032);
                // advance() runs before draw/upload/swap in app::run. This draw
                // must be owned immediately; the next tick is already too late.
                boundary_frame(1032);
                let next_start = scene.start_stage(1048);
                let next = metrics::snapshot();
                assert_eq!(next.requested_moving, 1, "{mode:?} stage {stage}: lost fast admission at handoff");
                assert_eq!((next.frames, next.moving_frames, next.uploads), (1, 1, 1));
                assert_eq!((next.refused_evicted, next.rearmed, next.lost), (1, 1, 1));
                assert_eq!((next.draws, next.ready, next.last_draws, next.last_ready), (6, 6, 6, 6));
                assert!(next.full());
                assert_eq!(next_start, 1032);
            }
        }
    }
    #[test]
    fn final_phase_keeps_its_last_present_and_does_not_arm_another_phase() {
        let mut scene = Scene { checked: true, mode: Some(Mode::Settle), plan: large(Mode::Settle), ..Scene::default() };
        scene.stage = scene.plan().len() - 1;
        scene.start_stage(1000);
        boundary_frame(1016);
        scene.finish_stage(1032);
        assert!(scene.finished);
        assert!(scene.plan().get(scene.stage).is_none());
        assert_eq!(scene.started, None);
        let final_stats = metrics::snapshot();
        assert_eq!((final_stats.frames, final_stats.requested_moving, final_stats.uploads), (1, 1, 1));
        assert!(final_stats.full());
    }
    #[test]
    fn sweeps_stop_at_their_own_end_and_reverse_over_seeded_rows() {
        let (settle, eviction) = (large(Mode::Settle), large(Mode::Eviction));
        assert_eq!(settle[1].sweep_row(0), Some(0));
        assert_eq!(settle[1].sweep_row(2250), Some(18));
        assert_eq!(settle[1].sweep_row(9000), Some(18));
        assert_eq!(eviction[3].sweep_row(0), Some(12));
        assert_eq!(eviction[3].sweep_row(750), Some(6));
        assert_eq!(eviction[3].sweep_row(1500), Some(0));
        // The endpoint command lands on a later dispatch turn; do not timeout on
        // the very iteration that first queued it.
        assert_eq!(settle[1].completion(2250, false, false), None);
        assert_eq!(settle[1].completion(2266, true, false), Some(true));
    }
    #[test]
    fn settling_requires_a_full_new_draw_and_has_a_finite_failure_deadline() {
        let s = large(Mode::Settle)[2];
        assert_eq!(s.completion(899, true, true), None);
        assert_eq!(s.completion(900, true, false), None);
        assert_eq!(s.completion(900, false, true), None);
        assert_eq!(s.completion(900, true, true), Some(true));
        assert_eq!(s.completion(8000, true, false), Some(false));
    }
    fn rows(plan: &[Stage]) -> Vec<(&'static str, usize)> { plan.iter().map(|stage| (stage.name, stage.row)).collect() }
    #[test]
    fn a_large_catalog_keeps_the_plans_the_scenes_were_written_against() {
        let settle = large(Mode::Settle);
        assert_eq!(rows(&settle), [("warm", 0), ("move", 0), ("settle", 18)]);
        assert_eq!((settle[1].sweep, settle[1].min_ms, settle[1].max_ms), (Some((0, 18)), 2250, 3250));
        let eviction = large(Mode::Eviction);
        assert_eq!(rows(&eviction), [("warm", 0), ("seed1", 6), ("seed2", 12), ("reverse", 12), ("settle", 0)]);
        assert_eq!((eviction[3].sweep, eviction[3].min_ms, eviction[3].max_ms), (Some((12, 0)), 1500, 2500));
    }
    #[test]
    fn a_small_catalog_moves_every_target_in_to_rows_and_columns_that_exist() {
        // 37 items in a six-column grid: rows 0..=6. Every target must exist, the sweeps keep
        // their per-row pace, and each seed still brings a screenful the head never drew.
        let settle = settle_plan(7, 3).unwrap();
        assert_eq!(rows(&settle), [("warm", 0), ("move", 0), ("settle", 6)]);
        assert_eq!((settle[1].sweep, settle[1].min_ms, settle[1].max_ms), (Some((0, 6)), 750, 1750));
        let eviction = eviction_plan(7, 3).unwrap();
        assert_eq!(rows(&eviction), [("warm", 0), ("seed1", 3), ("seed2", 6), ("reverse", 6), ("settle", 0)]);
        assert_eq!((eviction[3].sweep, eviction[3].min_ms, eviction[3].max_ms), (Some((6, 0)), 750, 1750));
    }
    #[test]
    fn a_catalog_too_small_to_prove_anything_is_refused_by_name() {
        // Settle: the settled row must lie beyond the head's screenful.
        assert_eq!(settle_plan(3, 3), Err(Unfit { what: "library-rows", have: 3, need: 4 }));
        assert_eq!(settle_plan(4, 3).map(|plan| plan[2].row), Ok(3));
        // Eviction: the middle seed must lie beyond the head's screenful, the deepest beyond it.
        assert_eq!(eviction_plan(5, 3), Err(Unfit { what: "library-rows", have: 5, need: 6 }));
        assert_eq!(eviction_plan(6, 3).map(|plan| (plan[1].row, plan[2].row)), Ok((3, 5)));
        assert_eq!(eviction_plan(1, 3).map(|_| ()), Err(Unfit { what: "library-rows", have: 1, need: 6 }));
    }
    #[test]
    fn the_pressure_ceiling_holds_a_window_and_a_half_and_never_exceeds_twelve_mib() {
        let mib = 1 << 20;
        assert_eq!(pressure_ceiling(4 * mib), 6 * mib, "a shallow catalog's small window: 1.5x");
        assert_eq!(pressure_ceiling(8 * mib), PRESSURE_MIB << 20, "the deep plan keeps its 12 MiB");
        assert_eq!(pressure_ceiling(20 * mib), PRESSURE_MIB << 20);
    }
}
