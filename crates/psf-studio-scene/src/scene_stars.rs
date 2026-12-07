//! The planes of stars a scene's layers read: stars stretched by a Star
//! stretch, and stars reduced, each worked out from the whole image.

use super::*;

/// The planes of the stars `channel` stretched by the Star stretch that
/// stretches them ([`star_stretch_step`]), and of them reduced by
/// `reduction`, when the store has them: worked out from the whole image,
/// so a plane not done yet is asked for in `asked` and the stars are drawn
/// as their input is stretched until then. `None` for a channel no enabled
/// Star stretch stretches, or for a store that stretched its stars.
///
/// A Star stretch of a group stretches the stars of each of the group's
/// inputs the store has over one range, so each star keeps its color.
///
/// With no reduction and no HDR boost, the plane is the stars over the
/// range of those inputs with them, before the curve, and the third
/// value is the curve as a transfer the canvas applies as it draws
/// ([`star_transfer`]): a change of the Star stretch's amount then needs no
/// plane worked out again. A reduction reads the stretched stars and the
/// HDR boost has no stage on the canvas, so with either the plane is the
/// stars stretched, and there is no transfer.
pub(super) fn stretched_stars_planes(
    document: &Document,
    bands: &Bands,
    channel: &str,
    reduction: Option<f32>,
    asked: &mut LayerPlanes,
) -> Option<StarPlanes> {
    let step =
        crate::studio_model::star_stretch_step(document, channel).filter(|step| step.enabled)?;
    // The stars stretched together that the store has, with the input
    // each was taken out of.
    let members: Vec<(String, usize, usize)> = crate::studio_model::star_stretch_members(step)
        .into_iter()
        .filter_map(|stars| {
            let input = stars.stars_of()?.to_string();
            let (from, band) = (bands.band_of(&input)?, bands.band_of(&stars)?);
            Some((input, from, band))
        })
        .collect();
    let pick = members
        .iter()
        .position(|(input, _, _)| crate::studio_model::stars_channel(input) == channel)?;
    let strength = amount(step).clamp(0.0, 8.0);
    let reduced_wanted = reduction
        .map(reduction_milli)
        .is_some_and(|milli| milli > 0);
    // The stars may rise above white: from the Star stretch's Headroom
    // from, by its Headroom amount of the headroom. An SDR picture has no
    // headroom of its own, so its stars rise by the amount of the headroom
    // a picture made HDR starts with, and come back under white with their
    // colors kept (`under_white`).
    let under_white = document.headroom.is_none();
    let headroom = document.headroom.unwrap_or(tone_step::DEFAULT_HEADROOM);
    let hdr = Some(headroom).and_then(|headroom| {
        let StepKind::Operation { settings, .. } = &step.kind else {
            return None;
        };
        let knee = document.hdr_knee.unwrap_or(tone_step::DEFAULT_HDR_KNEE);
        let (from, share) = crate::studio_model::star_hdr(settings, f64::from(knee));
        let stops = f64::from(headroom) * share;
        (stops > 0.0).then(|| {
            (
                (from * 1000.0).round() as u32,
                (stops * 1000.0).round() as u32,
            )
        })
    });
    let starless: Vec<usize> = members.iter().map(|(_, from, _)| *from).collect();
    let stars: Vec<usize> = members.iter().map(|(_, _, band)| *band).collect();
    if stars.iter().any(|band| bands.is_display(*band)) {
        return None;
    }
    // Each channel as its star removal left it: the Linear steps up to and
    // including that one.
    let states: Vec<BandState> = members
        .iter()
        .map(|(color, band, _)| {
            let mut reached = Vec::new();
            for listed in crate::studio_model::input_steps(document, color) {
                let Some((stage, step)) = document.step(listed.id) else {
                    continue;
                };
                if stage != StageKind::Linear || !step.enabled {
                    continue;
                }
                let background = step.kind.name() == flow_operations::BACKGROUND;
                reached.push((listed.id, background.then(|| amount(step))));
                if step.kind.name() == flow_operations::STAR_REMOVAL {
                    break;
                }
            }
            bands.state_after(*band, &reached).0
        })
        .chain(stars.iter().map(|_| BandState::default()))
        .collect();
    // Keeping each star's color takes every channel of the star at a pixel,
    // which a band's curve on the canvas does not have. One input alone has
    // no other channel to keep in proportion.
    let keep_color = members.len() > 1
        && match &step.kind {
            StepKind::Operation { settings, .. } => crate::studio_model::star_keeps_color(settings),
            _ => false,
        };
    // Drawn live: the plane holds the stars before the curve, which an
    // amount of 0 leaves as they are.
    let live = !reduced_wanted && hdr.is_none() && !keep_color;
    let preserve = match &step.kind {
        StepKind::Operation { settings, .. } => {
            crate::studio_model::star_preserve_highlights(settings)
        }
        _ => crate::studio_model::STAR_PRESERVE_HIGHLIGHTS_DEFAULT,
    };
    // Drawn live, the plane holds the stars before the whole curve.
    let (amount_milli, preserve_milli) = if live {
        (0, 0)
    } else {
        (
            (strength * 1000.0).round() as u32,
            (preserve * 1000.0).round() as u32,
        )
    };
    let key = |reduced_milli: u32| DerivedKey {
        kind: DerivedKind::StretchedStars {
            pick,
            amount_milli,
            preserve_milli,
            keep_color,
            reduced_milli,
            hdr,
            under_white: under_white && hdr.is_some(),
        },
        bands: starless.iter().chain(&stars).copied().collect(),
        states: states.clone(),
        range: (0.0, 1.0),
    };
    let mut find = |key: DerivedKey| {
        let found = bands
            .derived_planes()
            .into_iter()
            .find(|(known, _)| *known == key)
            .map(|(_, plane)| plane);
        asked.note(key, found.is_some());
        found
    };
    let plane = find(key(0))?;
    let reduced = reduction
        .map(reduction_milli)
        .filter(|milli| *milli > 0)
        .and_then(|milli| {
            reduced_plane(bands, key(milli), asked, |known| match known.kind {
                DerivedKind::StretchedStars { reduced_milli, .. } if reduced_milli > 0 => {
                    let mut same = known.clone();
                    same.kind = key(milli).kind;
                    (same == key(milli)).then_some(reduced_milli)
                }
                _ => None,
            })
        });
    Some(StarPlanes {
        plane,
        reduced,
        live: live.then(|| star_transfer(strength, preserve)),
    })
}

/// The three planes, red, green and blue, of the colors the Gaia catalog
/// gives the stars in `band`, at `amount` of a layer's Catalog color, when
/// the store has them ([`DerivedKind::StarTint`]). A layer of those stars
/// multiplied by them, each times [`crate::derived::star_tint_range`],
/// shows each star in its catalog color. `change` says whether a star
/// keeps its brightness.
///
/// The planes are worked out from the whole image, so one not done yet is
/// asked for in `asked`. Until it is done, the planes of the same stars at
/// the nearest other amount stand in, so moving the slider does not show
/// the stars without color. `None` at an amount of 0, and while no plane of
/// the stars is known.
pub(super) fn star_tint_planes(
    bands: &Bands,
    band: usize,
    amount: f32,
    change: crate::studio_model::StarCatalogChange,
    asked: &mut LayerPlanes,
) -> Option<[usize; 3]> {
    let most = crate::studio_model::STAR_CATALOG_COLOR_MOST;
    let milli = (amount.clamp(0.0, most) * 1000.0).round() as u32;
    if milli == 0 {
        return None;
    }
    let key = |channel: u8, amount_milli: u32| DerivedKey {
        kind: DerivedKind::StarTint {
            channel,
            amount_milli,
            change,
        },
        bands: vec![band],
        states: vec![BandState::default()],
        range: (0.0, 1.0),
    };
    let known = bands.derived_planes();
    let mut planes = [None; 3];
    for (channel, plane) in planes.iter_mut().enumerate() {
        let channel = channel as u8;
        let wanted = key(channel, milli);
        let exact = known
            .iter()
            .find(|(known, _)| *known == wanted)
            .map(|(_, plane)| *plane);
        asked.note(wanted, exact.is_some());
        *plane = exact.or_else(|| {
            known
                .iter()
                .filter_map(|(known, plane)| match known.kind {
                    DerivedKind::StarTint { amount_milli, .. }
                        if *known == key(channel, amount_milli) =>
                    {
                        Some((amount_milli.abs_diff(milli), *plane))
                    }
                    _ => None,
                })
                .min_by_key(|(apart, _)| *apart)
                .map(|(_, plane)| plane)
        });
    }
    let [Some(red), Some(green), Some(blue)] = planes else {
        return None;
    };
    Some([red, green, blue])
}

/// The Star stretch's curve at `amount`, with its highlights preserved by
/// `preserve`, as a transfer of the plane of stars before the curve: see
/// [`crate::derived::star_sdr_curve`].
pub(super) fn star_transfer(amount: f32, preserve: f64) -> Transfer {
    use seiza_compose::picture::TransferStage;
    let (curve, tail) = crate::derived::star_sdr_curve(f64::from(amount), preserve);
    Transfer::of([match tail {
        Some(tail) => TransferStage::TailedCurve { curve, tail },
        None => TransferStage::Curve(curve),
    }])
}

/// A star reduction in thousandths.
pub(super) fn reduction_milli(amount: f32) -> u32 {
    (amount.clamp(0.0, 1.0) * 1000.0).round() as u32
}

/// How much a band layer's stars are reduced, and the inputs reduced
/// together with them: the layer's own amount with its own input, or else
/// its group's with the stars of every layer in the group, so their colors
/// keep. Only stars a tool took out of an input are reduced.
pub(super) fn star_reduction(
    document: &Document,
    layer: &LayerRecord,
) -> Option<(f32, Vec<String>)> {
    let is_stars = |layer: &LayerRecord| match &layer.source {
        LayerSource::Band { band } if band.is_stars() => Some(band.clone()),
        _ => None,
    };
    let own = is_stars(layer)?;
    if layer.star_reduction > 0.0 {
        return Some((layer.star_reduction.min(1.0), vec![own]));
    }
    let group = document
        .layers()
        .iter()
        .find(|group| Some(group.id) == layer.group)?;
    if group.star_reduction <= 0.0 {
        return None;
    }
    let inputs = document
        .layers()
        .iter()
        .filter(|member| member.group == Some(group.id))
        .filter_map(is_stars)
        .collect();
    Some((group.star_reduction.min(1.0), inputs))
}

/// The planes worked out from the whole image that a scene's layers look
/// for as the scene is built: the stars of a layer stretched or reduced.
///
/// A plane a layer looks for is listed here whether or not the finished
/// scene draws that layer. A tool's result can take the place of the layer,
/// or of the whole stack, after the layer has looked for its planes. If
/// such a plane were asked for while it is missing and dropped as unread
/// once it is done, Studio would work it out again without end.
#[derive(Default)]
pub(super) struct LayerPlanes {
    /// The planes the canvas has.
    pub(super) found: Vec<DerivedKey>,
    /// The planes not done yet.
    pub(super) wanted: Vec<DerivedKey>,
}

impl LayerPlanes {
    /// Lists the plane `key` a layer looked for, as found or as wanted.
    pub(super) fn note(&mut self, key: DerivedKey, found: bool) {
        let list = if found {
            &mut self.found
        } else {
            &mut self.wanted
        };
        if !list.contains(&key) {
            list.push(key);
        }
    }
}
