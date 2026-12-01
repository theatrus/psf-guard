//! Healing: where a heal copies from, how its copy is matched to the place
//! healed, and what the canvas shows of a heal's source.
//!
//! A heal copies the pixels `offset` away over its stroke. When a stroke is
//! made, Studio renders the picture the heal reads around it on the CPU, as
//! an export does, and hands it to Seiza twice. `seiza_compose::heal::
//! find_source` chooses the offset when a person has not set one: a nearby
//! area, clear of the stroke, whose surroundings are like the stroke's and
//! that holds no star. `seiza_compose::heal::fit_match` measures what the
//! copy needs added, along the whole stroke, to meet the place healed. The
//! compositor adds it to what it copies.
//!
//! The search for a source renders a region of limited size. The match
//! renders the stroke's whole bounding box, which for a long stroke is much
//! of the picture, so it is measured on a thread of its own: the heal
//! copies its source as it is until the match is measured, and takes the
//! match when it is.

use super::file_layers::{spawn, Done};
use super::panes::{heal_offset_inside, scene};
use super::tools::PictureId;
use super::Studio;
use crate::store_tiles::StoreSource;
use crate::studio_model::{HealSurface, LayerSource, Place, Row, StepKind, Stroke};
use seiza_compose::picture::Segment;
use seiza_compose::render::{render_image, RenderOptions};
use seiza_compose::ReferenceRegion;
use uuid::Uuid;

/// The most pixels of the picture Studio renders to choose a heal's
/// source, about a second's rendering: a stroke is made while a person
/// waits. A wider brush is searched nearer the stroke, and one too wide
/// for that has its source three radii to the side.
const SEARCH_PIXELS: usize = 1_200_000;

/// Which heal the next click on the picture sets the source of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HealPick {
    /// The strokes made from now on.
    Next,
    /// A heal the document already has.
    Step(Uuid),
}

/// A heal's match being measured on a thread of its own.
pub(super) struct Matching {
    /// The picture that was open when the measure started.
    picture: PictureId,
    /// The heal the match is for.
    step: Uuid,
    /// The heal's stroke and source when the measure started. The match
    /// fits no other.
    stroke: Stroke,
    offset: [i64; 2],
    /// The match, or `None` when it could not be measured.
    done: Done<Option<HealSurface>>,
}

/// Whether a match measured for a heal of `stroke` from `offset` away still
/// fits the step `kind`: the step is a heal with that stroke and source.
fn match_fits(kind: &StepKind, stroke: &Stroke, offset: [i64; 2]) -> bool {
    matches!(
        kind,
        StepKind::Heal {
            stroke: own,
            offset: from,
            ..
        } if own == stroke && *from == offset
    )
}

/// Where a heal copies from, in words: "30 px right and 12 px up".
pub(super) fn offset_words(offset: [i64; 2]) -> Option<String> {
    let part = |amount: i64, positive: &str, negative: &str| match amount {
        0 => None,
        amount if amount > 0 => Some(format!("{amount} px {positive}")),
        amount => Some(format!("{} px {negative}", -amount)),
    };
    let parts: Vec<String> = [
        part(offset[0], "right", "left"),
        part(offset[1], "down", "up"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// A cross over `at`, as overlay segments: where an Option-click set the
/// next heal's source.
pub(super) fn source_cross(at: [f64; 2], size: f32, line: f32) -> Vec<Segment> {
    let [x, y] = at.map(|value| value as f32);
    [
        ([x - size, y], [x + size, y]),
        ([x, y - size], [x, y + size]),
    ]
    .into_iter()
    .map(|(from, to)| Segment {
        from,
        to,
        radius: line,
        hardness: 1.0,
        value: 1.0,
        blend: Default::default(),
    })
    .collect()
}

impl Studio {
    /// The place whose picture a heal added where the selection is reads,
    /// with the channels a heal there shifts: a layer alone in gray, or the
    /// layers up to a place in color. `None` for a heal of an input, which
    /// copies linear samples, or of a group.
    pub(super) fn heal_reads(&self) -> Option<Place> {
        let after = |layer: Uuid| {
            self.layer(layer)
                .and_then(|layer| layer.steps.last())
                .map(|step| step.id)
        };
        match &self.selected {
            Row::Layer(id) | Row::LayerStep { layer: id, .. } | Row::LayerMask(id) => {
                let layer = self.layer(*id)?;
                match &layer.source {
                    LayerSource::Group => None,
                    source if source.shows_pixels() => Some(Place::LayerEdit {
                        layer: *id,
                        after: after(*id),
                    }),
                    // Right above an adjustment: the layers up to it.
                    _ => Some(Place::Layer {
                        layer: *id,
                        alone: false,
                    }),
                }
            }
            Row::Combined | Row::Finish(_) | Row::Final | Row::Mask(_) => {
                let top = self.document.layers().last()?;
                Some(Place::Layer {
                    layer: top.id,
                    alone: false,
                })
            }
            Row::Input(_) | Row::InputStack(_) | Row::InputStep { .. } | Row::InputGroup { .. } => {
                None
            }
        }
    }

    /// The place whose picture a heal the document already has reads: its
    /// layer with the edits before it, or the layers beneath its own
    /// layer. `None` for a heal of an input, and for a heal with nothing
    /// beneath it.
    pub(super) fn heal_beneath(&self, step: Uuid) -> Option<Place> {
        let layers = self.document.layers();
        for (at, layer) in layers.iter().enumerate() {
            if let Some(place) = layer.steps.iter().position(|own| own.id == step) {
                return Some(Place::LayerEdit {
                    layer: layer.id,
                    after: place.checked_sub(1).map(|before| layer.steps[before].id),
                });
            }
            if layer
                .source
                .adjustment_step()
                .is_some_and(|own| own.id == step)
            {
                return at.checked_sub(1).map(|beneath| Place::Layer {
                    layer: layers[beneath].id,
                    alone: false,
                });
            }
        }
        None
    }

    /// `region` of the picture at `place`, rendered on the CPU as an export
    /// renders it: the samples row by row, and how many channels each
    /// pixel has.
    fn heal_picture(
        &mut self,
        place: &Place,
        region: ReferenceRegion,
    ) -> Option<(Vec<f32>, usize)> {
        let view_stretch = self.view_stretch_stages();
        self.rendered_place(place, region, &view_stretch)
    }

    /// The picture at `place` as an export renders it, with `view_stretch`
    /// drawing what the document does not stretch there, and the store it
    /// is rendered from. `None` when no store is open.
    fn place_picture(
        &mut self,
        place: &Place,
        view_stretch: &[seiza_stretch::StretchModel],
    ) -> Option<(seiza_compose::picture::Picture, std::path::PathBuf)> {
        let store = self.store_path()?.to_path_buf();
        let (mut drawn, states) = scene(
            &self.document,
            &self.band_info,
            &place.view(),
            self.scene_version,
            self.picture_samples
                .as_ref()
                .map(|(id, samples)| (*id, samples.as_slice())),
            &mut self.resolved_chains,
            view_stretch,
        );
        drawn.stretches = self.analysis(&states);
        Some((drawn.picture(&[]), store))
    }

    /// `region` of the picture at `place`, rendered on the CPU as an export
    /// renders it, with `view_stretch` drawing what the document does not
    /// stretch there: none leaves it as its samples are.
    pub(super) fn rendered_place(
        &mut self,
        place: &Place,
        region: ReferenceRegion,
        view_stretch: &[seiza_stretch::StretchModel],
    ) -> Option<(Vec<f32>, usize)> {
        let (picture, store) = self.place_picture(place, view_stretch)?;
        let (tiles, _) = crate::store_tiles::open_store(&store).ok()?;
        let source = StoreSource::new(tiles).with_planes(self.derived.clone());
        let image = render_image(&picture, &source, region, &RenderOptions::default()).ok()?;
        Some((image.data, image.channels))
    }

    /// Where a heal of `stroke` copies from. `wanted` is the offset a
    /// person set, kept inside the picture. Without one, Seiza chooses a
    /// source from the picture at `place`; where it cannot, the brush is
    /// too wide to search, or the heal reads no picture Studio can render,
    /// the source is three radii to the side.
    pub(super) fn heal_source_for(
        &mut self,
        place: Option<&Place>,
        stroke: &Stroke,
        wanted: Option<[i64; 2]>,
    ) -> [i64; 2] {
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        if wanted.is_some() {
            return heal_offset_inside(stroke, wanted, size);
        }
        let started = std::time::Instant::now();
        let chosen = (|| {
            let region = seiza_compose::heal::search_region_within(
                &stroke.points,
                stroke.radius,
                size,
                SEARCH_PIXELS,
            )?;
            let (samples, channels) = self.heal_picture(place?, region)?;
            seiza_compose::heal::find_source(
                &stroke.points,
                stroke.radius,
                &samples,
                channels,
                region,
                size,
            )
        })();
        if super::timing() {
            eprintln!(
                "heal source {chosen:?} in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        chosen.unwrap_or_else(|| heal_offset_inside(stroke, None, size))
    }

    /// Starts measuring what the heal `step`, of `stroke` from `offset`
    /// away, adds to its copy so it meets the place healed, on the picture
    /// at `place`. The picture is rendered and measured on a thread of its
    /// own, since a long stroke's bounding box is much of the picture;
    /// [`Self::follow_heal_matches`] gives the heal its match when it is
    /// measured. Until then the heal copies its source as it is. Nothing
    /// starts for a heal that reads no picture Studio can render.
    pub(super) fn start_heal_match(
        &mut self,
        place: Option<&Place>,
        step: Uuid,
        stroke: &Stroke,
        offset: [i64; 2],
    ) {
        // A measure under way for this heal is for a stroke or a source it
        // no longer has.
        self.heal_matching.retain(|matching| matching.step != step);
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        let Some(place) = place else {
            return;
        };
        let Some(region) =
            seiza_compose::heal::match_region(&stroke.points, stroke.radius, offset, size)
        else {
            return;
        };
        let view_stretch = self.view_stretch_stages();
        let Some((picture, store)) = self.place_picture(place, &view_stretch) else {
            return;
        };
        let planes = self.derived.clone();
        let (points, radius) = (stroke.points.clone(), stroke.radius);
        let timed = super::timing();
        let done = spawn("match heal", move || {
            let started = std::time::Instant::now();
            let (tiles, _) = crate::store_tiles::open_store(&store)?;
            let source = StoreSource::new(tiles).with_planes(planes);
            let image = render_image(&picture, &source, region, &RenderOptions::default())
                .map_err(|error| error.to_string())?;
            let fitted = seiza_compose::heal::fit_match(
                &points,
                radius,
                offset,
                &image.data,
                image.channels,
                region,
            );
            if timed {
                eprintln!(
                    "heal match {} in {:.1} ms",
                    if fitted.is_some() {
                        "fitted"
                    } else {
                        "not measured"
                    },
                    started.elapsed().as_secs_f64() * 1e3
                );
            }
            Ok(fitted.as_ref().map(HealSurface::from))
        });
        self.heal_matching.push(Matching {
            picture: self.picture_id(),
            step,
            stroke: stroke.clone(),
            offset,
            done,
        });
    }

    /// Whether the match of the heal `step` is being measured.
    pub(super) fn heal_match_measuring(&self, step: Uuid) -> bool {
        self.heal_matching
            .iter()
            .any(|matching| matching.step == step)
    }

    /// Whether any heal's match is being measured.
    pub(super) fn heal_matches_measuring(&self) -> bool {
        !self.heal_matching.is_empty()
    }

    /// Gives each heal the match that was measured for it. A match is
    /// dropped when another picture is open, or when its heal is gone or
    /// has another stroke or source than the one measured. The match is
    /// part of the heal's edit, not an edit of its own to undo.
    pub(super) fn follow_heal_matches(&mut self) {
        let picture = self.picture_id();
        let mut measured = Vec::new();
        self.heal_matching.retain(|matching| {
            let Some(done) = matching.done.lock().expect("heal match").take() else {
                return true;
            };
            if matching.picture == picture {
                measured.push((
                    matching.step,
                    matching.stroke.clone(),
                    matching.offset,
                    done,
                ));
            }
            false
        });
        let mut changed = false;
        for (step, stroke, offset, done) in measured {
            let fits = self
                .document
                .step(step)
                .is_some_and(|(_, record)| match_fits(&record.kind, &stroke, offset));
            if !fits {
                continue;
            }
            match done {
                Ok(Some(surface)) => {
                    self.studio_change(|this| {
                        this.document.set_heal(step, offset, Some(surface));
                    });
                    changed = true;
                }
                Ok(None) => self.say(
                    "The heal's copy could not be matched to the place healed, so the heal copies its source as it is.",
                ),
                Err(reason) => self.say(&format!(
                    "The heal's copy was not matched to the place healed, so the heal copies its source as it is: {reason}"
                )),
            }
        }
        if changed {
            self.refresh_canvas();
        }
    }

    /// Changes a heal the document has: where it copies from, and whether
    /// its copy is matched to the place healed. `offset` of `None` keeps
    /// the heal's source, and `Some(None)` has Seiza choose one. The match
    /// is measured again for the source the heal ends with, on a thread of
    /// its own: a heal whose source changed copies its source as it is
    /// until the match is measured. Returns whether `step` is a heal.
    pub(super) fn change_heal(
        &mut self,
        step: Uuid,
        offset: Option<Option<[i64; 2]>>,
        matched: Option<bool>,
    ) -> bool {
        let Some((_, record)) = self.document.step(step) else {
            return false;
        };
        let StepKind::Heal {
            stroke,
            offset: current,
            shift,
            matched: surface,
        } = &record.kind
        else {
            return false;
        };
        let stroke = stroke.clone();
        let was_matched = surface.is_some()
            || shift.iter().any(|value| *value != 0.0)
            || self.heal_match_measuring(step);
        let (current, kept) = (*current, surface.clone());
        let place = self.heal_beneath(step);
        let offset = match offset {
            Some(wanted) => self.heal_source_for(place.as_ref(), &stroke, wanted),
            None => current,
        };
        let matches = matched.unwrap_or(was_matched);
        // The match the heal has still fits a source that did not change,
        // until it is measured again.
        let surface = kept.filter(|_| matches && offset == current);
        let changed = self.document.set_heal(step, offset, surface);
        if matches {
            self.start_heal_match(place.as_ref(), step, &stroke, offset);
        } else {
            self.heal_matching.retain(|matching| matching.step != step);
        }
        self.refresh_canvas();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_fits_only_the_heal_it_was_measured_for() {
        let stroke = Stroke {
            points: vec![[10.0, 10.0], [400.0, 10.0]],
            radius: 12.0,
            hardness: 0.5,
            mode: crate::studio_model::StrokeMode::Add,
            opacity: None,
        };
        let heal = |stroke: &Stroke, offset| StepKind::Heal {
            stroke: stroke.clone(),
            offset,
            shift: Vec::new(),
            matched: None,
        };
        assert!(match_fits(&heal(&stroke, [30, 0]), &stroke, [30, 0]));
        // The heal's source changed while its match was measured.
        assert!(!match_fits(&heal(&stroke, [0, 40]), &stroke, [30, 0]));
        // The heal has another stroke.
        let longer = Stroke {
            points: vec![[10.0, 10.0], [900.0, 10.0]],
            ..stroke.clone()
        };
        assert!(!match_fits(&heal(&longer, [30, 0]), &stroke, [30, 0]));
        // The step is not a heal.
        let other = StepKind::Operation {
            operation: "stretch".to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: serde_json::Value::Null,
        };
        assert!(!match_fits(&other, &stroke, [30, 0]));
    }

    #[test]
    fn a_heal_s_source_is_said_in_words() {
        assert_eq!(offset_words([0, 0]), None);
        assert_eq!(offset_words([30, 0]).as_deref(), Some("30 px right"));
        assert_eq!(
            offset_words([-8, 12]).as_deref(),
            Some("8 px left and 12 px down")
        );
        assert_eq!(offset_words([0, -5]).as_deref(), Some("5 px up"));
    }
}
