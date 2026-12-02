//! Which tiles a frame asks for, which the cache keeps, and which it drops.
//!
//! The cache has a byte budget, and three readers ask it for tiles: the
//! view, the samplings of the picture and the preview. A tile that a reader
//! still asks for must not be dropped to make room, because the reader asks
//! for it again on the next frame and it loads again: the canvas then loads
//! and drops the same tiles without end, and a sampling whose tiles are
//! dropped before it draws them never completes.
//!
//! So every frame sorts its tiles into three kinds:
//!
//! - **Needed**: the tiles the view draws, their coarser fallback, the tiles
//!   each sampling holds and the preview's. The cache keeps them even when
//!   they take it over its budget. A sampling holds a few tiles at a time
//!   ([`SAMPLING_TILES_HELD`]), so what it adds is bounded.
//! - **Ahead**: the ring of tiles past the view's edge, loaded so that a pan
//!   finds them. They are asked for only while the needed tiles leave room
//!   for them in the budget, and they are the last tiles dropped.
//! - **Every other tile** in the cache is left from an earlier view or a
//!   patch already read. These are dropped first, least recently drawn
//!   first.
//!
//! These functions hold no GPU state, so the rules are tested without one.

use crate::synth::TileKey;
use std::collections::HashSet;

/// The tiles one sampling holds in the cache at once, at most: the tiles of
/// the next patches it reads. A patch with more tiles than this is still
/// held whole.
pub(crate) const SAMPLING_TILES_HELD: usize = 16;

/// The tiles the view asks for in one frame.
#[derive(Clone, Default)]
pub(crate) struct ViewTiles {
    /// The coarser tiles drawn where a visible tile is not loaded yet.
    pub fallback: Vec<TileKey>,
    /// The visible tiles, nearest the centre first.
    pub visible: Vec<TileKey>,
    /// One ring of tiles past the view's edge.
    pub ring: Vec<TileKey>,
}

/// What one frame asks of the tile cache.
#[derive(Default)]
pub(crate) struct FramePlan {
    /// The tiles to load, most urgent first.
    pub wanted: Vec<TileKey>,
    /// The tiles the cache keeps whatever its budget.
    pub needed: HashSet<TileKey>,
    /// The ring tiles the budget has room for: the last tiles dropped.
    pub ahead: HashSet<TileKey>,
    /// How many tiles the view waits for.
    pub loading_for_view: u32,
    /// How many tiles each sampling waits for. A tile two readers wait
    /// for is counted for each.
    pub loading_for_samplings: [u32; 4],
    /// How many tiles the preview waits for.
    pub loading_for_preview: u32,
}

/// Sorts a frame's tiles: what to load, what to keep and what may be
/// loaded ahead. `samplings` and `preview` are the tiles those readers
/// hold. `pinned` are the tiles the cache never drops. `budget_tiles` is
/// how many tiles the cache's budget holds, and `loaded` tells whether a
/// tile is in the cache.
pub(crate) fn plan_frame(
    view: &ViewTiles,
    samplings: [&[TileKey]; 4],
    preview: &[TileKey],
    pinned: &HashSet<TileKey>,
    budget_tiles: usize,
    loaded: &dyn Fn(TileKey) -> bool,
) -> FramePlan {
    let mut plan = FramePlan::default();
    let mut wanted_set: HashSet<TileKey> = HashSet::new();
    // Asks for `key` unless it is loaded; returns whether it is still to
    // load. A tile two readers wait for is asked for once.
    let mut ask = |plan: &mut FramePlan, key: TileKey| -> bool {
        if loaded(key) {
            return false;
        }
        if wanted_set.insert(key) {
            plan.wanted.push(key);
        }
        true
    };
    for key in view.fallback.iter().chain(&view.visible) {
        plan.needed.insert(*key);
        if ask(&mut plan, *key) {
            plan.loading_for_view += 1;
        }
    }
    // The readers' tiles are counted before the ring is given room, and
    // asked for after it, so the view's tiles load first.
    for key in samplings.iter().copied().flatten().chain(preview) {
        plan.needed.insert(*key);
    }
    let needed = plan.needed.union(pinned).count();
    let room = budget_tiles.saturating_sub(needed);
    for key in view
        .ring
        .iter()
        .filter(|key| !plan.needed.contains(key) && !pinned.contains(key))
        .take(room)
    {
        plan.ahead.insert(*key);
    }
    for key in &view.ring {
        if plan.ahead.contains(key) && ask(&mut plan, *key) {
            plan.loading_for_view += 1;
        }
    }
    for (at, held) in samplings.iter().enumerate() {
        for key in *held {
            if ask(&mut plan, *key) {
                plan.loading_for_samplings[at] += 1;
            }
        }
    }
    for key in preview {
        if ask(&mut plan, *key) {
            plan.loading_for_preview += 1;
        }
    }
    plan
}

/// The tiles to drop so that a cache holding `tiles`, each with the frame
/// it was last drawn in, is `over` tiles smaller. A tile `plan` needs, a
/// pinned tile and a tile drawn in `frame` are never dropped, so fewer than
/// `over` tiles may be returned. The tiles loaded ahead are dropped last.
pub(crate) fn tiles_to_drop(
    tiles: impl Iterator<Item = (TileKey, u64)>,
    frame: u64,
    over: usize,
    plan: &FramePlan,
    pinned: &HashSet<TileKey>,
) -> Vec<TileKey> {
    if over == 0 {
        return Vec::new();
    }
    let mut candidates: Vec<(bool, u64, TileKey)> = tiles
        .filter(|(key, last_used)| {
            *last_used < frame && !pinned.contains(key) && !plan.needed.contains(key)
        })
        .map(|(key, last_used)| (plan.ahead.contains(&key), last_used, key))
        .collect();
    candidates.sort_unstable();
    candidates
        .into_iter()
        .take(over)
        .map(|(_, _, key)| key)
        .collect()
}

/// What a sampling does in one call.
#[derive(Default)]
pub(crate) struct SamplingPlan {
    /// The tiles the sampling holds in the cache until its next call: those
    /// of the next patches it reads.
    pub held: Vec<TileKey>,
    /// The patches whose tiles are all loaded, by index, in order.
    pub ready: Vec<usize>,
}

/// Chooses the patches a sampling works on next. `patches` are the patches
/// not read yet, each with its index and its tiles. The sampling holds the
/// tiles of the first patches, up to `hold` tiles, and always those of the
/// first patch, so each patch's tiles are in the cache together and the
/// sampling always makes progress.
pub(crate) fn plan_sampling(
    patches: impl Iterator<Item = (usize, Vec<TileKey>)>,
    hold: usize,
    loaded: &dyn Fn(TileKey) -> bool,
) -> SamplingPlan {
    let mut plan = SamplingPlan::default();
    for (index, keys) in patches {
        let new = keys.iter().filter(|key| !plan.held.contains(key)).count();
        if !plan.held.is_empty() && plan.held.len() + new > hold {
            break;
        }
        for key in &keys {
            if !plan.held.contains(key) {
                plan.held.push(*key);
            }
        }
        if keys.iter().all(|key| loaded(*key)) {
            plan.ready.push(index);
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn key(level: u8, x: u16, y: u16) -> TileKey {
        TileKey { level, x, y }
    }

    /// A rectangle of level-0 tiles, row by row.
    fn block(x0: u16, y0: u16, across: u16, down: u16) -> Vec<TileKey> {
        (y0..y0 + down)
            .flat_map(|y| (x0..x0 + across).map(move |x| key(0, x, y)))
            .collect()
    }

    /// A model of the canvas: the cache as the frame each tile was last
    /// drawn in, the workers as a queue that loads `uploads` tiles a frame,
    /// and one sampling of `patches`.
    struct Model {
        cache: HashMap<TileKey, u64>,
        pinned: HashSet<TileKey>,
        budget: usize,
        frame: u64,
        view: ViewTiles,
        patches: Vec<Vec<TileKey>>,
        read: Vec<bool>,
        held: Vec<TileKey>,
        uploads: usize,
        /// Loads and drops over the whole run.
        loaded: usize,
        dropped: usize,
    }

    impl Model {
        fn new(budget: usize, view: ViewTiles, patches: Vec<Vec<TileKey>>) -> Self {
            let pinned: HashSet<TileKey> = [key(4, 0, 0)].into();
            Self {
                cache: pinned.iter().map(|key| (*key, 0)).collect(),
                pinned,
                budget,
                frame: 0,
                view,
                read: vec![false; patches.len()],
                patches,
                held: Vec::new(),
                uploads: 6,
                loaded: 0,
                dropped: 0,
            }
        }

        /// One frame as the renderer draws it, then one call of the
        /// sampling. Returns how many tiles the frame still asked for.
        fn step(&mut self) -> usize {
            self.frame += 1;
            let frame = self.frame;
            let plan = {
                let cache = &self.cache;
                plan_frame(
                    &self.view,
                    [&self.held, &[], &[], &[]],
                    &[],
                    &self.pinned,
                    self.budget,
                    &|key| cache.contains_key(&key),
                )
            };
            // The workers load the most urgent tiles, which are uploaded
            // at the start of the next frame: in the model, at once.
            for key in plan.wanted.iter().take(self.uploads) {
                self.cache.insert(*key, frame);
                self.loaded += 1;
            }
            for key in &self.view.visible {
                if let Some(last_used) = self.cache.get_mut(key) {
                    *last_used = frame;
                }
            }
            let over = self.cache.len().saturating_sub(self.budget);
            let drop = tiles_to_drop(
                self.cache.iter().map(|(key, last_used)| (*key, *last_used)),
                frame,
                over,
                &plan,
                &self.pinned,
            );
            self.dropped += drop.len();
            for key in drop {
                self.cache.remove(&key);
            }
            // The sampling reads the patches whose tiles are loaded.
            let sampling = {
                let (cache, read) = (&self.cache, &self.read);
                plan_sampling(
                    self.patches
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| !read[*index])
                        .map(|(index, keys)| (index, keys.clone())),
                    SAMPLING_TILES_HELD,
                    &|key| cache.contains_key(&key),
                )
            };
            for index in sampling.ready.iter().take(8) {
                self.read[*index] = true;
            }
            self.held = sampling.held;
            plan.wanted.len()
        }

        /// Steps until a frame asks for nothing and every patch is read.
        /// Returns the frames taken, or `None` after `limit` frames.
        fn settle(&mut self, limit: usize) -> Option<usize> {
            (1..=limit).find(|_| self.step() == 0 && self.read.iter().all(|read| *read))
        }
    }

    /// 64 patches as the canvas samples them, across a 12 by 8 picture of
    /// tiles: some inside one tile, some across two or four.
    fn picture_patches() -> Vec<Vec<TileKey>> {
        (0..8u16)
            .flat_map(|row| {
                (0..8u16).map(move |column| {
                    let (x, y) = (column * 11 / 7, row);
                    let across = if column % 3 == 1 { 2 } else { 1 };
                    let down = if row % 4 == 2 { 2 } else { 1 };
                    block(x.min(12 - across), y.min(8 - down), across, down)
                })
            })
            .collect()
    }

    /// A view of 4 by 3 tiles in the middle of the picture, with its ring
    /// and one coarser tile.
    fn middle_view() -> ViewTiles {
        let visible = block(4, 2, 4, 3);
        let ring = block(3, 1, 6, 5)
            .into_iter()
            .filter(|key| !visible.contains(key))
            .collect();
        ViewTiles {
            fallback: vec![key(3, 0, 0)],
            visible,
            ring,
        }
    }

    #[test]
    fn a_view_larger_than_the_budget_settles_and_its_sampling_completes() {
        // 12 visible tiles, 18 in the ring, one fallback and one pinned: 32
        // tiles for a budget of 22. The ring does not fit, so it must not
        // be loaded and dropped in turns; the sampling's tiles must stay
        // until their patches are read.
        let mut model = Model::new(22, middle_view(), picture_patches());
        let frames = model.settle(400);
        assert!(frames.is_some(), "still loading after 400 frames");
        // Nothing loads or is dropped once the canvas has settled.
        let (loaded, dropped) = (model.loaded, model.dropped);
        for _ in 0..50 {
            assert_eq!(model.step(), 0);
        }
        assert_eq!((model.loaded, model.dropped), (loaded, dropped));
        // No tile was loaded twice for the sampling: at most the view's
        // tiles and each patch tile once.
        assert!(model.loaded <= 31 + 96, "{} tiles loaded", model.loaded);
    }

    #[test]
    fn a_budget_smaller_than_the_view_alone_still_settles() {
        // The 12 visible tiles alone are over a budget of 8.
        let mut model = Model::new(8, middle_view(), picture_patches());
        assert!(model.settle(400).is_some());
        // The cache is over its budget by what is needed and no more: the
        // view's tiles, the fallback, the pinned tile, and no ring.
        assert!(model.cache.len() <= 12 + 1 + 1 + SAMPLING_TILES_HELD);
        assert!(model
            .view
            .ring
            .iter()
            .all(|key| !model.cache.contains_key(key)));
    }

    #[test]
    fn a_roomy_budget_loads_the_ring_and_keeps_it() {
        let mut model = Model::new(200, middle_view(), picture_patches());
        assert!(model.settle(400).is_some());
        assert!(model
            .view
            .ring
            .iter()
            .all(|key| model.cache.contains_key(key)));
        assert_eq!(model.dropped, 0);
    }

    #[test]
    fn the_ring_is_loaded_only_into_the_room_the_needed_tiles_leave() {
        let view = middle_view();
        let pinned: HashSet<TileKey> = [key(4, 0, 0)].into();
        // 12 visible, one fallback and one pinned leave room for 6 of the
        // ring's 18 tiles in a budget of 20.
        let plan = plan_frame(&view, [&[], &[], &[], &[]], &[], &pinned, 20, &|_| false);
        assert_eq!(plan.ahead.len(), 6);
        assert_eq!(plan.wanted.len(), 13 + 6);
        assert_eq!(plan.loading_for_view, 19);
        // The view's own tiles come first.
        assert_eq!(plan.wanted[0], key(3, 0, 0));
        assert_eq!(&plan.wanted[1..13], view.visible.as_slice());
        // A sampling's tiles take room from the ring and are counted apart.
        let held = block(0, 0, 2, 2);
        let plan = plan_frame(&view, [&[], &held, &[], &[]], &[], &pinned, 20, &|_| false);
        assert_eq!(plan.ahead.len(), 2);
        assert_eq!(plan.loading_for_samplings, [0, 4, 0, 0]);
        assert!(held.iter().all(|key| plan.needed.contains(key)));
    }

    #[test]
    fn needed_tiles_are_never_dropped_and_the_ring_goes_last() {
        let view = ViewTiles {
            fallback: Vec::new(),
            visible: vec![key(0, 0, 0)],
            ring: vec![key(0, 1, 0)],
        };
        let held = [key(0, 5, 5)];
        let pinned = HashSet::new();
        let plan = plan_frame(&view, [&held, &[], &[], &[]], &[], &pinned, 3, &|_| true);
        // The held tile is the oldest, then the ring tile, then two tiles
        // nothing asks for.
        let tiles = [
            (key(0, 5, 5), 1),
            (key(0, 1, 0), 2),
            (key(0, 9, 9), 3),
            (key(0, 8, 8), 4),
            (key(0, 0, 0), 4),
        ];
        let drop = |over| tiles_to_drop(tiles.iter().copied(), 5, over, &plan, &pinned);
        assert_eq!(drop(1), [key(0, 9, 9)]);
        assert_eq!(drop(2), [key(0, 9, 9), key(0, 8, 8)]);
        assert_eq!(drop(3), [key(0, 9, 9), key(0, 8, 8), key(0, 1, 0)]);
        // Nothing else may go, however far over the cache is.
        assert_eq!(drop(5).len(), 3);
    }

    #[test]
    fn a_sampling_holds_whole_patches_up_to_its_limit() {
        let patches = vec![
            (0, block(0, 0, 2, 2)),
            (3, block(1, 0, 2, 1)),
            (4, block(6, 6, 1, 1)),
            (5, block(8, 8, 2, 2)),
        ];
        let loaded = |key: TileKey| key.x == 6;
        // A limit of 6: the first patch's four tiles, one more of the
        // second's, the third's one; the fourth's four do not fit.
        let plan = plan_sampling(patches.clone().into_iter(), 6, &loaded);
        assert_eq!(plan.held.len(), 6);
        assert!(!plan.held.contains(&key(0, 8, 8)));
        assert_eq!(plan.ready, [4]);
        // A patch larger than the limit is still held whole when it is
        // first, so it can be read.
        let plan = plan_sampling(patches.into_iter(), 2, &loaded);
        assert_eq!(plan.held, block(0, 0, 2, 2));
    }
}
