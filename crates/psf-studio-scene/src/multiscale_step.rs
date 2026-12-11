//! The Multiscale HDR and HDR to SDR steps of a document: adjustment layers
//! that change the large-scale brightness of the picture and keep its fine
//! detail. Seiza's [`Multiscale`] does the work; this file reads and writes
//! the steps' settings.
//!
//! A step's settings are one number per control, keyed by the control's
//! name in Seiza: `amount`, `starts_at`, `scale`, `detail`,
//! `into_headroom`, `protect_below`. HDR to SDR has `starts_at`, `scale`
//! and `detail` alone. Multiscale HDR's `mode` is `hdr` for one that works
//! on bright areas and `dark` for one that works on dark structure.

use crate::studio_model::{MultiscaleOf, HDR_TO_SDR_KEYS};
use seiza_compose::multiscale::{Multiscale, MultiscaleMode, CONTROLS};
use seiza_compose::picture::FinishKind;

/// The names of the steps in a document.
pub const HDR: &str = crate::studio_model::step_operations::MULTISCALE_HDR;
pub const TO_SDR: &str = crate::studio_model::step_operations::HDR_TO_SDR;

/// The keys of the settings that are a brightness of the picture, which
/// the eyedropper sets. A step shows one of them.
pub const BRIGHTNESSES: [&str; 2] = ["starts_at", "protect_below"];

/// One control of a step: its key in the settings, its label, its range and
/// the value a new step has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub key: &'static str,
    pub label: &'static str,
    pub low: f32,
    pub high: f32,
    pub default: f32,
}

impl Control {
    /// Whether the control is a length in pixels.
    fn is_pixels(&self) -> bool {
        self.key == "scale"
    }

    /// The control's value in `settings`, held to its range.
    pub fn value(&self, settings: &serde_json::Value) -> f32 {
        settings
            .get(self.key)
            .and_then(serde_json::Value::as_f64)
            .map_or(self.default, |value| value as f32)
            .clamp(self.low, self.high)
    }

    /// The value at a slider's position, from 0 to 1: Scale to the pixel,
    /// any other control to the hundredth.
    pub fn at(&self, position: f32) -> f64 {
        let value = f64::from(self.low + (self.high - self.low) * position.clamp(0.0, 1.0));
        if self.is_pixels() {
            value.round()
        } else {
            (value * 100.0).round() / 100.0
        }
    }

    /// Where a slider stands for `value`, from 0 to 1.
    pub fn position(&self, value: f32) -> f32 {
        (value - self.low) / (self.high - self.low)
    }

    /// The control's label with `value`, as a slider shows it.
    pub fn labelled(&self, value: f32) -> String {
        if self.is_pixels() {
            format!("{} {value:.0} px", self.label)
        } else {
            format!("{} {value:.2}", self.label)
        }
    }
}

/// Whether a step of this name is a Multiscale HDR or an HDR to SDR step.
pub fn is_multiscale(operation: &str) -> bool {
    operation == HDR || operation == TO_SDR
}

/// The step Seiza starts a new step of this name with.
fn defaults(operation: &str) -> Option<Multiscale> {
    match operation {
        HDR => Some(Multiscale::hdr()),
        TO_SDR => Some(Multiscale::to_sdr()),
        _ => None,
    }
}

/// The controls of a step, in order: every slider of Multiscale HDR,
/// whatever it works on ([`shown`] gives those it shows); Starts at, Scale
/// and Detail for HDR to SDR. Empty for any other step.
pub fn controls(operation: &str) -> Vec<Control> {
    let Some(step) = defaults(operation) else {
        return Vec::new();
    };
    let values = [
        step.amount,
        step.starts_at,
        step.scale,
        step.detail,
        step.into_headroom,
        step.protect_below,
    ];
    CONTROLS
        .iter()
        .zip(values)
        .filter(|((key, ..), _)| step.mode == MultiscaleMode::Hdr || HDR_TO_SDR_KEYS.contains(key))
        .map(|((key, label, low, high), default)| Control {
            key,
            label,
            low: *low,
            high: *high,
            default,
        })
        .collect()
}

/// The controls a step with `settings` shows, each with its place among
/// [`controls`]: those it reads.
pub fn shown(operation: &str, settings: &serde_json::Value) -> Vec<(usize, Control)> {
    let of = MultiscaleOf::of(settings);
    controls(operation)
        .into_iter()
        .enumerate()
        .filter(|(_, control)| operation == TO_SDR || of.reads(control.key))
        .collect()
}

/// The control a step with `settings` shows that is a brightness of the
/// picture, and its place among [`controls`]: Starts at, or on dark
/// structure Protect below.
pub fn brightness(operation: &str, settings: &serde_json::Value) -> Option<(usize, Control)> {
    shown(operation, settings)
        .into_iter()
        .find(|(_, control)| BRIGHTNESSES.contains(&control.key))
}

/// The settings a new step starts with: every control at Seiza's value
/// for it.
pub fn new_settings(operation: &str) -> serde_json::Value {
    crate::studio_model::starting_settings(operation)
}

/// The step as Seiza applies it, or `None` when the step is neither. A
/// control the settings leave out, or do not give as a number, is at its
/// default. The picture gives the step its peak when it renders it.
pub fn from_settings(operation: &str, settings: &serde_json::Value) -> Option<Multiscale> {
    let mut step = defaults(operation)?;
    for control in controls(operation) {
        let value = control.value(settings);
        match control.key {
            "amount" => step.amount = value,
            "starts_at" => step.starts_at = value,
            "scale" => step.scale = value,
            "detail" => step.detail = value,
            "protect_below" => step.protect_below = value,
            _ => step.into_headroom = value,
        }
    }
    if operation == HDR && MultiscaleOf::of(settings) == MultiscaleOf::DarkStructure {
        step.mode = MultiscaleMode::Dark;
    }
    Some(step)
}

/// What the compositor draws for a step, or `None` when it is neither a
/// Multiscale HDR nor an HDR to SDR step.
pub fn finish_kind(operation: &str, settings: &serde_json::Value) -> Option<FinishKind> {
    from_settings(operation, settings).map(FinishKind::Multiscale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_new_step_has_seiza_s_defaults() {
        assert_eq!(
            finish_kind(HDR, &new_settings(HDR)),
            Some(FinishKind::Multiscale(Multiscale::hdr()))
        );
        assert_eq!(
            finish_kind(TO_SDR, &new_settings(TO_SDR)),
            Some(FinishKind::Multiscale(Multiscale::to_sdr()))
        );
        let keys = |operation: &str| -> Vec<&str> {
            controls(operation)
                .iter()
                .map(|control| control.key)
                .collect()
        };
        assert_eq!(
            keys(HDR),
            [
                "amount",
                "starts_at",
                "scale",
                "detail",
                "into_headroom",
                "protect_below"
            ]
        );
        assert_eq!(keys(TO_SDR), ["starts_at", "scale", "detail"]);
        // A new step holds one number for each control: the value the
        // control's slider shows for a step that leaves the control out,
        // which is the value that step is drawn with. Multiscale HDR also
        // holds what it works on.
        for operation in [HDR, TO_SDR] {
            let settings = new_settings(operation);
            let written = settings.as_object().unwrap();
            let extra = usize::from(operation == HDR);
            assert_eq!(written.len(), controls(operation).len() + extra);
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
        let picked = |operation: &str, settings: serde_json::Value| {
            brightness(operation, &settings).map(|(index, control)| (index, control.label))
        };
        assert_eq!(picked(HDR, json!({})), Some((1, "Starts at")));
        assert_eq!(
            picked(HDR, json!({ "mode": "dark" })),
            Some((5, "Protect below"))
        );
        assert_eq!(picked(TO_SDR, json!({})), Some((0, "Starts at")));
        assert_eq!(picked("Curves", json!({})), None);
        assert!(controls("Curves").is_empty());
        assert_eq!(finish_kind("Curves", &json!({})), None);
        // Settings that are not an object are a new step's.
        assert_eq!(
            finish_kind(TO_SDR, &serde_json::Value::Null),
            Some(FinishKind::Multiscale(Multiscale::to_sdr()))
        );
    }

    #[test]
    fn settings_are_read_by_name_and_held_to_their_ranges() {
        let step = from_settings(
            HDR,
            &json!({ "amount": 0.8, "starts_at": 4.0, "scale": 1.0, "detail": "more" }),
        )
        .unwrap();
        assert_eq!(step.mode, MultiscaleMode::Hdr);
        assert_eq!(step.amount, 0.8);
        assert_eq!(step.starts_at, seiza_compose::multiscale::MAX_START);
        assert_eq!(step.scale, seiza_compose::multiscale::MIN_SCALE);
        assert_eq!(step.detail, Multiscale::hdr().detail);
        // On dark structure the step is Seiza's dark one.
        let step = from_settings(
            HDR,
            &json!({ "mode": "dark", "amount": 0.8, "protect_below": 0.2 }),
        )
        .unwrap();
        assert_eq!(
            step,
            Multiscale {
                amount: 0.8,
                protect_below: 0.2,
                ..Multiscale::dark()
            }
        );
        // HDR to SDR reads no amount and no mode: it always brings the
        // range under white.
        let step = from_settings(
            TO_SDR,
            &json!({ "amount": 0.1, "into_headroom": 1.0, "mode": "dark" }),
        )
        .unwrap();
        assert_eq!(step, Multiscale::to_sdr());
    }

    #[test]
    fn a_slider_gives_whole_pixels_and_hundredths() {
        let all = controls(HDR);
        let (amount, scale) = (&all[0], &all[2]);
        assert_eq!(amount.at(0.333_3), 0.33);
        assert_eq!(amount.labelled(0.33), "Amount 0.33");
        assert_eq!(scale.at(0.0), 4.0);
        assert_eq!(scale.at(1.0), 256.0);
        assert_eq!(scale.at(0.5), 130.0);
        assert_eq!(scale.labelled(64.0), "Scale 64 px");
        assert!((scale.position(130.0) - 0.5).abs() < 1e-6);
    }
}
