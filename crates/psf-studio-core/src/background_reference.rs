//! A reference image for background extraction, placed on a picture's grid.
//!
//! A Background extraction step with the multiscale method can fit what a
//! picture has and a reference image of the same sky has not
//! (`seiza_background::fit_background_against_reference`): a wider field or
//! a survey image, which shows the same objects without the picture's
//! gradient. Seiza needs the reference on the picture's own pixels, so
//! this module places it there:
//!
//! 1. The file is the picture's own copy, in the files folder beside its
//!    sources folder ([`files_folder`]), under the name its content gives
//!    it, as a file layer's is.
//! 2. Its plate solution is the one its header gives, else the one the
//!    step's settings keep with the file, which [`solve`] makes from its
//!    stars when the file is chosen. The solution is in the document, so
//!    it goes wherever the document goes.
//! 3. The picture's plate solution is the kept solve of its first stack,
//!    carried through the stack's layout, as color calibration reads it.
//! 4. `seiza_stacking::reproject` resamples the reference onto the
//!    picture's grid, with the pixels it does not cover left empty.
//!
//! Which channel of the reference an input is fitted against is
//! [`ReferenceOnGrid::plane`]'s rule.

use crate::color::StackColorRole;

/// A reference image on a picture's grid: one sample per pixel and
/// channel, channels interleaved, not finite where the reference does not
/// cover the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceOnGrid {
    pub width: usize,
    pub height: usize,
    /// One for a mono reference, three for red, green and blue.
    pub channels: usize,
    pub data: Vec<f32>,
    /// The share of the picture's pixels the reference covers, from 0 to 1.
    pub covered: f64,
}

impl ReferenceOnGrid {
    /// The reference an input of `role` is fitted against, one sample per
    /// pixel.
    ///
    /// A mono reference is used as it is for every input. Of a color
    /// reference, red, green and blue are each fitted against the channel
    /// of the same name, and any other input (luminance or a narrowband
    /// line) against the mean of the three. The fit finds the factor
    /// between the two brightness scales itself, so the reference need
    /// not be taken through the input's filter; it needs to show the same
    /// structure.
    pub fn plane(&self, role: StackColorRole) -> Vec<f32> {
        if self.channels != 3 {
            return self
                .data
                .iter()
                .step_by(self.channels.max(1))
                .copied()
                .collect();
        }
        let channel = match role {
            StackColorRole::Red => Some(0),
            StackColorRole::Green => Some(1),
            StackColorRole::Blue => Some(2),
            _ => None,
        };
        (0..self.data.len() / 3)
            .map(|pixel| {
                let at = 3 * pixel;
                match channel {
                    Some(channel) => self.data[at + channel],
                    None => (self.data[at] + self.data[at + 1] + self.data[at + 2]) / 3.0,
                }
            })
            .collect()
    }
}

/// The folder that holds the files a picture's document keeps, beside its
/// sources folder: `Iris.sources` has `Iris.files`, which is also where
/// [`crate::studio::layer_files_folder`] puts them beside `Iris.json`.
pub fn files_folder(sources: &std::path::Path) -> std::path::PathBuf {
    sources.with_extension("files")
}

#[cfg(feature = "calibration")]
pub use placing::{place, solve, wcs_of};

#[cfg(feature = "calibration")]
mod placing {
    use super::{files_folder, ReferenceOnGrid};
    use crate::calibration::{
        carry_wcs, is_mosaic_source, read_solve, solve_stack_file, wcs_from_response, FirstStack,
        KeptSolve, PointingHint,
    };
    use crate::studio::LayerFile;
    use seiza_stacking::LinearImage;
    use std::path::{Path, PathBuf};

    /// The picture's copy of a reference file.
    fn copy_of(sources: &Path, file: &LayerFile) -> Result<PathBuf, String> {
        let copy = files_folder(sources).join(file.stored_name());
        if copy.is_file() {
            Ok(copy)
        } else {
            Err(format!(
                "the reference image {} is not in {}",
                file.name,
                files_folder(sources).display()
            ))
        }
    }

    /// The plate solution a FITS or XISF file's own header gives, if it
    /// gives one.
    fn header_wcs(path: &Path) -> Option<seiza::Wcs> {
        if !crate::image_io::is_image_path(path) {
            return None;
        }
        seiza_image_io::read_astronomy(path).ok()?.solve_prior().wcs
    }

    /// The plate solution of the reference file at `path`: its header's,
    /// else `solution`, the one the step's settings keep with the file.
    /// `None` when it has neither.
    pub fn wcs_of(path: &Path, solution: Option<&serde_json::Value>) -> Option<seiza::Wcs> {
        header_wcs(path).or_else(|| {
            let kept: KeptSolve = serde_json::from_value(solution?.clone()).ok()?;
            Some(wcs_from_response(&kept.wcs))
        })
    }

    /// Plate solves the reference file at `path` from its stars, when its
    /// header gives no plate solution. `catalogs` is a folder that holds
    /// the star catalog and the blind index, or `None` for Seiza's
    /// standard places.
    ///
    /// Returns the solution to keep in the step's settings with the file,
    /// or `None` for a file whose header has one. The error says why the
    /// file could not be solved: such a file cannot be a reference.
    pub fn solve(
        path: &Path,
        catalogs: Option<&Path>,
    ) -> Result<Option<serde_json::Value>, String> {
        if header_wcs(path).is_some() {
            return Ok(None);
        }
        let solved = solve_stack_file(path, PointingHint::default(), catalogs)?;
        serde_json::to_value(&solved)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// The reference file's samples, in the row order its plate solution
    /// counts in: a FITS or XISF file as stored, and any other image
    /// upright.
    fn read(path: &Path) -> Result<LinearImage, String> {
        let said = |error: &dyn std::fmt::Display| format!("reading the reference image: {error}");
        if crate::image_io::is_image_path(path) {
            return crate::image_io::open_linear_frame(path)
                .map(|frame| frame.image)
                .map_err(|error| said(&error));
        }
        let image = seiza_image_io::open(path).map_err(|error| said(&error))?;
        LinearImage::new(image.width, image.height, image.channels, image.samples)
            .map_err(|error| said(&error))
    }

    /// Places a picture's reference image on the picture's grid. `sources`
    /// is the picture's sources folder, which lists its first stack and
    /// keeps that stack's plate solve. `solution` is the plate solution
    /// the step's settings keep with the file, for a file whose header
    /// has none.
    ///
    /// Refuses a reference with no plate solution, a picture with no plate
    /// solve of its first stack, a mosaic, and a reference that covers
    /// none of the picture.
    pub fn place(
        sources: &Path,
        file: &LayerFile,
        solution: Option<&serde_json::Value>,
    ) -> Result<ReferenceOnGrid, String> {
        let copy = copy_of(sources, file)?;
        let from = wcs_of(&copy, solution).ok_or_else(|| {
            format!(
                "the reference image {} has no plate solution: its header gives none, and the \
                 picture keeps none for it. Choose the file again",
                file.name
            )
        })?;
        let first = FirstStack::read(sources)?;
        let layout = first.layout.as_ref().ok_or(
            "the first stack records no sky layout, so a reference image cannot be placed on it",
        )?;
        if is_mosaic_source(&layout.source) {
            return Err(
                "a mosaic needs a solve of its canvas, which is not made yet, so a reference \
                 image cannot be placed on it"
                    .into(),
            );
        }
        let solve = read_solve::<KeptSolve>(sources, &first.identity).ok_or(
            "the picture has no plate solve of its first stack, which places a reference image \
             on it",
        )?;
        let to = carry_wcs(
            &wcs_from_response(&solve.wcs),
            layout.source_to_output,
            None,
        )?;
        let image = read(&copy)?;
        if !matches!(image.channels, 1 | 3) {
            return Err(format!(
                "the reference image {} has {} channels; a reference has one, or red, green and \
                 blue",
                file.name, image.channels
            ));
        }
        let placed = seiza_stacking::reproject(
            &image,
            &from,
            &to,
            layout.output_width,
            layout.output_height,
            &seiza_stacking::ReprojectOptions::default(),
        )
        .map_err(|error| format!("placing the reference image {}: {error}", file.name))?;
        let pixels = (layout.output_width * layout.output_height).max(1);
        let covered = placed
            .image
            .data
            .chunks_exact(image.channels)
            .filter(|pixel| pixel.iter().all(|sample| sample.is_finite()))
            .count() as f64
            / pixels as f64;
        if covered == 0.0 {
            return Err(format!(
                "the reference image {} does not cover the picture: the two show different sky",
                file.name
            ));
        }
        Ok(ReferenceOnGrid {
            width: layout.output_width,
            height: layout.output_height,
            channels: image.channels,
            data: placed.image.data,
            covered,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_input_is_fitted_against_its_own_channel_of_a_color_reference() {
        let color = ReferenceOnGrid {
            width: 2,
            height: 1,
            channels: 3,
            data: vec![1.0, 2.0, 6.0, 10.0, f32::NAN, 30.0],
            covered: 0.5,
        };
        assert_eq!(color.plane(StackColorRole::Red), [1.0, 10.0]);
        assert_eq!(color.plane(StackColorRole::Blue), [6.0, 30.0]);
        let green = color.plane(StackColorRole::Green);
        assert_eq!(green[0], 2.0);
        assert!(green[1].is_nan());
        // Any other input takes the mean of the three, which is missing
        // where one of them is.
        for role in [
            StackColorRole::Luminance,
            StackColorRole::Ha,
            StackColorRole::Oiii,
        ] {
            let mean = color.plane(role);
            assert_eq!(mean[0], 3.0);
            assert!(mean[1].is_nan());
        }
        // A mono reference is itself for every input.
        let mono = ReferenceOnGrid {
            width: 2,
            height: 1,
            channels: 1,
            data: vec![4.0, 5.0],
            covered: 1.0,
        };
        assert_eq!(mono.plane(StackColorRole::Red), [4.0, 5.0]);
        assert_eq!(mono.plane(StackColorRole::Sii), [4.0, 5.0]);
        assert_eq!(
            files_folder(std::path::Path::new("/pictures/Iris.sources")),
            std::path::PathBuf::from("/pictures/Iris.files")
        );
    }
}
