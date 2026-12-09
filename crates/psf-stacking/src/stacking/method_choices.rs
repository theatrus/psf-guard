//! The stacking method's choices as PSF Guard's Stacking settings and PSF
//! Studio show them: presets, then a group for each setting
//! ([`crate::choices`]).

use super::method::{
    DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES, MAX_REFERENCE_ROTATION_MARGIN_DEGREES,
};
use super::{StackFinalPass, StackMethod};
use crate::choices::{
    json, with_recommended, ChoiceGroup, ChoiceOption, Condition, Control, Preset, Setting,
};
use serde::{Deserialize, Serialize};

/// The presets and the groups of the stacking method.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodChoices {
    pub presets: Vec<Preset>,
    pub groups: Vec<ChoiceGroup>,
}

/// The paths every preset keeps: whether frames are drizzled depends on the
/// frames, not on how carefully they are stacked.
const KEPT_BY_PRESETS: [&str; 2] = ["bayer_drizzle", "drizzle"];

fn set(path: &str, value: impl Serialize) -> Setting {
    Setting::new(path, value)
}

fn option(label: &str, help: impl Into<String>, sets: Vec<Setting>) -> ChoiceOption {
    ChoiceOption {
        label: label.to_string(),
        help: help.into(),
        sets,
        recommended: false,
    }
}

fn group(key: &str, legend: &str, help: Option<String>, options: Vec<ChoiceOption>) -> ChoiceGroup {
    ChoiceGroup {
        key: key.to_string(),
        legend: legend.to_string(),
        help,
        applies_when: None,
        needs_grades: false,
        control: Control::Options {
            options: with_recommended(&json(&StackMethod::default()), options),
        },
    }
}

/// The method with the final pass but no drizzle: what Draft clears.
fn draft() -> StackMethod {
    StackMethod {
        final_pass: StackFinalPass::Draft,
        ..StackMethod::default()
    }
}

impl MethodChoices {
    pub fn new() -> Self {
        let presets = vec![
            Preset {
                label: "Recommended".into(),
                help: "Seiza's defaults, which match or beat WBPP on sharpness and signal-to-noise."
                    .into(),
                value: json(&StackMethod::default()),
                keeps: KEPT_BY_PRESETS.map(String::from).to_vec(),
            },
            Preset {
                label: "Draft".into(),
                help: "The recommended method without the final pass, for a quick look. A drizzle needs the final pass, so Draft has none."
                    .into(),
                value: json(&draft()),
                keeps: vec!["bayer_drizzle".into()],
            },
            Preset {
                label: "Classic".into(),
                help: "The method PSF Guard used before these choices existed.".into(),
                value: json(&StackMethod::classic()),
                keeps: KEPT_BY_PRESETS.map(String::from).to_vec(),
            },
        ];

        let final_pass = group(
            "final_pass",
            "Final pass",
            None,
            vec![
                option(
                    "Reintegrate",
                    "Reads every admitted frame again and rejects outliers against all the others, so a satellite trail in the reference or the first frames is removed too.",
                    vec![set("final_pass", "reintegrate")],
                ),
                option(
                    "Draft",
                    "Publishes the live stack as it stands. Much faster, but a trail in one of the first few frames can survive. A drizzle needs the final pass, so Draft turns it off.",
                    vec![set("final_pass", "draft"), set("drizzle", serde_json::Value::Null)],
                ),
            ],
        );
        let normalization = group(
            "normalization",
            "Normalization",
            None,
            vec![
                option(
                    "Local background",
                    "One gain per frame, from star photometry, and a smoothed grid of background offsets. Frames whose sky gradients differ leave no seams at their edges.",
                    vec![set("normalization", "local_background")],
                ),
                option(
                    "Global",
                    "One gain and one offset per frame. Fast, but a drifting session can show its frame edges.",
                    vec![set("normalization", "global")],
                ),
                option(
                    "Local",
                    "A gain and an offset per tile. Removes seams too, but a tile of cloud or nebula can push a frame far enough to reject it.",
                    vec![set("normalization", "local")],
                ),
            ],
        );
        let weighting = group(
            "weighting",
            "Frame weights",
            None,
            vec![
                option(
                    "By noise",
                    "Each frame counts by the inverse of its noise variance, so frames shot through haze or moonlight count for less. Weights stay between 0.05 and 20.",
                    vec![set("weighting", "noise")],
                ),
                option(
                    "Equal",
                    "Every included frame has equal weight.",
                    vec![set("weighting", "equal")],
                ),
            ],
        );
        let reference = ChoiceGroup {
            needs_grades: true,
            ..group(
                "reference",
                "Reference frame",
                None,
                vec![
                    option(
                        "Chosen by Seiza",
                        "Seiza scores each frame's stars and sky noise, then selects the most even background among the highest-scoring frames. This requires an extra read before stacking. Saved scores are reused, so rebuilds only score new frames. When plate solves show frames at more than one rotator angle, the reference comes from the largest group.",
                        vec![set("reference", "auto")],
                    ),
                    option(
                        "Best graded",
                        "The frame with PSF Guard's best quality grade.",
                        vec![set("reference", "best_graded")],
                    ),
                ],
            )
        };
        let margin = ChoiceGroup {
            key: "reference_rotation_margin_degrees".into(),
            legend: "Orientation group margin".into(),
            help: Some(format!(
                "Seiza rejects frames rotated more than 10° from the reference, allowing for meridian flips. This margin narrows the angle used to choose the largest orientation group: the default {DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES}° margin counts frames within {}°. Registration measures rotation separately from the plate solve. Increase the margin if frames near the limit are still rejected. Applies only while Seiza chooses the reference frame.",
                10.0 - DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES
            )),
            applies_when: Some(Condition {
                path: "reference".into(),
                equals: Some(json(&"auto")),
            }),
            needs_grades: false,
            control: Control::Number {
                path: "reference_rotation_margin_degrees".into(),
                minimum: 0.0,
                maximum: MAX_REFERENCE_ROTATION_MARGIN_DEGREES,
                step: 0.1,
                default: DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES,
                unit: "°".into(),
                steps: vec![0.0, 1.0, 2.0, 3.0, MAX_REFERENCE_ROTATION_MARGIN_DEGREES],
            },
        };
        let registration = group(
            "registration",
            "Registration",
            None,
            vec![
                option(
                    "Quadratic",
                    "Models lens distortion in wide fields, including its rotation relative to the sky after a meridian flip.",
                    vec![set("registration", "quadratic")],
                ),
                option(
                    "Affine",
                    "Adds shear and unequal scale to shift, rotation and scale.",
                    vec![set("registration", "affine")],
                ),
                option(
                    "Similarity",
                    "Shift, rotation and uniform scale only.",
                    vec![set("registration", "similarity")],
                ),
            ],
        );
        let interpolation = group(
            "interpolation",
            "Resampling",
            None,
            vec![
                option(
                    "Lanczos-3",
                    "Sharper stars, clamped against ringing at bright edges. Slower.",
                    vec![set("interpolation", "lanczos3")],
                ),
                option(
                    "Bilinear",
                    "Faster and softer.",
                    vec![set("interpolation", "bilinear")],
                ),
            ],
        );
        let max_scale = seiza_stacking::MAX_DRIZZLE_SCALE;
        let mut scales = vec![option(
            "Off",
            "Each frame is resampled onto the reference frame's grid.",
            vec![set("drizzle", serde_json::Value::Null)],
        )];
        scales.extend((1..=max_scale).map(|scale| {
            option(
                &format!("{scale}×"),
                if scale == 1 {
                    "The reference frame's grid, with each frame's pixels dropped onto it rather than resampled.".to_string()
                } else {
                    format!(
                        "A grid {scale} times finer than the reference frame's along each side: {} times the pixels.",
                        scale * scale
                    )
                },
                // A drizzle follows the final pass.
                vec![set("drizzle.scale", scale), set("final_pass", "reintegrate")],
            )
        }));
        let drizzle = group(
            "drizzle",
            "Drizzle",
            Some(
                "After the final pass, places each admitted frame's calibrated pixels on the output grid instead of resampling them, so nothing is interpolated. Helps when frames are dithered by several pixels and stars span only a few pixels. Needs Reintegrate and at least 3 admitted frames. A mosaic and a north-up stack are not drizzled yet."
                    .into(),
            ),
            scales,
        );
        let monochrome = seiza_stacking::MONOCHROME_DROP_SHRINK;
        let bayer = seiza_stacking::BAYER_DROP_SHRINK;
        let mut sizes = vec![option(
            "Automatic",
            format!(
                "{monochrome} for monochrome frames and {bayer} for color frames, as WBPP uses."
            ),
            vec![set("drizzle.drop_shrink", serde_json::Value::Null)],
        )];
        sizes.extend([0.5_f32, 0.7, 0.9, 1.0].map(|size| {
            option(
                &format!("{size}"),
                format!("Each drop is {size} of a source pixel across."),
                vec![set("drizzle.drop_shrink", size)],
            )
        }));
        let drop_size = ChoiceGroup {
            applies_when: Some(Condition {
                path: "drizzle".into(),
                equals: None,
            }),
            ..group(
                "drop_shrink",
                "Drop size",
                Some(
                    "Smaller drops keep more resolution and need more frames, with more dithering, to cover every output pixel."
                        .into(),
                ),
                sizes,
            )
        };
        let color = group(
            "bayer_drizzle",
            "Color cameras",
            None,
            vec![
                option(
                    "Demosaic",
                    "Interpolates each frame's missing colors before it is registered.",
                    vec![set("bayer_drizzle", false)],
                ),
                option(
                    "Bayer drizzle",
                    "Integrates each frame's photosites in their own color instead of demosaicing, so nothing is interpolated. Works best when frames are dithered by several pixels; with little movement it lowers signal-to-noise. A Bayer-drizzled stack skips the final pass for now.",
                    vec![set("bayer_drizzle", true)],
                ),
            ],
        );
        Self {
            presets,
            groups: vec![
                final_pass,
                normalization,
                weighting,
                reference,
                margin,
                registration,
                interpolation,
                drizzle,
                drop_size,
                color,
            ],
        }
    }

    /// The preset `method` follows, if any.
    pub fn preset_of(&self, method: &StackMethod) -> Option<&Preset> {
        let current = json(method);
        self.presets.iter().find(|preset| preset.is(&current))
    }
}

impl Default for MethodChoices {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::choices::{apply, holds};
    use crate::stacking::StackDrizzle;

    fn options(group: &ChoiceGroup) -> &[ChoiceOption] {
        match &group.control {
            Control::Options { options } => options,
            Control::Number { .. } => &[],
        }
    }

    #[test]
    fn every_option_makes_a_valid_method_and_holds_in_it() {
        let choices = MethodChoices::new();
        for start in [StackMethod::default(), StackMethod::classic(), draft()] {
            for group in &choices.groups {
                for option in options(group) {
                    let next = apply(&start, &option.sets).unwrap();
                    next.validate().unwrap();
                    assert!(holds(&json(&next), &option.sets), "{}", option.label);
                }
            }
        }
    }

    #[test]
    fn each_group_recommends_the_default() {
        for group in &MethodChoices::new().groups {
            let recommended = options(group)
                .iter()
                .filter(|option| option.recommended)
                .count();
            if let Control::Options { .. } = group.control {
                assert_eq!(recommended, 1, "{}", group.key);
            }
        }
    }

    #[test]
    fn presets_keep_the_drizzle_and_draft_turns_it_off() {
        let choices = MethodChoices::new();
        let drizzled = StackMethod {
            drizzle: Some(StackDrizzle {
                scale: 2,
                drop_shrink: Some(0.7),
            }),
            bayer_drizzle: true,
            ..StackMethod::default()
        };
        assert_eq!(
            choices
                .preset_of(&drizzled)
                .map(|preset| preset.label.as_str()),
            Some("Recommended")
        );
        let preset = |label: &str| {
            let preset = choices
                .presets
                .iter()
                .find(|preset| preset.label == label)
                .unwrap();
            serde_json::from_value::<StackMethod>(preset.apply(&json(&drizzled))).unwrap()
        };
        assert_eq!(preset("Classic").drizzle, drizzled.drizzle);
        assert_eq!(
            preset("Classic").reference,
            StackMethod::classic().reference
        );
        let as_draft = preset("Draft");
        assert_eq!(as_draft.drizzle, None);
        assert!(as_draft.bayer_drizzle);
        for method in [StackMethod::default(), draft(), StackMethod::classic()] {
            assert!(choices.preset_of(&method).is_some());
        }
    }

    /// The web tests read the choices the server sends from a copy, which
    /// this keeps current. `UPDATE_CHOICES=1 cargo test` rewrites it.
    #[test]
    fn the_web_tests_read_the_choices_the_server_sends() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../static/src/__fixtures__/stack-method-choices.json");
        let expected = serde_json::to_string_pretty(&MethodChoices::new()).unwrap() + "\n";
        if std::env::var_os("UPDATE_CHOICES").is_some() {
            std::fs::write(&path, &expected).unwrap();
        }
        let copy = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            copy == expected,
            "{} differs from MethodChoices::new(): run UPDATE_CHOICES=1 cargo test -p psf-stacking the_web_tests",
            path.display()
        );
    }

    #[test]
    fn a_drizzle_scale_turns_the_final_pass_on() {
        let choices = MethodChoices::new();
        let drizzle = choices
            .groups
            .iter()
            .find(|group| group.key == "drizzle")
            .unwrap();
        let double = options(drizzle)
            .iter()
            .find(|option| option.label == "2×")
            .unwrap();
        let next = apply(&draft(), &double.sets).unwrap();
        assert_eq!(next.final_pass, StackFinalPass::Reintegrate);
        assert_eq!(next.drizzle.map(|drizzle| drizzle.scale), Some(2));
        let drop_size = choices
            .groups
            .iter()
            .find(|group| group.key == "drop_shrink")
            .unwrap();
        assert!(!drop_size.applies(&json(&StackMethod::default())));
        assert!(drop_size.applies(&json(&next)));
    }
}
