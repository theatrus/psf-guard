//! Saved processing setups as stack previews read them: the check that a
//! setup's settings describe a stretch or a color pipeline, and the
//! pipeline new color previews start from. The server's Settings routes
//! store the setups.

use std::path::Path;

use crate::color::StackColorProcessing;
use psf_guard_api::error::AppError;
use psf_guard_studio_pictures::processing_setups::{ProcessingSetupKind, ProcessingSetupsRegistry};

/// Shape-check settings against the type the matching build endpoint
/// deserializes, and return the canonical form (unknown fields dropped).
pub fn canonical_settings(
    kind: ProcessingSetupKind,
    settings: serde_json::Value,
) -> Result<serde_json::Value, AppError> {
    let canonical = match kind {
        ProcessingSetupKind::View => {
            serde_json::from_value::<crate::stretch::StackViewProcessingRequest>(settings)
                .map_err(|error| bad_settings(kind, &error))
                .and_then(|parsed| {
                    if let Some(config) = &parsed.rc_astro {
                        config.validate().map_err(AppError::BadRequest)?;
                    }
                    serde_json::to_value(parsed).map_err(|error| bad_settings(kind, &error))
                })?
        }
        ProcessingSetupKind::Color => {
            // Every pipeline field is optional, so a foreign object would
            // otherwise parse as an empty pipeline and save silently. A
            // non-empty object must mention at least one pipeline field.
            const COLOR_KEYS: [&str; 7] = [
                "narrowband",
                "input_processing",
                "background_extraction",
                "input_deconvolutions",
                "input_rc_astro",
                "input_stretches",
                "output_stretches",
            ];
            if let Some(object) = settings.as_object()
                && !object.is_empty()
                && !object.keys().any(|key| COLOR_KEYS.contains(&key.as_str()))
            {
                return Err(AppError::BadRequest(
                        "These settings do not describe color processing: no pipeline field is present \
                         (background_extraction, input_deconvolutions, input_rc_astro, input_stretches, \
                         output_stretches)"
                            .into(),
                    ));
            }
            serde_json::from_value::<crate::color::StackColorProcessing>(settings)
                .map_err(|error| bad_settings(kind, &error))
                .and_then(|parsed| {
                    if let Some(config) = &parsed.narrowband {
                        config.validate().map_err(AppError::BadRequest)?;
                    }
                    for config in parsed.input_rc_astro.values() {
                        config.validate().map_err(AppError::BadRequest)?;
                    }
                    serde_json::to_value(parsed).map_err(|error| bad_settings(kind, &error))
                })?
        }
    };
    Ok(canonical)
}

fn bad_settings(kind: ProcessingSetupKind, error: &dyn std::fmt::Display) -> AppError {
    AppError::BadRequest(format!(
        "These settings do not describe {} processing: {error}",
        kind.label()
    ))
}

/// The built-in color pipeline in the canonical form a saved setup has.
pub fn builtin_color_settings() -> serde_json::Value {
    let settings =
        serde_json::from_str(psf_guard_studio_pictures::processing_setups::DEFAULT_COLOR_SETTINGS)
            .expect("the built-in color pipeline is JSON");
    canonical_settings(ProcessingSetupKind::Color, settings)
        .expect("the built-in color pipeline is a color pipeline")
}

pub fn builtin_color_processing() -> StackColorProcessing {
    serde_json::from_value(builtin_color_settings()).expect("the built-in color pipeline parses")
}

/// The registry with the seeded default Color setup when it has never had a
/// default. The seed is written with the next change, not here.
pub fn load_registry(path: &std::path::Path) -> Result<ProcessingSetupsRegistry, AppError> {
    let mut registry = ProcessingSetupsRegistry::load(path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    registry.seed_default_color(builtin_color_settings());
    Ok(registry)
}

/// The pipeline new color previews start from: the marked Color setup's,
/// with a stretch for every channel, or the built-in one when no setup is
/// marked. A setup saved from some channels gives the others the stretch
/// it applies to all of its own, when it applies one stretch to several,
/// and the built-in stretch otherwise; the Setups bar fills channels the
/// same way when it applies a setup to a card.
pub fn default_color_processing_in(registry: &ProcessingSetupsRegistry) -> StackColorProcessing {
    let builtin = builtin_color_processing();
    let Some(setup) = registry.default_color_setup() else {
        return builtin;
    };
    let mut processing = match serde_json::from_value::<StackColorProcessing>(
        setup.settings.clone(),
    ) {
        Ok(processing) => processing,
        Err(error) => {
            tracing::warn!(
                    "the default Color setup \"{}\" does not parse, so new color previews use the built-in pipeline: {error}",
                    setup.name
                );
            return builtin;
        }
    };
    let own = processing
        .input_stretches
        .values()
        .map(|stages| serde_json::to_value(stages).unwrap_or_default())
        .collect::<Vec<_>>();
    let shared = (own.len() > 1 && own.iter().all(|stages| *stages == own[0]))
        .then(|| processing.input_stretches.values().next().cloned())
        .flatten();
    for (role, stages) in builtin.input_stretches {
        processing
            .input_stretches
            .entry(role)
            .or_insert_with(|| shared.clone().unwrap_or(stages));
    }
    processing
}

/// The pipeline new color previews start from, read from the setups file
/// beside the database registry at `registry` now. A server without a
/// database registry, or whose setups file cannot be read, uses the
/// built-in pipeline.
pub fn default_color_processing(registry: Option<&Path>) -> StackColorProcessing {
    let Some(registry) = registry else {
        return builtin_color_processing();
    };
    let path = ProcessingSetupsRegistry::path_for_database_registry(registry);
    match load_registry(&path) {
        Ok(registry) => default_color_processing_in(&registry),
        Err(error) => {
            tracing::warn!(
                "could not read the default Color setup, so new color previews use the built-in pipeline: {error:?}"
            );
            builtin_color_processing()
        }
    }
}

/// The View setup a channel's first stack gets its processing from.
#[derive(Debug, Clone)]
pub struct DefaultViewSetup {
    pub name: String,
    pub request: crate::stretch::StackViewProcessingRequest,
}

/// The default View setup in the setups file beside the database registry
/// at `registry`. `None` when no setup is marked, or the file or the setup
/// cannot be read.
pub fn default_view_setup(registry: Option<&Path>) -> Option<DefaultViewSetup> {
    let path = ProcessingSetupsRegistry::path_for_database_registry(registry?);
    let setups = match load_registry(&path) {
        Ok(setups) => setups,
        Err(error) => {
            tracing::warn!(
                "could not read the default View setup, so new stacks show the automatic stretch: {error:?}"
            );
            return None;
        }
    };
    let setup = setups.default_view_setup()?;
    match serde_json::from_value(setup.settings.clone()) {
        Ok(request) => Some(DefaultViewSetup {
            name: setup.name.clone(),
            request,
        }),
        Err(error) => {
            tracing::warn!(
                "the default View setup \"{}\" does not parse, so new stacks show the automatic stretch: {error}",
                setup.name
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_studio_pictures::processing_setups::ProcessingSetupRecord;

    #[test]
    fn setups_keep_rc_astro_steps_without_requiring_installed_tools() {
        let chain = serde_json::json!({"steps": [{"tool": "bxt", "parameters": {"sharpen": 0.4}}, {"tool": "sxt"}]});
        let view = canonical_settings(
            ProcessingSetupKind::View,
            serde_json::json!({"model": {"type": "identity"}, "rc_astro": chain}),
        )
        .unwrap();
        assert_eq!(view["rc_astro"]["steps"][0]["parameters"]["sharpen"], 0.4);
        let color = canonical_settings(
            ProcessingSetupKind::Color,
            serde_json::json!({"input_rc_astro": {"red": chain}}),
        )
        .unwrap();
        assert_eq!(color["input_rc_astro"]["red"]["steps"][1]["tool"], "sxt");
        // The noise model is a step of the same chain, so a setup stores it
        // whether or not the model is installed.
        let denoised = canonical_settings(
            ProcessingSetupKind::View,
            serde_json::json!({"model": {"type": "identity"}, "rc_astro": {"steps": [
                {"tool": "noise-model", "parameters": {"grain": 0.5}}, {"tool": "bxt"}
            ]}}),
        )
        .unwrap();
        assert!(denoised["rc_astro"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step["tool"] == "noise-model" && step["parameters"]["grain"] == 0.5));
        for chain in [
            serde_json::json!({"steps": []}),
            serde_json::json!({"steps": [{"tool":"invalid"}]}),
            serde_json::json!({"steps": [{"tool":"bxt"},{"tool":"bxt"}]}),
        ] {
            assert!(canonical_settings(
                ProcessingSetupKind::View,
                serde_json::json!({"model": {"type": "identity"}, "rc_astro": chain})
            )
            .is_err());
            assert!(canonical_settings(
                ProcessingSetupKind::Color,
                serde_json::json!({"input_rc_astro": {"red": chain}})
            )
            .is_err());
        }
    }

    #[test]
    fn color_setups_keep_whether_inputs_follow_the_channel_cards() {
        let following = canonical_settings(
            ProcessingSetupKind::Color,
            serde_json::json!({"input_processing": "channels"}),
        )
        .unwrap();
        assert_eq!(following["input_processing"], "channels");
        // A setup saved before the choice existed keeps its own tools.
        let own = canonical_settings(
            ProcessingSetupKind::Color,
            serde_json::json!({"input_deconvolutions": {}}),
        )
        .unwrap();
        assert!(own.get("input_processing").is_none(), "{own}");
    }

    #[test]
    fn view_settings_validate_against_the_stretch_request_type() {
        let good = serde_json::json!({
            "model": { "type": "auto-mtf", "target_median": 0.25, "shadows_clip": -2.8 },
            "color_strategy": "linked",
        });
        let canonical = canonical_settings(ProcessingSetupKind::View, good).unwrap();
        assert_eq!(canonical["model"]["type"], "auto-mtf");

        let wrong_kind = serde_json::json!({ "model": { "type": "no-such-stretch" } });
        assert!(canonical_settings(ProcessingSetupKind::View, wrong_kind).is_err());
    }

    #[test]
    fn color_settings_validate_against_the_pipeline_type() {
        let good = serde_json::json!({
            "background_extraction": null,
            "input_stretches": {
                "ha": [{ "model": { "type": "auto-mtf", "target_median": 0.2,
                                     "shadows_clip": -2.8 },
                         "color_strategy": "linked" }],
            },
            "output_stretches": [],
        });
        let canonical = canonical_settings(ProcessingSetupKind::Color, good).unwrap();
        assert!(canonical["input_stretches"]["ha"].is_array());

        // A view-shaped payload is not a color pipeline. Every pipeline
        // field defaults, so without the key guard this would save silently
        // as an empty pipeline.
        let view_shaped = serde_json::json!({ "model": { "type": "identity" } });
        assert!(canonical_settings(ProcessingSetupKind::Color, view_shaped).is_err());

        // An explicitly empty object stays a valid "no processing" pipeline.
        assert!(canonical_settings(ProcessingSetupKind::Color, serde_json::json!({})).is_ok());
    }

    /// Equal as JSON, with every number compared as a float: `1` in the
    /// shared file and `1.0` from an `f64` field are the same value.
    fn same_json(left: &serde_json::Value, right: &serde_json::Value) -> bool {
        use serde_json::Value;
        match (left, right) {
            (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| same_json(left, right))
            }
            (Value::Object(left), Value::Object(right)) => {
                left.len() == right.len()
                    && left.iter().all(|(key, value)| {
                        right.get(key).is_some_and(|other| same_json(value, other))
                    })
            }
            _ => left == right,
        }
    }

    #[test]
    fn the_built_in_pipeline_saves_as_it_is_written() {
        // The file the frontend's defaultColorProcessing is checked against
        // changes on the way into a setup only where a stored pipeline
        // always differs: it leaves out empty maps, and Seiza's background
        // configuration adds an empty list of protected regions.
        let mut written: serde_json::Value = serde_json::from_str(
            psf_guard_studio_pictures::processing_setups::DEFAULT_COLOR_SETTINGS,
        )
        .unwrap();
        let mut canonical = builtin_color_settings();
        let object = written.as_object_mut().unwrap();
        assert_eq!(
            object.remove("input_deconvolutions"),
            Some(serde_json::json!({}))
        );
        assert_eq!(object.remove("input_rc_astro"), Some(serde_json::json!({})));
        let config = canonical["background_extraction"]["config"]
            .as_object_mut()
            .unwrap();
        assert_eq!(
            config.remove("protected_regions"),
            Some(serde_json::json!([]))
        );
        assert!(same_json(&written, &canonical), "{written}\n{canonical}");
    }

    fn stretch(target_median: f64) -> serde_json::Value {
        serde_json::json!([{
            "model": { "type": "auto-mtf", "target_median": target_median, "shadows_clip": -2.8 },
            "color_strategy": "linked",
        }])
    }

    fn registry_with_default(settings: serde_json::Value) -> ProcessingSetupsRegistry {
        let mut registry = ProcessingSetupsRegistry::default();
        registry
            .upsert(ProcessingSetupRecord {
                name: "Faint".into(),
                kind: ProcessingSetupKind::Color,
                settings: canonical_settings(ProcessingSetupKind::Color, settings).unwrap(),
                created_unix_seconds: 1,
                updated_unix_seconds: 1,
                other_fields: Default::default(),
            })
            .unwrap();
        registry.seed_default_color(builtin_color_settings());
        registry.mark_default("Faint").unwrap();
        registry
    }

    #[test]
    fn the_marked_setup_gives_every_channel_a_stretch() {
        use crate::color::StackColorRole::{Blue, Ha, Luminance, Oiii, Sii};
        let median = |processing: &StackColorProcessing, role| {
            serde_json::to_value(&processing.input_stretches[&role]).unwrap()[0]["model"]
                ["target_median"]
                .as_f64()
                .unwrap()
        };
        // Saved from an SHO card with one stretch for all three: every other
        // channel gets that stretch too.
        let shared = default_color_processing_in(&registry_with_default(serde_json::json!({
            "background_extraction": null,
            "input_stretches": { "ha": stretch(0.1), "oiii": stretch(0.1), "sii": stretch(0.1) },
        })));
        assert_eq!(shared.input_stretches.len(), 7);
        assert_eq!(median(&shared, Luminance), 0.1);
        assert!(shared.background_extraction.is_none());

        // One stretch per channel: the channels it names keep theirs and
        // the rest get the built-in stretch.
        let own = default_color_processing_in(&registry_with_default(serde_json::json!({
            "input_stretches": { "ha": stretch(0.1), "oiii": stretch(0.3) },
        })));
        assert_eq!(median(&own, Ha), 0.1);
        assert_eq!(median(&own, Oiii), 0.3);
        assert_eq!(median(&own, Sii), 0.2);
        assert_eq!(median(&own, Blue), 0.2);
    }

    #[test]
    fn without_a_marked_setup_new_color_previews_use_the_built_in_pipeline() {
        let builtin = serde_json::to_value(builtin_color_processing()).unwrap();
        let seeded = default_color_processing_in(&{
            let mut registry = ProcessingSetupsRegistry::default();
            registry.seed_default_color(builtin_color_settings());
            registry
        });
        assert_eq!(serde_json::to_value(seeded).unwrap(), builtin);
        let unmarked = ProcessingSetupsRegistry {
            default_color: Some("Gone".into()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(default_color_processing_in(&unmarked)).unwrap(),
            builtin
        );
    }

    #[test]
    fn unknown_fields_are_dropped_rather_than_stored() {
        let padded = serde_json::json!({
            "model": { "type": "identity" },
            "color_strategy": "linked",
            "someday_field": true,
        });
        let canonical = canonical_settings(ProcessingSetupKind::View, padded).unwrap();
        assert!(canonical.get("someday_field").is_none());
    }
}
