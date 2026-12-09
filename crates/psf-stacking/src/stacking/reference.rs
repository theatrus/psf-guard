//! Seiza's automatic reference choice for a stack group.
//!
//! The reference fixes the stack's grid and, under local background
//! normalization, the background every frame is matched to. Seiza scores each
//! frame from its own stars and sky noise, and ranks the group
//! (`seiza_stacking::rank_references`): a reference holds the group's
//! stars, and among such frames close to the best score the flattest sky
//! wins. The scores are cached by source fingerprint, so a rebuild reads
//! only frames it has not scored, and the same frames always choose the same
//! reference, which an additive rebuild needs.

use super::{snr, PreparedFrame, SEIZA_STACKING_OUTPUT_VERSION};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Seiza's measurements of one frame. The whole score is kept: Seiza's
/// ranking reads the star count beside the score and the sky.
pub use seiza_stacking::ReferenceScore as Score;

#[derive(Serialize, Deserialize)]
struct CachedScore {
    stacking_version: String,
    /// `None` when Seiza could not score the frame.
    score: Option<Score>,
}

fn cache_path(stack_root: &Path, source_fingerprint: &str) -> PathBuf {
    let digest = Sha256::digest(source_fingerprint.as_bytes());
    let name = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    crate::hosted::stack_folder(stack_root, crate::hosted::stack_kind::REFERENCE_SCORES)
        .join(format!("{name}.json"))
}

fn read_cached(stack_root: &Path, source_fingerprint: &str) -> Option<Option<Score>> {
    let bytes = std::fs::read(cache_path(stack_root, source_fingerprint)).ok()?;
    let cached: CachedScore = serde_json::from_slice(&bytes).ok()?;
    (cached.stacking_version == SEIZA_STACKING_OUTPUT_VERSION).then_some(cached.score)
}

fn write_cached(stack_root: &Path, source_fingerprint: &str, score: Option<Score>) {
    let path = cache_path(stack_root, source_fingerprint);
    let record = CachedScore {
        stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
        score,
    };
    if let Err(error) = psf_studio_core::tools::write_json_atomic(&path, &record) {
        // Only costs a read next time.
        tracing::debug!("Could not cache a reference score: {error}");
    }
}

/// Score one frame, read through PSF Guard's frame reader so an XISF frame
/// declaring a 0..1 range sits on the same scale as the rest. `Err` when
/// the frame could not be read or scoring failed outright, which may pass;
/// `Ok(None)` when Seiza read it and found nothing to score, which will not.
fn score_frame(path: &Path) -> Result<Option<Score>, ()> {
    // Scored on the optical area the stack keeps.
    let frame = crate::calibration::overscan::open_calibration_frame(path).map_err(|error| {
        tracing::debug!(
            "Reference scoring could not read {}: {error}",
            path.display()
        );
    })?;
    // One frame Seiza cannot handle must not take the whole job with it.
    std::panic::catch_unwind(|| seiza_stacking::reference_score(&frame)).map_err(|_| {
        tracing::warn!("Reference scoring panicked on {}", path.display());
    })
}

/// Remove cached scores another Seiza version wrote; nothing reads them.
pub fn prune(stack_root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(crate::hosted::stack_folder(
        stack_root,
        crate::hosted::stack_kind::REFERENCE_SCORES,
    )) else {
        return 0;
    };
    let mut removed = 0;
    for path in entries.flatten().map(|entry| entry.path()) {
        let current = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CachedScore>(&bytes).ok())
            .is_some_and(|cached| cached.stacking_version == SEIZA_STACKING_OUTPUT_VERSION);
        if !current
            && path
                .extension()
                .is_some_and(|extension| extension == "json")
            && std::fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// A frame's field rotation from its plate solve, in degrees, and whether the
/// field is mirrored.
pub type Orientation = (f64, bool);

/// Which frames may be the reference so that the stack keeps the most frames,
/// and how many plate-solved frames that reference keeps.
///
/// Seiza refuses a frame turned further than its rotation limit from the
/// reference, allowing for a meridian flip. Nights captured at another
/// rotator angle form their own orientation group, and a reference from a
/// small group refuses every frame of a large one. Each frame counts the
/// frames it would keep as the reference; the frames that keep the most are
/// the candidates. A frame counts only when it sits `margin_degrees` inside
/// the limit, since registration measures rotation apart from the solve.
///
/// `None` when the orientation does not narrow the choice: every solved
/// frame keeps every other, or fewer than two frames are solved. When the
/// choice is narrowed, a frame without a solve is not a candidate.
pub fn orientation_candidates(
    orientations: &[Option<Orientation>],
    margin_degrees: f64,
) -> Option<(Vec<bool>, usize)> {
    let limit = seiza_stacking::FrameAcceptanceCriteria::default().maximum_rotation_degrees
        - margin_degrees;
    let keeps = |(left, left_mirrored): Orientation, (right, right_mirrored): Orientation| {
        left_mirrored == right_mirrored
            && crate::hosted::wrap_half_turn(left - right).abs() <= limit
    };
    let solved = orientations
        .iter()
        .enumerate()
        .filter_map(|(index, orientation)| orientation.map(|orientation| (index, orientation)))
        .collect::<Vec<_>>();
    if solved.len() < 2 {
        return None;
    }
    let kept = solved
        .iter()
        .map(|&(_, reference)| {
            solved
                .iter()
                .filter(|&&(_, frame)| keeps(reference, frame))
                .count()
        })
        .collect::<Vec<_>>();
    if kept.iter().all(|&count| count == solved.len()) {
        return None;
    }
    let most = kept.iter().copied().max()?;
    let mut candidates = vec![false; orientations.len()];
    for (&(index, _), &count) in solved.iter().zip(&kept) {
        candidates[index] = count == most;
    }
    Some((candidates, most))
}

/// Seiza's choice among the candidate frames, or among every frame when no
/// candidate scored.
pub fn choose_among(scores: &[Option<Score>], candidates: &[bool]) -> Option<usize> {
    let narrowed = scores
        .iter()
        .zip(candidates)
        .map(|(score, &candidate)| score.clone().filter(|_| candidate))
        .collect::<Vec<_>>();
    choose(&narrowed).or_else(|| choose(scores))
}

/// A group's reference frame, chosen with what is known of each frame's
/// orientation.
pub struct Chosen {
    /// The chosen frame's index, or `None` when no frame scored.
    pub index: Option<usize>,
    /// When the reference comes from the largest orientation group: how
    /// many frames that group keeps, and how many frames have a known
    /// orientation.
    pub narrowed: Option<(usize, usize)>,
}

/// Seiza's choice of reference among `scores`. When the frames'
/// orientations differ by more than registration accepts, the reference
/// comes from the largest group of frames it can align; see
/// [`orientation_candidates`].
pub fn choose_oriented(
    scores: &[Option<Score>],
    orientations: &[Option<Orientation>],
    margin_degrees: f64,
) -> Chosen {
    let Some((candidates, kept)) = orientation_candidates(orientations, margin_degrees) else {
        return Chosen {
            index: choose(scores),
            narrowed: None,
        };
    };
    let index = choose_among(scores, &candidates);
    let oriented = orientations.iter().flatten().count();
    Chosen {
        index,
        narrowed: index
            .filter(|&index| candidates[index])
            .map(|_| (kept, oriented)),
    }
}

/// The index of the frame Seiza ranks first, or `None` when no frame
/// scored.
pub fn choose(scores: &[Option<Score>]) -> Option<usize> {
    seiza_stacking::rank_references(scores).first().copied()
}

/// A quality for each frame that follows Seiza's ranking of the frames of
/// its mosaic panel (the frames with its `target_id`): 1 for the frame
/// Seiza ranks first, falling towards 0 down the ranking, and `None` for a
/// frame with no score. A mosaic registers each panel to its
/// highest-quality frame ([`super::mosaic::panel_references`]), so this
/// gives each panel the reference Seiza would choose for it.
pub fn panel_qualities(frames: &[PreparedFrame], scores: &[Option<Score>]) -> Vec<Option<f64>> {
    let mut qualities = vec![None; frames.len()];
    let mut panels = frames
        .iter()
        .map(|frame| frame.target_id)
        .collect::<Vec<_>>();
    panels.sort_unstable();
    panels.dedup();
    for panel in panels {
        let of_panel = frames
            .iter()
            .zip(scores)
            .map(|(frame, score)| score.clone().filter(|_| frame.target_id == panel))
            .collect::<Vec<_>>();
        let ranking = seiza_stacking::rank_references(&of_panel);
        for (place, &index) in ranking.iter().enumerate() {
            qualities[index] = Some((ranking.len() - place) as f64 / ranking.len() as f64);
        }
    }
    qualities
}

/// Move `chosen` to the front and put the rest back in the order the build
/// pushes them: capture order, or best-graded first.
pub fn reorder(frames: &mut Vec<PreparedFrame>, chosen: usize, order: snr::StackFrameOrder) {
    let reference = frames.remove(chosen);
    match order {
        snr::StackFrameOrder::Capture => {
            frames.sort_by_key(|frame| (frame.acquired_date.unwrap_or(0), frame.image_id));
        }
        snr::StackFrameOrder::Quality => frames.sort_by(|left, right| {
            right
                .quality_score
                .unwrap_or(0.0)
                .total_cmp(&left.quality_score.unwrap_or(0.0))
                .then_with(|| left.acquired_date.cmp(&right.acquired_date))
                .then_with(|| left.image_id.cmp(&right.image_id))
        }),
    }
    frames.insert(0, reference);
}

/// Score every frame of a group, from the cache where it can, a few frames
/// at a time on `pool`. `progress` hears how many are done. Returns `None`
/// when cancelled.
pub fn scores(
    frames: &[PreparedFrame],
    stack_root: &Path,
    pool: &rayon::ThreadPool,
    cancel: &crate::concurrency::Stop,
    mut progress: impl FnMut(usize, usize),
) -> Option<Vec<Option<Score>>> {
    let mut scores = frames
        .iter()
        .map(|frame| read_cached(stack_root, &frame.source_fingerprint))
        .collect::<Vec<_>>();
    let missing = scores
        .iter()
        .enumerate()
        .filter(|(_, score)| score.is_none())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut done = frames.len() - missing.len();
    progress(done, frames.len());
    // Each worker holds one frame, so a chunk is as wide as the pool.
    for chunk in missing.chunks(pool.current_num_threads().max(1)) {
        if cancel.requested() {
            return None;
        }
        let measured = pool.install(|| {
            chunk
                .par_iter()
                .map(|&index| score_frame(&frames[index].path))
                .collect::<Vec<_>>()
        });
        for (&index, measured) in chunk.iter().zip(measured) {
            // Only Seiza's own answer is kept; a failed read is retried next
            // time.
            if let Ok(score) = &measured {
                write_cached(stack_root, &frames[index].source_fingerprint, score.clone());
            }
            scores[index] = Some(measured.ok().flatten());
        }
        done += chunk.len();
        progress(done, frames.len());
    }
    Some(scores.into_iter().map(Option::flatten).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(score: f32, background_variation: f32) -> Option<Score> {
        starred(100, score, background_variation)
    }

    fn starred(stars: usize, score: f32, background_variation: f32) -> Option<Score> {
        Some(Score {
            stars,
            median_star_area: 20.0,
            background: 400.0,
            background_variation,
            score,
            psf_area: 15.0,
            eccentricity: None,
        })
    }

    #[test]
    fn a_frame_that_lost_its_stars_is_not_the_reference() {
        // Two frames taken before the target cleared a roof: a flat sky, a
        // score like the clear frames', and a few tens of cosmic-ray hits
        // where the clear frames have their stars.
        let scores = [
            starred(40, 41.0, 1.5),
            starred(27, 46.0, 1.5),
            starred(190, 51.2, 4.4),
            starred(183, 54.4, 4.5),
        ];
        assert_eq!(choose(&scores), Some(2));
        // The same holds inside the orientation group the reference comes
        // from.
        let turned = [solved(0.1), solved(0.2), solved(0.3), solved(40.0)];
        assert_eq!(choose_oriented(&scores, &turned, 2.0).index, Some(2));
    }

    fn solved(degrees: f64) -> Option<Orientation> {
        Some((degrees, false))
    }

    #[test]
    fn a_reference_is_chosen_among_the_frames_it_can_align() {
        let scores = [score(10.0, 1.0), score(9.5, 0.2), score(9.8, 0.5), None];
        // Three frames at one angle and one 10° off: the best background
        // among the three, and the note counts them.
        let turned = [solved(10.0), solved(0.2), solved(0.4), solved(0.3)];
        let chosen = choose_oriented(&scores, &turned, 2.0);
        assert_eq!(chosen.index, Some(1));
        assert_eq!(chosen.narrowed, Some((3, 4)));
        // Orientations that agree, or that are not known, leave Seiza's
        // choice among every frame.
        let aligned = [solved(0.1), solved(0.2), solved(0.4), None];
        let chosen = choose_oriented(&scores, &aligned, 2.0);
        assert_eq!(chosen.index, choose(&scores));
        assert_eq!(chosen.narrowed, None);
        let chosen = choose_oriented(&scores, &[None, None, None, None], 2.0);
        assert_eq!((chosen.index, chosen.narrowed), (choose(&scores), None));
        // When no candidate scored, the choice falls back to every frame
        // and is not described as narrowed.
        let only_the_turned_scored = [score(10.0, 1.0), None, None, None];
        let chosen = choose_oriented(&only_the_turned_scored, &turned, 2.0);
        assert_eq!((chosen.index, chosen.narrowed), (Some(0), None));
    }

    #[test]
    fn the_reference_comes_from_the_largest_orientation_group() {
        // One night at the rotator's usual angle, a second about 10° off,
        // as on a target whose SII stack kept only the small group. A
        // meridian flip turns the field by half a turn and stays in the group.
        let orientations = [
            solved(10.9),
            solved(0.4),
            solved(-179.6),
            solved(0.6),
            solved(10.45),
            None,
            solved(0.5),
        ];
        let (candidates, kept) = orientation_candidates(&orientations, 1.0).unwrap();
        assert_eq!(
            candidates,
            [false, true, true, true, false, false, true],
            "the frames near 0°, not the small group or the unsolved frame"
        );
        assert_eq!(kept, 4);

        // Without a margin the frames at 0.5° and 0.6° also reach the one at
        // 10.45°, so they keep the most.
        let (loose, kept) = orientation_candidates(&orientations, 0.0).unwrap();
        assert_eq!(loose, [false, false, false, true, false, false, true]);
        assert_eq!(kept, 5);
    }

    #[test]
    fn a_frame_between_two_groups_is_the_reference_that_keeps_both() {
        let orientations = [
            solved(0.0),
            solved(0.2),
            solved(4.5),
            solved(9.3),
            solved(9.5),
        ];
        let (candidates, kept) = orientation_candidates(&orientations, 1.0).unwrap();
        assert_eq!(candidates, [false, false, true, false, false]);
        assert_eq!(kept, 5);
    }

    #[test]
    fn orientation_leaves_the_choice_alone_when_it_cannot_help() {
        // Every solved frame keeps every other.
        assert_eq!(
            orientation_candidates(&[solved(0.0), None, solved(3.0), solved(-179.0)], 1.0),
            None
        );
        // Too few solves to compare.
        assert_eq!(
            orientation_candidates(&[solved(0.0), None, None], 1.0),
            None
        );
        // A mirrored field never registers onto an unmirrored one.
        let mirrored =
            orientation_candidates(&[solved(0.0), solved(0.1), Some((0.0, true))], 1.0).unwrap();
        assert_eq!(mirrored, (vec![true, true, false], 2));
    }

    #[test]
    fn seiza_chooses_among_the_candidates_or_every_frame_when_none_scored() {
        let scores = [score(10.0, 1.0), score(9.0, 2.0), None];
        assert_eq!(choose_among(&scores, &[false, true, true]), Some(1));
        assert_eq!(choose_among(&scores, &[false, false, true]), Some(0));
    }

    #[test]
    fn the_flattest_sky_wins_among_frames_near_the_best() {
        // 0 is best but hazy; 2 is close enough and flatter; 3 is flattest
        // but its stars are too poor to be considered.
        let scores = [score(10.0, 5.0), None, score(7.5, 2.0), score(5.0, 1.0)];
        assert_eq!(choose(&scores), Some(2));
        assert_eq!(choose(&[None, None]), None);
    }

    fn frame(image_id: i32, acquired_date: i64, quality_score: f64) -> PreparedFrame {
        PreparedFrame {
            target_id: 0,
            image_id,
            acquired_date: Some(acquired_date),
            quality_score: Some(quality_score),
            path: PathBuf::new(),
            source_fingerprint: image_id.to_string(),
            expected_target: None,
            exposure_seconds: 60.0,
            read_fingerprint: None,
        }
    }

    #[test]
    fn each_mosaic_panel_takes_the_reference_seiza_ranks_first() {
        let panel = |target_id: i32, image_id: i32| PreparedFrame {
            target_id,
            ..frame(image_id, 0, 0.0)
        };
        // Panel 1 has a frame that lost its stars and scores highest;
        // panel 2 has one frame, and one that could not be scored.
        let frames = [
            panel(1, 1),
            panel(1, 2),
            panel(2, 3),
            panel(1, 4),
            panel(2, 5),
        ];
        let scores = [
            starred(4, 98.0, 1.0),
            starred(180, 50.0, 4.0),
            starred(90, 40.0, 4.0),
            starred(170, 52.0, 3.0),
            None,
        ];
        assert_eq!(
            panel_qualities(&frames, &scores),
            [Some(1.0 / 3.0), Some(2.0 / 3.0), Some(1.0), Some(1.0), None]
        );
    }

    #[test]
    fn the_chosen_frame_leads_and_the_rest_keep_the_build_order() {
        // Best-graded first, then capture order: how the job plans a group.
        let planned = || {
            vec![
                frame(3, 30, 0.9),
                frame(1, 10, 0.5),
                frame(2, 20, 0.7),
                frame(4, 40, 0.6),
            ]
        };
        let ids = |frames: &[PreparedFrame]| frames.iter().map(|f| f.image_id).collect::<Vec<_>>();

        let mut capture = planned();
        reorder(&mut capture, 2, snr::StackFrameOrder::Capture);
        assert_eq!(ids(&capture), [2, 1, 3, 4]);

        let mut quality = planned();
        reorder(&mut quality, 3, snr::StackFrameOrder::Quality);
        assert_eq!(ids(&quality), [4, 3, 2, 1]);
    }

    #[test]
    fn scores_are_cached_by_fingerprint_and_version() {
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(read_cached(cache.path(), "a"), None);
        write_cached(cache.path(), "a", score(3.0, 1.0));
        write_cached(cache.path(), "b", None);
        assert_eq!(read_cached(cache.path(), "a"), Some(score(3.0, 1.0)));
        // A frame Seiza could not score is remembered as such.
        assert_eq!(read_cached(cache.path(), "b"), Some(None));
        let stale = CachedScore {
            stacking_version: "0.0.0".into(),
            score: score(1.0, 1.0),
        };
        std::fs::write(
            cache_path(cache.path(), "a"),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        assert_eq!(read_cached(cache.path(), "a"), None);
        // A record from before the star count was kept is measured again.
        let without_stars = serde_json::json!({
            "stacking_version": SEIZA_STACKING_OUTPUT_VERSION,
            "score": { "score": 3.0, "background_variation": 1.0 },
        });
        std::fs::write(
            cache_path(cache.path(), "a"),
            serde_json::to_vec(&without_stars).unwrap(),
        )
        .unwrap();
        assert_eq!(read_cached(cache.path(), "a"), None);
    }

    #[test]
    fn an_unreadable_frame_is_not_remembered_and_old_versions_are_pruned() {
        let cache = tempfile::tempdir().unwrap();
        let missing = frame(9, 0, 0.5);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let scores = scores(
            std::slice::from_ref(&missing),
            cache.path(),
            &pool,
            &crate::concurrency::Stop::new(),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(scores, vec![None]);
        assert_eq!(read_cached(cache.path(), &missing.source_fingerprint), None);

        write_cached(cache.path(), "kept", score(1.0, 1.0));
        let stale = CachedScore {
            stacking_version: "0.0.0".into(),
            score: None,
        };
        std::fs::write(
            cache_path(cache.path(), "old"),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        assert_eq!(prune(cache.path()), 1);
        assert_eq!(read_cached(cache.path(), "kept"), Some(score(1.0, 1.0)));
    }
}
