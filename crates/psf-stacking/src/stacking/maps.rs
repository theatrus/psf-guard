//! A stack's coverage and rejection maps: how many frames reached each part
//! of the stack, and how many samples the stack left out there. A noisy
//! patch or a dark hole in a stack shows in one map or the other.
//!
//! Seiza measures both in its stack report, as block means on a grid of at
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
    pub rejected: Option<Vec<f32>>,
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
            coverage: coverage.values.iter().map(|&value| value as f32).collect(),
            rejected,
        })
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
        let mut coverage = vec![0.0; cells];
        let mut rejected = self.rejected.as_ref().map(|_| vec![0.0; cells]);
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
                coverage[to..to + self.channels]
                    .copy_from_slice(&self.coverage[from..from + self.channels]);
                if let (Some(rejected), Some(source)) = (rejected.as_mut(), self.rejected.as_ref())
                {
                    rejected[to..to + self.channels]
                        .copy_from_slice(&source[from..from + self.channels]);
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
            coverage,
            rejected,
        }
    }

    /// Whether the lists hold a value for every cell and channel.
    fn is_whole(&self) -> bool {
        let cells = self.width * self.height * self.channels;
        cells > 0
            && self.stack_width > 0
            && self.stack_height > 0
            && self.coverage.len() == cells
            && self.rejected.as_ref().is_none_or(|map| map.len() == cells)
    }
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

/// The maps beside the stack FITS at `fits`: `group-2.fits` keeps them in
/// `group-2-maps.json`.
pub fn stack_maps_path_beside(fits: &FsPath) -> std::path::PathBuf {
    let stem = fits.file_stem().unwrap_or_default().to_string_lossy();
    fits.with_file_name(format!("{stem}-maps.json"))
}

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
}
