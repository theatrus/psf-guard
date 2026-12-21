//! The settings a stretch starts with, in one place.
//!
//! Seiza fills in the settings of a stretch it can read from its kind
//! alone, such as the layered stretches. For the kinds whose settings
//! Seiza requires, [`STARTING`] has the values a new stretch of that kind
//! starts with. Everything that makes a Stretch step, shows one or reads a
//! setting a step leaves out goes through this module, so a slider shows
//! the value the stretch runs with.

use seiza_stretch::StretchModel;
use serde_json::{json, Value};

/// The starting settings of the kinds Seiza cannot read from the kind
/// alone, as JSON objects without their `type`.
const STARTING: [(&str, &str); 7] = [
    (
        "auto-mtf",
        r#"{ "target_median": 0.2, "shadows_clip": -2.8 }"#,
    ),
    (
        "ghs",
        r#"{ "stretch_factor": 1.0, "local_intensity": 4.0, "symmetry_point": 0.2,
             "protect_shadows": 0.0, "protect_highlights": 1.0, "black": 0.0, "white": 1.0 }"#,
    ),
    ("linear", r#"{ "black": 0.0, "white": 1.0 }"#),
    (
        "asinh",
        r#"{ "black": 0.0, "white": 1.0, "strength": 50.0 }"#,
    ),
    (
        "percentile-asinh",
        r#"{ "black_percentile": 0.001, "white_percentile": 0.999, "strength": 50.0 }"#,
    ),
    (
        "mtf",
        r#"{ "shadows": 0.0, "midtone": 0.25, "highlights": 1.0 }"#,
    ),
    (
        "ht",
        r#"{ "shadows": 0.0, "midtone": 0.5, "highlights": 1.0 }"#,
    ),
];

/// `model` as Seiza writes it back, with every setting Seiza has a default
/// for filled in. `None` when Seiza cannot read the model.
fn as_seiza_writes(model: &Value) -> Option<Value> {
    let read = serde_json::from_value::<StretchModel>(model.clone()).ok()?;
    serde_json::to_value(read).ok()
}

/// The model a stretch of `kind` alone runs with, every setting written
/// out. A new stretch starts as [`new_stretch`]. A kind Seiza does not have
/// is no stretch.
pub fn starting_stretch(kind: &str) -> Value {
    let mut model = STARTING
        .iter()
        .find(|(name, _)| *name == kind)
        .and_then(|(_, settings)| serde_json::from_str::<Value>(settings).ok())
        .unwrap_or_else(|| json!({}));
    model["type"] = kind.into();
    as_seiza_writes(&model).unwrap_or_else(|| json!({ "type": "identity" }))
}

/// The setting of a layered stretch that reads the background from the
/// picture's sky instead of its median; see
/// [`seiza_stretch::LayeredParams::faint_light`].
pub const FAINT_LIGHT: &str = "faint_light";

/// The [`FAINT_LIGHT`] a new layered stretch starts with. On real stacks
/// that nebulosity or a galaxy fills, half drew faint light that 0 left
/// dark, and all of it washed out a bright core and an uncorrected
/// gradient. Stacks that are mostly sky looked the same at each.
pub const STARTING_FAINT_LIGHT: f64 = 0.5;

/// The model a new stretch of `kind` is written with: [`starting_stretch`],
/// with [`FAINT_LIGHT`] at [`STARTING_FAINT_LIGHT`]. A stretch saved
/// without the setting runs with Seiza's 0, so pictures that already exist
/// keep their look.
pub fn new_stretch(kind: &str) -> Value {
    let mut model = starting_stretch(kind);
    if matches!(kind, "layered" | "layered-hdr") {
        model[FAINT_LIGHT] = STARTING_FAINT_LIGHT.into();
    }
    model
}

/// `model` with each setting it leaves out given the value a stretch of
/// its kind starts with. The settings `model` has are kept as they are. A
/// setup that chooses a stretch by its kind alone stores this, so the
/// step holds the values it runs with.
pub fn filled_stretch(model: &Value) -> Value {
    let kind = model["type"].as_str().unwrap_or_default();
    let mut filled = starting_stretch(kind);
    if let (Some(filled), Some(own)) = (filled.as_object_mut(), model.as_object()) {
        for (key, value) in own {
            filled.insert(key.clone(), value.clone());
        }
    }
    filled
}

/// The value `model` has for `key`: its own, or the one a stretch of its
/// kind starts with. `None` for a setting with no number, such as one a
/// kind does not have.
pub fn stretch_setting(model: &Value, key: &str) -> Option<f64> {
    model[key]
        .as_f64()
        .or_else(|| starting_stretch(model["type"].as_str().unwrap_or_default())[key].as_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [&str; 12] = [
        "auto-mtf",
        "median-anchor",
        "masked",
        "ghs",
        "linear",
        "asinh",
        "percentile-asinh",
        "mtf",
        "ht",
        "identity",
        "layered",
        "layered-hdr",
    ];

    #[test]
    fn every_kind_starts_as_a_model_seiza_reads() {
        for kind in KINDS {
            let model = starting_stretch(kind);
            assert_eq!(model["type"], kind, "{model}");
            assert!(
                serde_json::from_value::<StretchModel>(model.clone()).is_ok(),
                "{model}"
            );
        }
        assert_eq!(starting_stretch("no such kind")["type"], "identity");
    }

    /// A new layered stretch starts with Faint light on. One saved before
    /// the setting existed runs without it, and so does every other kind.
    #[test]
    fn only_a_new_layered_stretch_starts_with_faint_light() {
        for kind in KINDS {
            let new = new_stretch(kind);
            assert_eq!(new["type"], kind);
            if matches!(kind, "layered" | "layered-hdr") {
                assert_eq!(new[FAINT_LIGHT], STARTING_FAINT_LIGHT);
                assert!(serde_json::from_value::<StretchModel>(new).is_ok());
                let saved = json!({ "type": kind, "target_background": 0.15 });
                assert_eq!(filled_stretch(&saved)[FAINT_LIGHT], 0.0);
                assert_eq!(stretch_setting(&saved, FAINT_LIGHT), Some(0.0));
            } else {
                assert_eq!(new, starting_stretch(kind));
            }
        }
    }

    /// Where Seiza reads a kind alone, the starting values are Seiza's:
    /// this module adds none of its own for those kinds.
    #[test]
    fn a_kind_seiza_reads_alone_starts_with_seizas_values() {
        let mut read = 0;
        for kind in KINDS {
            let Some(seiza) = as_seiza_writes(&json!({ "type": kind })) else {
                continue;
            };
            read += 1;
            assert_eq!(starting_stretch(kind), seiza);
            assert!(STARTING.iter().all(|(name, _)| *name != kind), "{kind}");
        }
        assert!(read >= 3, "{read}");
    }

    #[test]
    fn a_model_stored_by_its_kind_alone_is_given_the_values_it_runs_with() {
        let bare = json!({ "type": "layered" });
        let filled = filled_stretch(&bare);
        assert_eq!(filled["target_background"], 0.15);
        assert_eq!(filled["aggressiveness"], 0.5);
        // Seiza reads both to the same stretch.
        let read = |model: &Value| serde_json::from_value::<StretchModel>(model.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(read(&bare)).unwrap(),
            serde_json::to_value(read(&filled)).unwrap()
        );
        assert_eq!(stretch_setting(&bare, "aggressiveness"), Some(0.5));
        // A setting the model has is kept.
        let own = json!({ "type": "layered", "aggressiveness": 0.8 });
        assert_eq!(filled_stretch(&own)["aggressiveness"], 0.8);
        assert_eq!(stretch_setting(&own, "aggressiveness"), Some(0.8));
        assert_eq!(stretch_setting(&own, "no such setting"), None);
    }
}
