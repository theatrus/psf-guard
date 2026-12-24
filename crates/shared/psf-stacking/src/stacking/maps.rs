//! A stack's coverage and rejection maps: how many frames reached each part
//! of the stack, and how many samples the stack left out there. A noisy
//! patch or a dark hole in a stack shows in one map or the other.
//!
//! Beside them is how much the frames' weights add up to at each place, which
//! is how deep the stack is there: fusion counts the stack by it.
//!
//! Seiza measures the first two in its stack report, as block means on a grid of at
//! most 128 by 128 cells. PSF Guard turns the two maps the way it turns the
//! stack and keeps them beside the stack's FITS.

use std::path::Path as FsPath;

use serde::{Deserialize, Serialize};

use super::StackSkyOrientation;

/// The version of the file [`write_stack_maps`] writes.
pub const STACK_MAPS_VERSION: u32 = 1;

/// The most cells a map has across or down, as Seiza's report sizes it.
const MAP_CELLS: usize = 128;

/// The coverage and rejection maps of one stack, on a grid of cells that
/// covers the published stack. Each value is the mean over the pixels of
/// its cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackMaps {
    pub version: u32,
    /// The published stack's width in pixels, which the cells cover.
    pub stack_width: usize,
    /// The published stack's height in pixels.
    pub stack_height: usize,
    /// Cells across.
    pub width: usize,
    /// Cells down.
    pub height: usize,
    /// One for a mono stack, three for a color camera's stack.
    pub channels: usize,
    /// The frames the stack integrated: the most frames that can reach a
    /// pixel.
    pub accepted_frames: u32,
    /// The frames that reached a pixel. Row by row from the top, the
    /// channels of a cell together.
    pub coverage: Vec<f32>,
    /// The samples the stack left out at a pixel, in the order of
    /// `coverage`. Absent when the stack kept no count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub rejected: Option<Vec<f32>>,
    /// The weights of the frames that reached a pixel, added up, in the
    /// order of `coverage`. The mean is over the pixels of a cell that any
    /// frame reached. Fusion counts a stack for more where this is higher.
    /// Absent for a stack made before PSF Guard 0.17.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub weight: Option<Vec<f32>>,
}

impl StackMaps {
    /// The maps of `snapshot`, on the grid the stack was integrated on.
    pub fn of_snapshot(snapshot: &seiza_stacking::StackSnapshot) -> Result<Self, String> {
        let report = seiza_stacking::stack_report(snapshot, None, None)
            .map_err(|error| error.to_string())?;
        let coverage = report.support_map;
        let rejected = report
            .rejection_map
            .filter(|map| {
                (map.width, map.height, map.channels)
                    == (coverage.width, coverage.height, coverage.channels)
            })
            .map(|map| map.values.iter().map(|&value| value as f32).collect());
        Ok(Self {
            version: STACK_MAPS_VERSION,
            stack_width: report.width,
            stack_height: report.height,
            width: coverage.width,
            height: coverage.height,
            channels: coverage.channels,
            accepted_frames: report.accepted_frames,
            weight: Some(weight_map(snapshot, coverage.width, coverage.height)),
            coverage: coverage.values.iter().map(|&value| value as f32).collect(),
            rejected,
        })
    }

    /// How deep the stack is in each cell, for fusion: one value for a
    /// cell, whatever the stack's channels. It is the frames' weights, or
    /// how many frames there were for maps that do not have the weights.
    /// `None` when no frame reached any cell.
    pub fn depth(&self) -> Option<seiza_stacking::LinearImage> {
        let values: Vec<f32> = self
            .weight
            .as_ref()
            .unwrap_or(&self.coverage)
            .chunks_exact(self.channels)
            .map(|cell| cell.iter().sum::<f32>() / self.channels as f32)
            .collect();
        if !values.iter().any(|value| *value > 0.0) {
            return None;
        }
        seiza_stacking::LinearImage::new(self.width, self.height, 1, values).ok()
    }

    /// These maps turned as the stack was turned for publishing.
    /// `orientation` maps a pixel of the integrated image, `source_width`
    /// by `source_height`, to a pixel of the published stack. A cell of the
    /// published stack that the integrated image does not reach has no
    /// coverage.
    pub fn oriented(
        &self,
        orientation: &StackSkyOrientation,
        source_width: usize,
        source_height: usize,
    ) -> Self {
        let (output_width, output_height) = (orientation.output_width, orientation.output_height);
        let width = output_width.min(MAP_CELLS);
        let height = output_height.min(MAP_CELLS);
        if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
            return self.clone();
        }
        if orientation.source_to_output == seiza_stacking::AffineTransform::IDENTITY
            && (output_width, output_height) == (source_width, source_height)
        {
            // Published as integrated, or drizzled onto a finer grid over
            // the same area: the cells cover what they covered.
            return Self {
                stack_width: output_width,
                stack_height: output_height,
                ..self.clone()
            };
        }
        let cells = width * height * self.channels;
        let turned = |map: &Vec<f32>| (vec![0.0; cells], map.clone());
        // Each of the stack's maps, turned, and as it is.
        let mut coverage = turned(&self.coverage);
        let mut rejected = self.rejected.as_ref().map(turned);
        let mut weight = self.weight.as_ref().map(turned);
        for row in 0..height {
            for column in 0..width {
                // The published pixel at the cell's centre. Pixels count
                // from 0 with centres on whole numbers.
                let x = (column as f64 + 0.5) * output_width as f64 / width as f64 - 0.5;
                let y = (row as f64 + 0.5) * output_height as f64 / height as f64 - 0.5;
                let (source_x, source_y) = orientation.source_to_output.inverse_apply(x, y);
                // The share of the integrated image's width and height at
                // that pixel. A drizzled stack is integrated on a finer
                // grid than its maps, over the same area.
                let across = (source_x + 0.5) / source_width as f64;
                let down = (source_y + 0.5) / source_height as f64;
                if !(0.0..1.0).contains(&across) || !(0.0..1.0).contains(&down) {
                    continue;
                }
                let source_column = ((across * self.width as f64) as usize).min(self.width - 1);
                let source_row = ((down * self.height as f64) as usize).min(self.height - 1);
                let from = (source_row * self.width + source_column) * self.channels;
                let to = (row * width + column) * self.channels;
                for (turned, map) in std::iter::once(&mut coverage)
                    .chain(&mut rejected)
                    .chain(&mut weight)
                {
                    turned[to..to + self.channels]
                        .copy_from_slice(&map[from..from + self.channels]);
                }
            }
        }
        Self {
            version: self.version,
            stack_width: output_width,
            stack_height: output_height,
            width,
            height,
            channels: self.channels,
            accepted_frames: self.accepted_frames,
            coverage: coverage.0,
            rejected: rejected.map(|(turned, _)| turned),
            weight: weight.map(|(turned, _)| turned),
        }
    }

    /// The coverage map as shades of gray, white where the most frames
    /// reached. `channel` is one channel of a color stack's maps; `None`,
    /// or a channel the maps do not have, is the mean of the channels.
    pub fn shaded_coverage(&self, channel: Option<usize>) -> ShadedMap {
        self.shaded(&self.coverage, channel, 1.0)
    }

    /// The rejection map as shades of gray, when the stack kept one. A few
    /// star cores reject far more than the sky around them, so white is
    /// the 99th percentile cell: the rest of the map stays readable.
    pub fn shaded_rejected(&self, channel: Option<usize>) -> Option<ShadedMap> {
        self.rejected
            .as_ref()
            .map(|rejected| self.shaded(rejected, channel, 0.99))
    }

    /// `values`, one of the two maps, as one shade for each cell.
    /// `white_share` is the share of the cells at or below white: 1 draws
    /// only the highest cell white.
    fn shaded(&self, values: &[f32], channel: Option<usize>, white_share: f64) -> ShadedMap {
        let channel = channel.filter(|channel| *channel < self.channels);
        let cells: Vec<f32> = values
            .chunks_exact(self.channels.max(1))
            .map(|cell| match channel {
                Some(channel) => cell[channel],
                None => cell.iter().sum::<f32>() / cell.len() as f32,
            })
            .collect();
        let lowest = cells.iter().copied().fold(f32::INFINITY, f32::min);
        let highest = cells.iter().copied().fold(0.0, f32::max);
        let mut white = highest;
        if white_share < 1.0 && !cells.is_empty() {
            let mut sorted = cells.clone();
            sorted.sort_by(f32::total_cmp);
            let at = ((white_share * sorted.len() as f64) as usize).min(sorted.len() - 1);
            if sorted[at] > 0.0 {
                white = sorted[at];
            }
        }
        ShadedMap {
            width: self.width,
            height: self.height,
            gray: cells
                .iter()
                .map(|value| {
                    if white > 0.0 {
                        ((value / white).clamp(0.0, 1.0) * 255.0).round() as u8
                    } else {
                        0
                    }
                })
                .collect(),
            lowest: if lowest.is_finite() { lowest } else { 0.0 },
            highest,
            white,
        }
    }

    /// Whether the lists hold a value for every cell and channel.
    fn is_whole(&self) -> bool {
        let cells = self.width * self.height * self.channels;
        cells > 0
            && self.stack_width > 0
            && self.stack_height > 0
            && self.coverage.len() == cells
            && [&self.rejected, &self.weight]
                .into_iter()
                .flatten()
                .all(|map| map.len() == cells)
    }
}

/// The sum of the frames' weights in each of `width` by `height` cells of
/// `snapshot`, for each channel: the mean over the cell's pixels that any
/// frame reached, so a cell at the edge of a mosaic is as deep as the part
/// of it with data.
fn weight_map(snapshot: &seiza_stacking::StackSnapshot, width: usize, height: usize) -> Vec<f32> {
    let image = &snapshot.image;
    let channels = image.channels;
    let mut sums = vec![0.0_f64; width * height * channels];
    let mut counts = vec![0_u32; sums.len()];
    for (at, &reached) in snapshot.coverage.iter().enumerate() {
        if reached == 0 {
            continue;
        }
        let pixel = at / channels;
        let (x, y) = (pixel % image.width, pixel / image.width);
        let cell = (y * height / image.height) * width + x * width / image.width;
        let to = cell * channels + at % channels;
        sums[to] += match &snapshot.weight_sum {
            Some(weights) => f64::from(weights[at]),
            None => f64::from(reached),
        };
        counts[to] += 1;
    }
    sums.iter()
        .zip(&counts)
        .map(|(&sum, &count)| (sum / f64::from(count.max(1))) as f32)
        .collect()
}

/// One of a stack's maps as shades of gray, for a picture of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadedMap {
    /// Cells across.
    pub width: usize,
    /// Cells down.
    pub height: usize,
    /// One shade for each cell, row by row from the top. 0 is black.
    pub gray: Vec<u8>,
    /// The lowest cell's value.
    pub lowest: f32,
    /// The highest cell's value.
    pub highest: f32,
    /// The value drawn white. Cells at or above it are white.
    pub white: f32,
}

impl ShadedMap {
    /// What a coverage map's range is, in words, for a stack of `frames`
    /// frames.
    pub fn coverage_words(&self, frames: u32) -> String {
        let (low, high) = (count_words(self.lowest), count_words(self.highest));
        if self.highest <= 0.0 {
            "No frame reached the stack.".to_string()
        } else if low != high {
            format!("{low} to {high} of {frames} frames reached each part. White is the most.")
        } else if high == frames.to_string() {
            format!("All {frames} frames reached every part.")
        } else {
            format!("{high} of {frames} frames reached every part.")
        }
    }

    /// What a rejection map's range is, in words.
    pub fn rejected_words(&self) -> String {
        if self.highest <= 0.0 {
            return "The stack left out no samples.".to_string();
        }
        format!(
            "Up to {} samples left out per pixel. White is {} or more.",
            count_words(self.highest),
            count_words(self.white)
        )
    }
}

/// A count of frames or samples, with the digits that tell values apart.
fn count_words(value: f32) -> String {
    let value = f64::from(value);
    let text = if value >= 100.0 {
        return format!("{value:.0}");
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else if value >= 0.1 || value <= 0.0 {
        format!("{value:.2}")
    } else {
        // Two digits that count.
        let places = (1 - value.log10().floor() as i32).clamp(0, 12) as usize;
        format!("{value:.places$}")
    };
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Write a stack's maps at `path`, through a temporary name. `None` removes
/// the maps an earlier build left there.
pub fn write_stack_maps(path: &FsPath, maps: Option<&StackMaps>) -> Result<(), String> {
    let Some(maps) = maps else {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "Cannot remove the stale stack maps {}: {error}",
                path.display()
            )),
            _ => Ok(()),
        };
    };
    let bytes = serde_json::to_vec(maps).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp.json", std::process::id()));
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

/// The maps [`write_stack_maps`] wrote at `path`. `None` when there are
/// none: the stack was built before PSF Guard kept them, or its report
/// could not be made. A file that cannot be read is an error.
pub fn read_stack_maps(path: &FsPath) -> Result<Option<StackMaps>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    let maps: StackMaps = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    if maps.version != STACK_MAPS_VERSION || !maps.is_whole() {
        return Err(format!(
            "{} is not a stack maps file this version reads",
            path.display()
        ));
    }
    Ok(Some(maps))
}

pub use psf_studio_core::prepare::stack_maps_path_beside;

#[cfg(test)]
mod tests {
    use super::*;

    /// Maps of a `width` by `height` grid of cells whose coverage counts
    /// the cells from 1, row by row, and whose rejected count is ten times
    /// that.
    fn counted(width: usize, height: usize) -> StackMaps {
        let coverage = (1..=width * height).map(|n| n as f32).collect::<Vec<_>>();
        StackMaps {
            version: STACK_MAPS_VERSION,
            stack_width: width,
            stack_height: height,
            width,
            height,
            channels: 1,
            accepted_frames: 9,
            rejected: Some(coverage.iter().map(|n| n * 10.0).collect()),
            weight: Some(coverage.iter().map(|n| n * 0.5).collect()),
            coverage,
        }
    }

    /// `maps` as those of a stack `width` by `height` pixels.
    fn sized(maps: StackMaps, width: usize, height: usize) -> StackMaps {
        StackMaps {
            stack_width: width,
            stack_height: height,
            ..maps
        }
    }

    #[test]
    fn a_stack_published_as_integrated_keeps_its_maps() {
        let maps = counted(4, 3);
        let orientation = StackSkyOrientation::source_frame(4, 3, "test");
        assert_eq!(maps.oriented(&orientation, 4, 3), maps);
        // A stack larger than the grid of cells keeps them too.
        let maps = sized(counted(128, 128), 6000, 4000);
        let orientation = StackSkyOrientation::source_frame(6000, 4000, "test");
        assert_eq!(maps.oriented(&orientation, 6000, 4000), maps);
    }

    #[test]
    fn a_half_turn_turns_the_maps_with_the_stack() {
        let maps = sized(counted(128, 128), 6000, 4000);
        let orientation = StackSkyOrientation::source_frame_half_turn(6000, 4000, "test");
        let turned = maps.oriented(&orientation, 6000, 4000);
        assert_eq!((turned.stack_width, turned.stack_height), (6000, 4000));
        let mut expected = maps.coverage.clone();
        expected.reverse();
        assert_eq!(turned.coverage, expected);
        assert_eq!(
            turned.rejected.unwrap(),
            expected.iter().map(|n| n * 10.0).collect::<Vec<_>>()
        );
        assert_eq!(
            turned.weight.unwrap(),
            expected.iter().map(|n| n * 0.5).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_drizzled_stack_keeps_the_maps_of_its_input_grid() {
        // The maps were measured on a 3000 by 2000 grid; the stack was
        // drizzled to 6000 by 4000 and published as integrated.
        let maps = sized(counted(128, 128), 3000, 2000);
        let orientation = StackSkyOrientation::source_frame(6000, 4000, "test");
        assert_eq!(
            maps.oriented(&orientation, 6000, 4000),
            sized(maps, 6000, 4000)
        );
    }

    #[test]
    fn a_published_cell_outside_the_integrated_image_has_no_coverage() {
        // The published stack is twice as wide as the integrated image,
        // which lies in its left half.
        let maps = counted(2, 2);
        let orientation = StackSkyOrientation {
            output_width: 400,
            ..StackSkyOrientation::source_frame(200, 200, "test")
        };
        let placed = maps.oriented(&orientation, 200, 200);
        assert_eq!((placed.width, placed.height), (128, 128));
        assert_eq!((placed.stack_width, placed.stack_height), (400, 200));
        let row = |row: usize| &placed.coverage[row * 128..(row + 1) * 128];
        assert!(row(0)[..32].iter().all(|&value| value == 1.0));
        assert!(row(0)[32..64].iter().all(|&value| value == 2.0));
        assert!(row(0)[64..].iter().all(|&value| value == 0.0));
        assert!(row(127)[..32].iter().all(|&value| value == 3.0));
        assert!(row(127)[64..].iter().all(|&value| value == 0.0));
    }

    #[test]
    fn maps_are_written_read_and_removed() {
        let folder = tempfile::tempdir().unwrap();
        let path = stack_maps_path_beside(&folder.path().join("group-2.fits"));
        assert_eq!(path.file_name().unwrap(), "group-2-maps.json");
        assert_eq!(read_stack_maps(&path).unwrap(), None);
        let maps = counted(4, 3);
        write_stack_maps(&path, Some(&maps)).unwrap();
        assert_eq!(read_stack_maps(&path).unwrap(), Some(maps));
        write_stack_maps(&path, None).unwrap();
        assert_eq!(read_stack_maps(&path).unwrap(), None);
        // Removing maps that are not there is not an error.
        write_stack_maps(&path, None).unwrap();
    }

    #[test]
    fn a_maps_file_with_missing_cells_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("group-0-maps.json");
        let mut maps = counted(4, 3);
        maps.coverage.pop();
        std::fs::write(&path, serde_json::to_vec(&maps).unwrap()).unwrap();
        assert!(read_stack_maps(&path).is_err());
    }

    #[test]
    fn a_stack_s_depth_is_its_frames_weights_where_it_has_data() {
        // 256 pixels across make 128 cells of two. The last 64 pixels have
        // no frame, and neither does every second pixel of the first 64.
        let (width, height) = (256, 4);
        let reached = |x: usize| !(x >= 192 || x < 64 && x % 2 == 1);
        let coverage: Vec<u32> = (0..width * height)
            .map(|at| match at % width {
                x if !reached(x) => 0,
                x if x < 128 => 4,
                _ => 8,
            })
            .collect();
        let ones =
            seiza_stacking::LinearImage::new(width, height, 1, vec![1.0; width * height]).unwrap();
        let snapshot = seiza_stacking::StackSnapshot {
            image: ones.clone(),
            variance: ones,
            weight_sum: Some(coverage.iter().map(|&count| count as f32 * 0.25).collect()),
            coverage,
            rejected_samples: vec![0; width * height],
            accepted_frames: 8,
            rejected_frames: 0,
            acquisition: Default::default(),
        };
        let maps = StackMaps::of_snapshot(&snapshot).unwrap();
        let weight = maps.weight.as_ref().unwrap();
        // The cells half without data are as deep as the pixels with it.
        assert_eq!((maps.coverage[3], weight[3]), (2.0, 1.0));
        assert_eq!((weight[40], weight[70], weight[127]), (1.0, 2.0, 0.0));
        assert_eq!(maps.depth().unwrap().data, *weight);
        // Without the weights, the depth is how many frames there were.
        let older = StackMaps {
            weight: None,
            ..maps.clone()
        };
        assert_eq!(older.depth().unwrap().data, maps.coverage);
        let empty = StackMaps {
            coverage: vec![0.0; 6],
            weight: None,
            ..counted(3, 2)
        };
        assert!(empty.depth().is_none());
    }

    #[test]
    fn a_map_is_shaded_from_black_to_white_at_its_highest_cell() {
        let shaded = counted(2, 2).shaded_coverage(None);
        assert_eq!((shaded.width, shaded.height), (2, 2));
        assert_eq!(shaded.gray, vec![64, 128, 191, 255]);
        assert_eq!(
            (shaded.lowest, shaded.highest, shaded.white),
            (1.0, 4.0, 4.0)
        );
    }

    #[test]
    fn a_color_stack_s_map_is_shaded_by_one_channel_or_by_their_mean() {
        let maps = StackMaps {
            channels: 3,
            coverage: vec![3.0, 6.0, 9.0, 6.0, 6.0, 6.0],
            rejected: None,
            weight: None,
            ..counted(2, 1)
        };
        // The mean of the first cell's channels equals the second's.
        assert_eq!(maps.shaded_coverage(None).gray, vec![255, 255]);
        assert_eq!(maps.shaded_coverage(Some(0)).gray, vec![128, 255]);
        assert_eq!(maps.shaded_coverage(Some(2)).gray, vec![255, 170]);
        // A channel the maps do not have is the mean.
        assert_eq!(maps.shaded_coverage(Some(3)).gray, vec![255, 255]);
        assert!(maps.shaded_rejected(None).is_none());
    }

    #[test]
    fn a_rejection_map_s_white_is_below_a_few_cells_that_reject_far_more() {
        let mut maps = counted(20, 10);
        // 199 cells reject 2 samples and one rejects 500.
        let mut rejected = vec![2.0; 200];
        rejected[7] = 500.0;
        maps.rejected = Some(rejected);
        let shaded = maps.shaded_rejected(None).unwrap();
        assert_eq!((shaded.highest, shaded.white), (500.0, 2.0));
        assert!(shaded.gray.iter().all(|gray| *gray == 255));
        assert_eq!(
            shaded.rejected_words(),
            "Up to 500 samples left out per pixel. White is 2 or more."
        );
        // A map with nothing rejected is black and says so.
        maps.rejected = Some(vec![0.0; 200]);
        let none = maps.shaded_rejected(None).unwrap();
        assert!(none.gray.iter().all(|gray| *gray == 0));
        assert_eq!(none.rejected_words(), "The stack left out no samples.");
    }

    #[test]
    fn a_coverage_map_s_range_is_given_in_words() {
        let words = |coverage: Vec<f32>, frames| {
            StackMaps {
                coverage,
                rejected: None,
                ..counted(2, 1)
            }
            .shaded_coverage(None)
            .coverage_words(frames)
        };
        assert_eq!(
            words(vec![2.938, 3.0], 3),
            "2.94 to 3 of 3 frames reached each part. White is the most."
        );
        assert_eq!(words(vec![3.0, 3.0], 3), "All 3 frames reached every part.");
        assert_eq!(
            words(vec![2.0, 2.0], 3),
            "2 of 3 frames reached every part."
        );
        assert_eq!(words(vec![0.0, 0.0], 3), "No frame reached the stack.");
        assert_eq!(
            words(vec![12.34, 250.4], 300),
            "12.3 to 250 of 300 frames reached each part. White is the most."
        );
        assert_eq!(count_words(0.0164), "0.016");
        assert_eq!(count_words(0.5), "0.5");
    }
}
