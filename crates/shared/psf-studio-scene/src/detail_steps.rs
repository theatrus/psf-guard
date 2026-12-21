//! The White balance, Unsharp mask, Glow, Color noise reduction, Local
//! histogram equalization and Compress highlights steps of a document:
//! adjustment layers Seiza draws. Seiza's [`WhiteBalance`],
//! [`UnsharpMask`], [`Glow`], [`ColorNoise`], [`LocalEqualization`] and
//! [`RollOff`] do the work; this file reads and writes the steps'
//! settings.
//!
//! A step's settings are one number per control, keyed by the control's
//! name in Seiza: `temperature` and `tint` for White balance; `amount`,
//! `radius`, `threshold` and `masking` for Unsharp mask; `amount`,
//! `radius` and `black_point` for Glow; `amount`, `radius` and
//! `protect_above` for Color noise reduction; `amount`, `limit` and
//! `radius` for Local histogram equalization; `ceiling` and `knee` for
//! Compress highlights.

use seiza_compose::color_noise::{self, ColorNoise};
use seiza_compose::equalize::{self, LocalEqualization};
use seiza_compose::glow::{self, Glow};
use seiza_compose::picture::FinishKind;
use seiza_compose::roll_off::RollOff;
use seiza_compose::sharpen::{self, UnsharpMask};
use seiza_compose::white_balance::{self, WhiteBalance};

/// The names of the steps in a document.
pub const WHITE_BALANCE: &str = crate::studio_model::step_operations::WHITE_BALANCE;
pub const UNSHARP_MASK: &str = crate::studio_model::step_operations::UNSHARP_MASK;
pub const GLOW: &str = crate::studio_model::step_operations::GLOW;
pub const COLOR_NOISE: &str = crate::studio_model::step_operations::COLOR_NOISE;
pub const LOCAL_EQUALIZATION: &str = crate::studio_model::step_operations::LOCAL_EQUALIZATION;
pub const COMPRESS_HIGHLIGHTS: &str = crate::studio_model::step_operations::COMPRESS_HIGHLIGHTS;

/// One control of a step: its key in the settings, its label, its range,
/// the value a new step has, and the least change a slider makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub key: &'static str,
    pub label: &'static str,
    pub low: f32,
    pub high: f32,
    pub default: f32,
    pub step: f32,
}

impl Control {
    /// Whether the control is a length in pixels.
    fn is_pixels(&self) -> bool {
        self.key == "radius"
    }

    /// How many decimals the control's step has.
    fn decimals(&self) -> usize {
        (-self.step.log10()).round().max(0.0) as usize
    }

    /// The control's value in `settings`, held to its range.
    pub fn value(&self, settings: &serde_json::Value) -> f32 {
        settings
            .get(self.key)
            .and_then(serde_json::Value::as_f64)
            .map_or(self.default, |value| value as f32)
            .clamp(self.low, self.high)
    }

    /// The value at a slider's position, from 0 to 1, rounded to the
    /// control's step.
    pub fn at(&self, position: f32) -> f64 {
        let value = f64::from(self.low + (self.high - self.low) * position.clamp(0.0, 1.0));
        let step = f64::from(self.step);
        let rounded = (value / step).round() * step;
        // Rounding to a step leaves a tail such as 0.30000000000000004.
        format!("{rounded:.*}", self.decimals())
            .parse()
            .unwrap_or(rounded)
    }

    /// Where a slider stands for `value`, from 0 to 1.
    pub fn position(&self, value: f32) -> f32 {
        (value - self.low) / (self.high - self.low)
    }

    /// The control's label with `value`, as a slider shows it.
    pub fn labelled(&self, value: f32) -> String {
        let decimals = self.decimals();
        if self.is_pixels() {
            format!("{} {value:.decimals$} px", self.label)
        } else if self.low < 0.0 {
            format!("{} {value:+.decimals$}", self.label)
        } else {
            format!("{} {value:.decimals$}", self.label)
        }
    }
}

/// The steps this file reads.
const DETAIL_STEPS: [&str; 6] = [
    WHITE_BALANCE,
    UNSHARP_MASK,
    GLOW,
    COLOR_NOISE,
    LOCAL_EQUALIZATION,
    COMPRESS_HIGHLIGHTS,
];

/// Whether a step of this name is one this file reads.
pub fn is_detail_step(operation: &str) -> bool {
    DETAIL_STEPS.contains(&operation)
}

fn listed<const N: usize>(
    controls: &[(&'static str, &'static str, f32, f32); N],
    defaults: &[f32; N],
    steps: &[f32; N],
) -> Vec<Control> {
    (0..N)
        .map(|at| {
            let (key, label, low, high) = controls[at];
            Control {
                key,
                label,
                low,
                high,
                default: defaults[at],
                step: steps[at],
            }
        })
        .collect()
}

/// The controls of a step, in the order the inspector shows them. Empty
/// for any other step.
pub fn controls(operation: &str) -> Vec<Control> {
    match operation {
        WHITE_BALANCE => listed(
            &white_balance::CONTROLS,
            &white_balance::CONTROL_DEFAULTS,
            &white_balance::CONTROL_STEPS,
        ),
        UNSHARP_MASK => listed(
            &sharpen::CONTROLS,
            &sharpen::CONTROL_DEFAULTS,
            &sharpen::CONTROL_STEPS,
        ),
        GLOW => listed(
            &glow::CONTROLS,
            &glow::CONTROL_DEFAULTS,
            &glow::CONTROL_STEPS,
        ),
        COLOR_NOISE => listed(
            &color_noise::CONTROLS,
            &color_noise::CONTROL_DEFAULTS,
            &color_noise::CONTROL_STEPS,
        ),
        LOCAL_EQUALIZATION => listed(
            &equalize::CONTROLS,
            &equalize::CONTROL_DEFAULTS,
            &equalize::CONTROL_STEPS,
        ),
        COMPRESS_HIGHLIGHTS => listed(
            &crate::studio_model::compress_controls(),
            &crate::studio_model::COMPRESS_DEFAULTS,
            &crate::studio_model::COMPRESS_STEPS,
        ),
        _ => Vec::new(),
    }
}

/// The settings a new step starts with: every control at Seiza's value
/// for it.
pub fn new_settings(operation: &str) -> serde_json::Value {
    crate::studio_model::starting_settings(operation)
}

/// What the compositor draws for a step, or `None` when it is none of
/// this file's steps. A control the settings leave
/// out, or do not give as a number, is at its default.
pub fn finish_kind(operation: &str, settings: &serde_json::Value) -> Option<FinishKind> {
    let value = |key: &str| {
        controls(operation)
            .iter()
            .find(|control| control.key == key)
            .map_or(0.0, |control| control.value(settings))
    };
    match operation {
        WHITE_BALANCE => Some(FinishKind::WhiteBalance(WhiteBalance {
            temperature: value("temperature"),
            tint: value("tint"),
        })),
        UNSHARP_MASK => Some(FinishKind::Unsharp(UnsharpMask {
            amount: value("amount"),
            radius: value("radius"),
            threshold: value("threshold"),
            masking: value("masking"),
        })),
        GLOW => Some(FinishKind::Glow(Glow {
            amount: value("amount"),
            radius: value("radius"),
            black_point: value("black_point"),
        })),
        COLOR_NOISE => Some(FinishKind::ColorNoise(ColorNoise {
            amount: value("amount"),
            radius: value("radius"),
            protect_above: value("protect_above"),
        })),
        LOCAL_EQUALIZATION => Some(FinishKind::LocalEqualization(LocalEqualization {
            amount: value("amount"),
            limit: value("limit"),
            radius: value("radius"),
        })),
        // The range above the knee comes under the level chosen, whatever
        // the picture's peak, which Seiza sets.
        COMPRESS_HIGHLIGHTS => Some(FinishKind::RollOff(RollOff {
            knee: value("knee"),
            peak: 1.0,
            ceiling: Some(value("ceiling")),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_new_step_has_seiza_s_defaults_and_changes_nothing() {
        assert_eq!(
            finish_kind(WHITE_BALANCE, &new_settings(WHITE_BALANCE)),
            Some(FinishKind::WhiteBalance(WhiteBalance::default()))
        );
        assert_eq!(
            finish_kind(UNSHARP_MASK, &new_settings(UNSHARP_MASK)),
            Some(FinishKind::Unsharp(UnsharpMask::default()))
        );
        assert_eq!(
            finish_kind(GLOW, &new_settings(GLOW)),
            Some(FinishKind::Glow(Glow::default()))
        );
        // A new Compress highlights step brings the picture under SDR
        // white from four fifths of it, and its level is a setting.
        let compress = finish_kind(COMPRESS_HIGHLIGHTS, &json!({ "ceiling": 2.5, "knee": 0.5 }));
        let Some(FinishKind::RollOff(step)) = compress else {
            panic!("{compress:?}");
        };
        assert_eq!(step.packed(), [1.25, 2.5]);
        assert_eq!(
            finish_kind(COMPRESS_HIGHLIGHTS, &new_settings(COMPRESS_HIGHLIGHTS)),
            Some(FinishKind::RollOff(RollOff {
                knee: 0.8,
                peak: 1.0,
                ceiling: Some(1.0),
            }))
        );
        for operation in DETAIL_STEPS {
            let settings = new_settings(operation);
            assert_eq!(
                settings.as_object().unwrap().len(),
                controls(operation).len()
            );
            for control in controls(operation) {
                assert_eq!(control.value(&settings), control.default);
                assert_eq!(control.value(&json!({})), control.default);
                assert_eq!(
                    crate::studio_model::step_setting(operation, &json!({}), control.key)
                        .map(|value| value as f32),
                    Some(control.default),
                    "{}",
                    control.key
                );
            }
        }
        assert!(controls("Curves").is_empty());
        assert_eq!(finish_kind("Curves", &json!({})), None);
    }

    #[test]
    fn settings_are_read_by_name_and_held_to_their_ranges() {
        assert_eq!(
            finish_kind(WHITE_BALANCE, &json!({ "temperature": 0.4, "tint": -3.0 })),
            Some(FinishKind::WhiteBalance(WhiteBalance {
                temperature: 0.4,
                tint: -1.0,
            }))
        );
        assert_eq!(
            finish_kind(
                UNSHARP_MASK,
                &json!({ "amount": 1.5, "radius": 100.0, "masking": "x" })
            ),
            Some(FinishKind::Unsharp(UnsharpMask {
                amount: 1.5,
                radius: sharpen::MAX_RADIUS,
                ..UnsharpMask::default()
            }))
        );
    }

    #[test]
    fn a_glow_reads_its_three_settings_and_shows_its_radius_in_pixels() {
        assert_eq!(
            finish_kind(
                GLOW,
                &json!({ "amount": 0.4, "radius": 500.0, "black_point": 0.3 })
            ),
            Some(FinishKind::Glow(Glow {
                amount: 0.4,
                radius: glow::MAX_RADIUS,
                black_point: 0.3,
            }))
        );
        let labels: Vec<&str> = controls(GLOW).iter().map(|control| control.label).collect();
        assert_eq!(labels, ["Amount", "Radius", "Black point"]);
        assert_eq!(controls(GLOW)[1].labelled(20.0), "Radius 20 px");
        assert!(is_detail_step(GLOW));
    }

    #[test]
    fn a_slider_rounds_to_the_control_s_step() {
        let unsharp = controls(UNSHARP_MASK);
        let (radius, threshold) = (&unsharp[1], &unsharp[2]);
        assert_eq!(radius.at(0.0), 0.5);
        assert_eq!(radius.at(0.123), 1.4);
        assert_eq!(radius.labelled(1.4), "Radius 1.4 px");
        assert_eq!(threshold.at(0.5), 0.1);
        assert_eq!(threshold.labelled(0.012), "Threshold 0.012");
        let temperature = controls(WHITE_BALANCE)[0];
        assert_eq!(temperature.at(0.75), 0.5);
        assert_eq!(temperature.labelled(0.5), "Temperature +0.50");
        assert_eq!(temperature.labelled(-0.25), "Temperature -0.25");
        assert!((temperature.position(0.5) - 0.75).abs() < 1e-6);
    }
}
