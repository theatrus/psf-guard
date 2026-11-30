//! The Color mixer and Color grading steps of a document: Lightroom's color
//! panels as adjustment layers. Seiza's [`ColorMixer`] and [`ColorGrading`]
//! do the work; this file reads and writes the steps' settings.
//!
//! A step's settings are one number per control, keyed by the control's
//! group and name: `green_hue`, `shadows_saturation`, `blending`.

use seiza_compose::grade::{
    ColorGrading, ColorMixer, Grade, HueAdjust, HueRange, BALANCE, BLENDING, GRADE_CONTROLS,
    MIXER_CONTROLS,
};
use seiza_compose::picture::FinishKind;

/// The names of the steps in a document.
pub const MIXER: &str = crate::studio_model::step_operations::COLOR_MIXER;
pub const GRADING: &str = crate::studio_model::step_operations::COLOR_GRADING;

/// A group of three controls: the start of its keys in the settings, its
/// label, and the key of its section in the inspector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    pub key: &'static str,
    pub label: &'static str,
    pub section: &'static str,
}

/// The color mixer's groups, one per range of hue, in the order of
/// [`HueRange::ALL`]. Their keys and labels are the core crate's.
pub const MIXER_GROUPS: [Group; 8] = [
    group(0, false, "mixer-red"),
    group(1, false, "mixer-orange"),
    group(2, false, "mixer-yellow"),
    group(3, false, "mixer-green"),
    group(4, false, "mixer-aqua"),
    group(5, false, "mixer-blue"),
    group(6, false, "mixer-purple"),
    group(7, false, "mixer-magenta"),
];

/// The color grading's groups: the three tonal ranges, then every pixel.
/// Their keys and labels are the core crate's.
pub const GRADING_GROUPS: [Group; 4] = [
    group(0, true, "grading-shadows"),
    group(1, true, "grading-midtones"),
    group(2, true, "grading-highlights"),
    group(3, true, "grading-global"),
];

/// Group `at` of the color grading, or of the color mixer, as the core
/// crate lists it, with the key of its section in the inspector.
const fn group(at: usize, grading: bool, section: &'static str) -> Group {
    let (key, label) = if grading {
        crate::studio_model::GRADING_GROUPS[at]
    } else {
        crate::studio_model::MIXER_GROUPS[at]
    };
    Group {
        key,
        label,
        section,
    }
}

/// One control of a step: its key in the settings, its label, its range and
/// the value it has when the settings leave it out.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub key: String,
    pub label: &'static str,
    pub low: f32,
    pub high: f32,
    pub default: f32,
}

impl Control {
    /// A control of a step. Its default is its value in `starting`, the
    /// settings a new step starts with: the value the step is drawn with
    /// when its settings leave the control out, which is Seiza's.
    fn of(
        starting: &serde_json::Value,
        group: Option<&Group>,
        control: (&str, &'static str, f32, f32),
    ) -> Self {
        let (key, label, low, high) = control;
        let key = match group {
            Some(group) => format!("{}_{key}", group.key),
            None => key.to_string(),
        };
        let default = starting[key.as_str()]
            .as_f64()
            .map_or(low, |value| value as f32);
        Self {
            key,
            label,
            low,
            high,
            default,
        }
    }

    /// Whether the control is a hue in degrees around the color wheel.
    pub fn is_hue(&self) -> bool {
        self.high > 2.0
    }

    /// The control's value in `settings`, held to its range.
    pub fn value(&self, settings: &serde_json::Value) -> f32 {
        settings
            .get(&self.key)
            .and_then(serde_json::Value::as_f64)
            .map_or(self.default, |value| value as f32)
            .clamp(self.low, self.high)
    }

    /// The value at a slider's position, from 0 to 1: a hue to the degree,
    /// any other control to the hundredth.
    pub fn at(&self, position: f32) -> f64 {
        let value = f64::from(self.low + (self.high - self.low) * position.clamp(0.0, 1.0));
        if self.is_hue() {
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
        if self.is_hue() {
            format!("{} {value:.0}°", self.label)
        } else if self.low < 0.0 {
            format!("{} {value:+.2}", self.label)
        } else {
            format!("{} {value:.2}", self.label)
        }
    }
}

/// The controls of a Color mixer or Color grading step, in the order the
/// inspector shows them: each group's three, then, for a grading, Blending
/// and Balance. Empty for any other step.
pub fn controls(operation: &str) -> Vec<Control> {
    let starting = &new_settings(operation);
    match operation {
        MIXER => MIXER_GROUPS
            .iter()
            .flat_map(|group| {
                MIXER_CONTROLS.map(|control| Control::of(starting, Some(group), control))
            })
            .collect(),
        GRADING => GRADING_GROUPS
            .iter()
            .flat_map(|group| {
                GRADE_CONTROLS.map(|control| Control::of(starting, Some(group), control))
            })
            .chain([
                Control::of(starting, None, BLENDING),
                Control::of(starting, None, BALANCE),
            ])
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a step of this name is a Color mixer or a Color grading.
pub fn is_color_step(operation: &str) -> bool {
    operation == MIXER || operation == GRADING
}

/// The settings a new step starts with: every control at Seiza's value
/// for it, which leaves the picture as it is.
pub fn new_settings(operation: &str) -> serde_json::Value {
    crate::studio_model::starting_settings(operation)
}

/// What the compositor draws for a step, or `None` when it is neither a
/// Color mixer nor a Color grading. A control the settings leave out, or do
/// not give as a number, is at its default.
pub fn finish_kind(operation: &str, settings: &serde_json::Value) -> Option<FinishKind> {
    let values: Vec<f32> = controls(operation)
        .iter()
        .map(|control| control.value(settings))
        .collect();
    match operation {
        MIXER => {
            let mut mixer = ColorMixer::default();
            for (range, values) in HueRange::ALL.into_iter().zip(values.as_chunks::<3>().0) {
                *mixer.range_mut(range) = HueAdjust {
                    hue: values[0],
                    saturation: values[1],
                    luminance: values[2],
                };
            }
            Some(FinishKind::ColorMixer(mixer))
        }
        GRADING => {
            let grade = |group: usize| Grade {
                hue: values[group * 3],
                saturation: values[group * 3 + 1],
                luminance: values[group * 3 + 2],
            };
            Some(FinishKind::ColorGrading(ColorGrading {
                shadows: grade(0),
                midtones: grade(1),
                highlights: grade(2),
                global: grade(3),
                blending: values[12],
                balance: values[13],
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_new_step_leaves_the_picture_as_it_is() {
        assert_eq!(
            finish_kind(MIXER, &new_settings(MIXER)),
            Some(FinishKind::ColorMixer(ColorMixer::default()))
        );
        assert_eq!(
            finish_kind(GRADING, &new_settings(GRADING)),
            Some(FinishKind::ColorGrading(ColorGrading::default()))
        );
        assert_eq!(controls(MIXER).len(), 24);
        assert_eq!(controls(GRADING).len(), 14);
        // A new step holds one number for each control, and nothing else.
        for operation in [MIXER, GRADING] {
            let settings = new_settings(operation);
            let written = settings.as_object().unwrap();
            assert_eq!(written.len(), controls(operation).len());
            for control in controls(operation) {
                assert_eq!(
                    written[&control.key].as_f64(),
                    Some(f64::from(control.default)),
                    "{}",
                    control.key
                );
            }
        }
        assert_eq!(
            controls(GRADING)[12].default,
            ColorGrading::DEFAULT_BLENDING
        );
        assert!(controls("Curves").is_empty());
        assert_eq!(finish_kind("Curves", &json!({})), None);
        // Settings that are not an object are a new step's.
        assert_eq!(
            finish_kind(GRADING, &serde_json::Value::Null),
            Some(FinishKind::ColorGrading(ColorGrading::default()))
        );
    }

    #[test]
    fn settings_are_read_by_group_and_name_and_held_to_their_ranges() {
        let Some(FinishKind::ColorMixer(mixer)) = finish_kind(
            MIXER,
            &json!({ "green_hue": -0.5, "blue_saturation": 9.0, "red_luminance": "more" }),
        ) else {
            panic!("not a mixer");
        };
        assert_eq!(mixer.green.hue, -0.5);
        assert_eq!(mixer.blue.saturation, 1.0);
        assert_eq!(mixer.red, HueAdjust::default());
        let Some(FinishKind::ColorGrading(grading)) = finish_kind(
            GRADING,
            &json!({
                "shadows_hue": 220.0,
                "shadows_saturation": 0.4,
                "global_luminance": -0.25,
                "balance": 0.3,
            }),
        ) else {
            panic!("not a grading");
        };
        assert_eq!(
            (grading.shadows.hue, grading.shadows.saturation),
            (220.0, 0.4)
        );
        assert_eq!(grading.global.luminance, -0.25);
        assert_eq!((grading.blending, grading.balance), (0.5, 0.3));
    }

    #[test]
    fn a_slider_gives_whole_degrees_and_hundredths() {
        let all = controls(GRADING);
        let (hue, saturation, blending) = (&all[0], &all[1], &all[12]);
        assert_eq!(hue.key, "shadows_hue");
        assert_eq!(hue.at(0.5), 180.0);
        assert_eq!(hue.at(0.123_4), 44.0);
        assert_eq!(hue.labelled(44.0), "Hue 44°");
        assert_eq!(saturation.at(0.333_3), 0.33);
        assert_eq!(saturation.labelled(0.33), "Saturation 0.33");
        assert_eq!(blending.key, "blending");
        assert_eq!(blending.position(0.5), 0.5);
        let luminance = &controls(MIXER)[2];
        assert_eq!(luminance.key, "red_luminance");
        assert_eq!(luminance.at(0.75), 0.5);
        assert_eq!(luminance.labelled(0.5), "Luminance +0.50");
    }
}
