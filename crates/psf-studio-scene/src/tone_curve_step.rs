//! The Tone curve step of a document: Lightroom's Tone Curve as an
//! adjustment layer, with its four regions and its point curve. Seiza's
//! [`ToneCurve`] does the work; this file reads and writes the step's
//! settings and holds what the inspector's curve editor does to them.
//!
//! The settings are the curve as Seiza serializes it: `shadows`, `darks`,
//! `lights` and `highlights`; `splits`, three numbers; `points`, a list of
//! `[input, value]`; and `channels`, `luminance` or `rgb`.
//!
//! The editor draws the curve over the brightness the step receives. The
//! regions apply before the point curve, so a control point is drawn where
//! the regions give its input ([`ToneCurve::place_of`]), and a place on the
//! graph becomes a point through the regions ([`ToneCurve::point_at`]).

use seiza_compose::curve::{ToneCurve, MAX_POINTS, REGION_CONTROLS, SPLIT_GAP, SPLIT_RANGE};

/// The name of the step in a document.
pub const OPERATION: &str = crate::studio_model::step_operations::TONE_CURVE;

/// The splits' labels, in order: where each region ends. The core crate
/// holds them for PSF Studio and for PSF Guard's web page.
pub use crate::studio_model::SPLIT_LABELS;

/// The least distance the editor keeps between two points' inputs, so a
/// point dragged against its neighbor stays a point of its own.
const APART: f32 = 0.01;

/// The step's curve, with a setting the settings leave out, or give as
/// something else than it is, at its default, and all of it held to what
/// the curve can draw.
pub fn from_settings(settings: &serde_json::Value) -> ToneCurve {
    // Seiza's curve, which each setting the step has is laid over.
    let mut curve = ToneCurve::default();
    let number = |key: &str, unset: f32| settings[key].as_f64().map_or(unset, |value| value as f32);
    curve.shadows = number("shadows", curve.shadows);
    curve.darks = number("darks", curve.darks);
    curve.lights = number("lights", curve.lights);
    curve.highlights = number("highlights", curve.highlights);
    for (at, split) in curve.splits.iter_mut().enumerate() {
        *split = settings["splits"][at]
            .as_f64()
            .map_or(*split, |value| value as f32);
    }
    if let Some(points) = settings["points"].as_array() {
        curve.points = points
            .iter()
            .filter_map(|point| Some([point[0].as_f64()? as f32, point[1].as_f64()? as f32]))
            .collect();
    }
    curve.channels = settings["channels"]
        .as_str()
        .and_then(|word| word.parse().ok())
        .unwrap_or_default();
    curve.held()
}

/// A curve as a step's settings.
pub fn to_settings(curve: &ToneCurve) -> serde_json::Value {
    let curve = curve.held();
    // To four decimals, so a number is saved as a person reads it.
    let number = |value: f32| (f64::from(value) * 10_000.0).round() / 10_000.0;
    serde_json::json!({
        "shadows": number(curve.shadows),
        "darks": number(curve.darks),
        "lights": number(curve.lights),
        "highlights": number(curve.highlights),
        "splits": curve.splits.map(number),
        "points": curve.points.iter().map(|point| point.map(number)).collect::<Vec<_>>(),
        "channels": curve.channels.to_string(),
    })
}

/// The curve's slider at `index`: the four regions, then the three splits.
/// Its label, its range and its value.
pub fn slider(curve: &ToneCurve, index: usize) -> Option<(&'static str, f32, f32, f32)> {
    let regions = [curve.shadows, curve.darks, curve.lights, curve.highlights];
    match index {
        0..4 => {
            let (_, label, low, high) = REGION_CONTROLS[index];
            Some((label, low, high, regions[index]))
        }
        4..7 => Some((
            SPLIT_LABELS[index - 4],
            SPLIT_RANGE.0,
            SPLIT_RANGE.1,
            curve.splits[index - 4],
        )),
        _ => None,
    }
}

/// The curve with the slider at `index` at `position`, from 0 to 1, to the
/// hundredth. A split stops [`SPLIT_GAP`] short of the splits beside it, so
/// moving one leaves the others where they are.
pub fn with_slider(curve: &ToneCurve, index: usize, position: f32) -> ToneCurve {
    let mut changed = curve.clone();
    let Some((_, low, high, _)) = slider(curve, index) else {
        return changed;
    };
    let value = ((low + (high - low) * position.clamp(0.0, 1.0)) * 100.0).round() / 100.0;
    match index {
        0 => changed.shadows = value,
        1 => changed.darks = value,
        2 => changed.lights = value,
        3 => changed.highlights = value,
        _ => {
            let at = index - 4;
            let least = if at == 0 {
                SPLIT_RANGE.0
            } else {
                curve.splits[at - 1] + SPLIT_GAP
            };
            let most = if at == 2 {
                SPLIT_RANGE.1
            } else {
                curve.splits[at + 1] - SPLIT_GAP
            };
            changed.splits[at] = value.clamp(least, most.max(least));
        }
    }
    changed.held()
}

/// Where each control point is on the curve's graph: the brightness the
/// step receives there, and the value the curve gives it.
pub fn places(curve: &ToneCurve) -> Vec<[f32; 2]> {
    curve
        .points
        .iter()
        .map(|point| curve.place_of(*point))
        .collect()
}

/// The control point nearest the place `at` on the graph, within `reach`
/// of it on both axes.
pub fn point_near(curve: &ToneCurve, at: [f32; 2], reach: f32) -> Option<usize> {
    places(curve)
        .iter()
        .enumerate()
        .map(|(index, place)| {
            let (across, up) = ((place[0] - at[0]).abs(), (place[1] - at[1]).abs());
            (index, across.max(up))
        })
        .filter(|(_, distance)| *distance <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// The curve with a control point added on it at the brightness `input`,
/// and the point's place in the list: the curve stays as it is until the
/// point is moved. `None` when the curve has its [`MAX_POINTS`], or has a
/// point at that brightness already.
pub fn with_point_on_curve(curve: &ToneCurve, input: f32) -> Option<(ToneCurve, usize)> {
    if curve.points.len() >= MAX_POINTS || !input.is_finite() {
        return None;
    }
    let point = tidy(curve.point_at(input));
    if curve
        .points
        .iter()
        .any(|other| (other[0] - point[0]).abs() < APART)
    {
        return None;
    }
    let index = curve
        .points
        .iter()
        .position(|other| other[0] > point[0])
        .unwrap_or(curve.points.len());
    let mut changed = curve.clone();
    changed.points.insert(index, point);
    Some((changed, index))
}

/// The curve with control point `index` moved to the place `at` on the
/// graph. The point stays between the points beside it, on both axes, so
/// the points keep their order and the curve keeps rising.
pub fn with_point_moved(curve: &ToneCurve, index: usize, at: [f32; 2]) -> ToneCurve {
    let mut changed = curve.clone();
    if index >= changed.points.len() {
        return changed;
    }
    let before = index.checked_sub(1).map(|at| curve.points[at]);
    let after = curve.points.get(index + 1).copied();
    let input = curve.regions(at[0].clamp(0.0, 1.0));
    let least = before.map_or(0.0, |point| point[0] + APART);
    let most = after.map_or(1.0, |point| point[0] - APART);
    let low = before.map_or(0.0, |point| point[1]);
    let high = after.map_or(1.0, |point| point[1]);
    changed.points[index] = tidy([
        input.clamp(least, most.max(least)),
        at[1].clamp(low, high.max(low)),
    ]);
    changed
}

/// The curve without control point `index`.
pub fn without_point(curve: &ToneCurve, index: usize) -> ToneCurve {
    let mut changed = curve.clone();
    if index < changed.points.len() {
        changed.points.remove(index);
    }
    changed
}

/// A point to four decimals, as the settings keep it.
fn tidy(point: [f32; 2]) -> [f32; 2] {
    point.map(|value| (value * 10_000.0).round() / 10_000.0)
}

/// The histogram of the brightness the step receives, from the histogram
/// of its result: each of the result's `bins`, across 0 to 1, taken back
/// through the curve at the layer's `opacity`. It is exact for the channel
/// the curve maps (the luminance, or each of red, green and blue) while no
/// mask limits the layer, and close otherwise. A flat part of the curve
/// puts every brightness it covers in one bin of the result; they are
/// shared evenly here.
pub fn received_histogram(bins: &[u32], curve: &ToneCurve, opacity: f32) -> Vec<f32> {
    let count = bins.len();
    if count == 0 {
        return Vec::new();
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let result = |x: f32| (x + (curve.map(x) - x) * opacity).clamp(0.0, 1.0);
    let edges: Vec<f32> = (0..=count)
        .map(|edge| result(edge as f32 / count as f32) * count as f32)
        .collect();
    (0..count)
        .map(|bin| {
            let (low, high) = (edges[bin], edges[bin + 1].max(edges[bin]));
            if high - low < 1.0e-6 {
                // No width in the result: this brightness's share of the
                // bin it lands in is not known. Read that bin's density.
                let at = (low as usize).min(count - 1);
                return bins[at] as f32 / count as f32;
            }
            let (first, last) = (low.floor() as usize, (high.ceil() as usize).min(count));
            (first..last)
                .map(|at| {
                    let overlap = (high.min(at as f32 + 1.0) - low.max(at as f32)).max(0.0);
                    bins[at.min(count - 1)] as f32 * overlap
                })
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza_compose::curve::CurveChannels;
    use serde_json::json;

    #[test]
    fn a_new_step_leaves_the_picture_as_it_is() {
        let curve = from_settings(&crate::studio_model::starting_settings(OPERATION));
        assert_eq!(curve, ToneCurve::default());
        assert!(curve.is_identity());
        assert_eq!(
            from_settings(&serde_json::Value::Null),
            ToneCurve::default()
        );
        assert_eq!(
            crate::studio_model::starting_settings(OPERATION),
            json!({
                "shadows": 0.0, "darks": 0.0, "lights": 0.0, "highlights": 0.0,
                "splits": [0.25, 0.5, 0.75], "points": [], "channels": "luminance",
            })
        );
    }

    #[test]
    fn settings_are_read_one_by_one_and_held() {
        let curve = from_settings(&json!({
            "shadows": 0.4,
            "darks": "more",
            "highlights": -7.0,
            "splits": [0.1, "x", 0.6],
            "points": [[0.8, 0.9], [0.2, 0.3], ["a", 1.0], [0.5]],
            "channels": "rgb",
        }));
        assert_eq!(
            (curve.shadows, curve.darks, curve.highlights),
            (0.4, 0.0, -1.0)
        );
        assert_eq!(curve.splits, [0.1, 0.5, 0.6]);
        assert_eq!(curve.points, vec![[0.2, 0.3], [0.8, 0.9]]);
        assert_eq!(curve.channels, CurveChannels::Rgb);
        assert_eq!(from_settings(&to_settings(&curve)), curve);
        let other = from_settings(&json!({ "channels": "hue" }));
        assert_eq!(other.channels, CurveChannels::Luminance);
    }

    #[test]
    fn a_slider_sets_a_region_or_a_split_between_its_neighbors() {
        let curve = ToneCurve::default();
        assert_eq!(slider(&curve, 0), Some(("Shadows", -1.0, 1.0, 0.0)));
        assert_eq!(slider(&curve, 5), Some(("Darks end", 0.05, 0.95, 0.5)));
        assert_eq!(slider(&curve, 7), None);
        assert_eq!(with_slider(&curve, 2, 0.75).lights, 0.5);
        assert_eq!(with_slider(&curve, 3, 0.333).highlights, -0.33);
        // The middle split stops short of the other two, which stay.
        let high = with_slider(&curve, 5, 1.0);
        assert!((high.splits[1] - 0.70).abs() < 1e-6);
        assert_eq!((high.splits[0], high.splits[2]), (0.25, 0.75));
        let low = with_slider(&curve, 5, 0.0);
        assert!((low.splits[1] - 0.30).abs() < 1e-6);
        assert!((with_slider(&curve, 4, 0.0).splits[0] - 0.05).abs() < 1e-6);
    }

    #[test]
    fn points_are_added_on_the_curve_moved_between_their_neighbors_and_removed() {
        let curve = ToneCurve {
            shadows: 1.0,
            lights: -0.5,
            ..ToneCurve::default()
        };
        // A point added on the curve leaves it as it is.
        let (one, index) = with_point_on_curve(&curve, 0.4).unwrap();
        assert_eq!((index, one.points.len()), (0, 1));
        for step in 0..=50 {
            let x = step as f32 / 50.0;
            assert!((one.map(x) - curve.map(x)).abs() < 2e-3, "{x}");
        }
        let place = places(&one)[0];
        assert!((place[0] - 0.4).abs() < 1e-3 && (place[1] - curve.map(0.4)).abs() < 1e-3);
        // A second one, darker, goes before it; a third at the same
        // brightness is refused.
        let (two, index) = with_point_on_curve(&one, 0.1).unwrap();
        assert_eq!(index, 0);
        assert!(with_point_on_curve(&two, 0.4).is_none());
        // A click near a point finds it; one far from both finds none.
        assert_eq!(point_near(&two, [0.41, place[1] + 0.02], 0.04), Some(1));
        assert_eq!(point_near(&two, [0.7, 0.2], 0.04), None);
        // Moved: the curve passes through the place it was moved to.
        let moved = with_point_moved(&two, 1, [0.6, 0.8]);
        assert!((moved.map(0.6) - 0.8).abs() < 2e-3);
        // Dragged past its neighbor, on either axis, it stops beside it.
        let stopped = with_point_moved(&two, 1, [0.0, 0.0]);
        assert_eq!(stopped.points.len(), 2);
        assert!(stopped.points[1][0] >= stopped.points[0][0] + APART - 1e-6);
        assert!(stopped.points[1][1] >= stopped.points[0][1]);
        assert_eq!(stopped.held().points, stopped.points);
        // Removed.
        assert_eq!(without_point(&two, 0).points, vec![two.points[1]]);
        // No more than the curve keeps.
        let mut full = ToneCurve::default();
        for at in 0..MAX_POINTS {
            full = with_point_on_curve(&full, 0.03 + at as f32 * 0.06)
                .unwrap()
                .0;
        }
        assert!(with_point_on_curve(&full, 0.995).is_none());
    }

    #[test]
    fn the_received_histogram_takes_the_result_back_through_the_curve() {
        // A flat histogram of what the step receives, through a curve.
        let curve = ToneCurve {
            points: vec![[0.25, 0.5], [0.75, 0.8]],
            ..ToneCurve::default()
        };
        let count = 64;
        let mut result = vec![0_u32; count];
        let samples = 64_000;
        for sample in 0..samples {
            let x = (sample as f32 + 0.5) / samples as f32;
            let bin = ((curve.map(x) * count as f32) as usize).min(count - 1);
            result[bin] += 1;
        }
        let received = received_histogram(&result, &curve, 1.0);
        let even = (samples / count) as f32;
        for (bin, value) in received.iter().enumerate() {
            assert!(
                (value - even).abs() < even * 0.05,
                "bin {bin} holds {value}"
            );
        }
        // With the identity, or at no opacity, the result is what it was.
        let same = received_histogram(&result, &ToneCurve::default(), 1.0);
        assert!(same
            .iter()
            .zip(&result)
            .all(|(a, b)| (a - *b as f32).abs() < 1e-3));
        let none = received_histogram(&result, &curve, 0.0);
        assert!(none
            .iter()
            .zip(&result)
            .all(|(a, b)| (a - *b as f32).abs() < 1e-3));
        assert!(received_histogram(&[], &curve, 1.0).is_empty());
    }
}
