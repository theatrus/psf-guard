//! The Stack row's pictures of a stack's coverage and rejection maps: how
//! many frames reached each part of the stack, and how many samples the
//! stack left out there.
//!
//! PSF Guard and PSF Studio's stacker keep the maps beside a stack
//! ([`psf_stacking::stacking::maps`]), and a picture opened from a server
//! downloads them with its stacks. The pictures are made when a Stack row
//! is selected, from the one stack's maps.

use super::panes::{CONTROL, QUIET};
use super::widgets::column;
use super::Studio;
use crate::studio_model::{InputName, Row};
use gpui::{div, img, prelude::*, px, rgb, ObjectFit, RenderImage};
use psf_stacking::stacking::maps::{read_stack_maps, ShadedMap, StackMaps};
use psf_studio_core::osc::OscMode;
use psf_studio_core::prepare::StackFacts;
use std::path::PathBuf;
use std::sync::Arc;

/// The pictures of one stack's maps, with what they were made from.
pub(super) struct StackMapPictures {
    /// The maps' file, and the channel of it the pictures show.
    of: (PathBuf, Option<usize>),
    /// `None` when the file could not be read.
    shown: Option<Shown>,
}

struct Shown {
    /// The stack's width over its height.
    aspect: f32,
    coverage: Arc<RenderImage>,
    coverage_words: String,
    /// `None` for a stack that kept no count of what it left out.
    rejected: Option<(Arc<RenderImage>, String)>,
}

impl Shown {
    fn of(maps: &StackMaps, channel: Option<usize>) -> Option<Self> {
        let coverage = maps.shaded_coverage(channel);
        let rejected = maps.shaded_rejected(channel);
        Some(Self {
            aspect: maps.stack_width as f32 / maps.stack_height.max(1) as f32,
            coverage_words: coverage.coverage_words(maps.accepted_frames),
            coverage: gray_image(&coverage)?,
            rejected: rejected
                .and_then(|rejected| Some((gray_image(&rejected)?, rejected.rejected_words()))),
        })
    }

    fn images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        std::iter::once(self.coverage).chain(self.rejected.map(|(image, _)| image))
    }
}

/// A shaded map as GPUI draws it. The image has one pixel for each cell.
fn gray_image(map: &ShadedMap) -> Option<Arc<RenderImage>> {
    let bgra = map
        .gray
        .iter()
        .flat_map(|gray| [*gray, *gray, *gray, 255])
        .collect();
    let image = image::RgbaImage::from_raw(map.width as u32, map.height as u32, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(image)
    ])))
}

/// Which channel of its stack's maps an input shows. A channel split from
/// a one-shot-color stack as red, green or blue shows that color's; a line
/// solved from all three shows their mean, as `None` does.
fn map_channel(facts: &StackFacts) -> Option<usize> {
    let origin = facts.osc.as_ref()?;
    if origin.split.mode != OscMode::Rgb {
        return None;
    }
    match facts.channel.as_str().role_and_number().0 {
        "red" => Some(0),
        "green" => Some(1),
        "blue" => Some(2),
        _ => None,
    }
}

impl Studio {
    /// The maps' file and channel for the selected Stack row, when its
    /// stack has maps.
    fn wanted_stack_maps(&self) -> Option<(PathBuf, Option<usize>)> {
        let Row::InputStack(channel) = &self.selected else {
            return None;
        };
        let facts = self.stack_facts_of(channel.stack())?;
        Some((facts.maps.clone()?, map_channel(facts)))
    }

    /// Makes the pictures for the selected Stack row when they are not the
    /// ones held, and forgets the ones held when no such row is selected.
    /// The file is read once for a selection: [`Self::forget_stack_maps`]
    /// has it read again.
    pub(super) fn follow_stack_maps(&mut self) {
        let wanted = self.wanted_stack_maps();
        if wanted.as_ref() == self.stack_maps.as_ref().map(|held| &held.of) {
            return;
        }
        self.forget_stack_maps();
        self.stack_maps = wanted.map(|of| StackMapPictures {
            shown: read_stack_maps(&of.0)
                .ok()
                .flatten()
                .and_then(|maps| Shown::of(&maps, of.1)),
            of,
        });
    }

    /// Forgets the pictures held, so the next selection reads the maps as
    /// they are then. The window frees the images at its next frame.
    pub(super) fn forget_stack_maps(&mut self) {
        if let Some(shown) = self.stack_maps.take().and_then(|held| held.shown) {
            self.stale_stack_maps.extend(shown.images());
        }
    }

    /// The images of pictures no longer shown, for the window to free.
    pub(super) fn take_stale_stack_maps(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.stale_stack_maps)
    }

    /// The pictures of `channel`'s stack's maps, each over what its range
    /// is. `None` for a stack with no maps.
    pub(super) fn stack_maps_block(&self, channel: &str) -> Option<gpui::Div> {
        let facts = self.stack_facts_of(channel.stack())?;
        let held = self.stack_maps.as_ref()?;
        if held.of != (facts.maps.clone()?, map_channel(facts)) {
            return None;
        }
        let Some(shown) = &held.shown else {
            return Some(column().child(Self::note(
                "The stack's coverage and rejection maps could not be read.",
            )));
        };
        let (width, height) = picture_size(shown.aspect);
        let picture = |name: &'static str, image: &Arc<RenderImage>, words: &str| {
            column()
                .child(Self::group_name(name))
                .child(
                    // The image has one pixel for each cell, so it is
                    // stretched to the stack's shape. The edge shows how
                    // far a map that is mostly black reaches.
                    div()
                        .relative()
                        .w(px(width))
                        .h(px(height))
                        .border_1()
                        .border_color(rgb(CONTROL))
                        .child(
                            img(image.clone())
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .child(words.to_string()),
                )
        };
        Some(
            column()
                .child(picture("Coverage", &shown.coverage, &shown.coverage_words))
                .children(shown.rejected.as_ref().map(|(image, words)| {
                    picture("Rejected samples", image, words)
                }))
                .children(Self::help(
                    "Coverage is how many frames reached each part of the stack: an edge only some frames cover is darker and noisier. Rejected samples is how many samples the stack left out as outliers there. Each map is drawn at 128 cells on its longer side.",
                )),
        )
    }
}

/// The longer side of a map's picture.
const MAP_SIDE: f32 = 240.0;

/// How large a map's picture is drawn for a stack whose width over its
/// height is `aspect`: [`MAP_SIDE`] on its longer side, and no thinner
/// than a quarter of that.
fn picture_size(aspect: f32) -> (f32, f32) {
    let aspect = if aspect.is_finite() {
        aspect.clamp(0.25, 4.0)
    } else {
        1.0
    };
    if aspect >= 1.0 {
        (MAP_SIDE, MAP_SIDE / aspect)
    } else {
        (MAP_SIDE * aspect, MAP_SIDE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::osc::OscSplit;
    use psf_studio_core::prepare::OscOrigin;

    fn facts(channel: &str, mode: Option<OscMode>) -> StackFacts {
        StackFacts {
            channel: channel.to_string(),
            label: None,
            filter: None,
            frames: None,
            exposure_seconds: None,
            file: None,
            osc: mode.map(|mode| OscOrigin {
                file: PathBuf::from("/stacks/color.fits"),
                filter: None,
                split: OscSplit::of(mode),
            }),
            clipping_map: false,
            saturation: None,
            maps: None,
        }
    }

    #[test]
    fn a_split_channel_shows_its_color_of_the_color_stack_s_maps() {
        assert_eq!(map_channel(&facts("red", Some(OscMode::Rgb))), Some(0));
        assert_eq!(map_channel(&facts("green.2", Some(OscMode::Rgb))), Some(1));
        assert_eq!(map_channel(&facts("blue", Some(OscMode::Rgb))), Some(2));
        // A line is solved from all three colors.
        assert_eq!(map_channel(&facts("ha", Some(OscMode::HaOiii))), None);
        // A mono stack's maps have one channel.
        assert_eq!(map_channel(&facts("red", None)), None);
    }

    #[test]
    fn a_map_s_picture_has_the_stack_s_shape() {
        assert_eq!(picture_size(1.5), (240.0, 160.0));
        assert_eq!(picture_size(0.5), (120.0, 240.0));
        // A very long stack's picture stays wide enough to see.
        assert_eq!(picture_size(20.0), (240.0, 60.0));
        assert_eq!(picture_size(f32::NAN), (240.0, 240.0));
    }

    #[test]
    fn a_shaded_map_is_an_image_of_one_pixel_for_each_cell() {
        let map = ShadedMap {
            width: 2,
            height: 1,
            gray: vec![0, 255],
            lowest: 0.0,
            highest: 1.0,
            white: 1.0,
        };
        let image = gray_image(&map).unwrap();
        assert_eq!(image.size(0), gpui::size(2.into(), 1.into()));
        // A map whose shades do not fill its cells is no image.
        assert!(gray_image(&ShadedMap {
            gray: vec![0],
            ..map
        })
        .is_none());
    }
}
