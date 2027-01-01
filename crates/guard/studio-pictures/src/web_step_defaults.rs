//! The starting values the web UI reads, written from the core's.
//!
//! PSF Studio and the server read a step's starting settings from
//! the core's `studio::step_defaults`. The web UI cannot call Rust before it
//! draws a control, so it reads the same values from a JSON file that this
//! module writes: `static/src/generated/stepDefaults.json`. The file holds
//! no value of its own. A test fails when the committed file differs from
//! what the core gives, and its message has the command that rewrites the
//! file.
//!
//! The controls of each step are written the same way, to
//! `static/src/generated/stepControls.json`, from the core's
//! `studio::controls`: each control's label, range and when it is shown.
//! The same test and the same command cover both files.

use psf_studio_core::studio::flow_operations as op;
use psf_studio_core::studio::{
    new_stretch, starting_background_model, starting_balance, starting_settings,
    starting_stretch_kind,
};
use serde_json::{json, Map, Value};

/// Where the file is, from the repository root.
pub const WEB_STEP_DEFAULTS_PATH: &str = "static/src/generated/stepDefaults.json";

/// Where the controls' file is, from the repository root.
pub const WEB_STEP_CONTROLS_PATH: &str = "static/src/generated/stepControls.json";

/// The stretch kinds the web UI offers. `static/src/api/stepDefaults.ts`
/// fails its test when the UI offers a kind this list lacks.
pub const WEB_STRETCH_KINDS: [&str; 10] = [
    "identity",
    "linear",
    "asinh",
    "percentile-asinh",
    "mtf",
    "ghs",
    "auto-mtf",
    "median-anchor",
    "layered",
    "layered-hdr",
];

/// The kinds of background model the web UI offers.
pub const WEB_BACKGROUND_KINDS: [&str; 4] =
    ["automatic", "polynomial", "radial_basis", "multiscale"];

/// Seiza's narrowband balance with every setting written out. The web UI
/// sends them all; the three a person sets are the core's.
fn narrowband_balance() -> Value {
    let mut balance = serde_json::to_value(seiza_compose::NarrowbandBalanceOptions::default())
        .unwrap_or(Value::Null);
    if let (Some(balance), Value::Object(set)) = (balance.as_object_mut(), starting_balance()) {
        balance.extend(set);
    }
    balance
}

/// The background extraction of the core's default setup, as the setup
/// stores it. The core's starting settings also write out what the setup
/// leaves to Seiza. The web UI compares a draft with the default setup as
/// stored to say whether the draft has edits, so it starts from the stored
/// form; a test checks that a run reads both forms the same.
fn background_extraction() -> Value {
    serde_json::from_str::<Value>(crate::processing_setups::DEFAULT_COLOR_SETTINGS)
        .map(|setup| setup["background_extraction"].clone())
        .unwrap_or(Value::Null)
}

/// Every starting value the web UI needs, from the core.
pub fn web_step_defaults() -> Value {
    let stretch = starting_settings(op::STRETCH);
    let stretch_models: Map<String, Value> = WEB_STRETCH_KINDS
        .iter()
        .map(|kind| (kind.to_string(), new_stretch(kind)))
        .collect();
    let background_models: Map<String, Value> = WEB_BACKGROUND_KINDS
        .iter()
        .map(|kind| (kind.to_string(), starting_background_model(kind)))
        .collect();
    json!({
        "stretch": {
            // The kind a stretch starts as when a person adds one: the
            // kind of an input's first Stretch step in PSF Studio.
            "starting_kind": starting_stretch_kind(),
            "color_strategy": stretch["color_strategy"],
            "models": stretch_models,
        },
        "deconvolution": starting_settings(op::DECONVOLUTION),
        "star_stretch": starting_settings(op::STAR_STRETCH),
        "emission": starting_settings(op::EMISSION),
        "color_continuum": psf_studio_core::color::ColorContinuum::default(),
        "background_extraction": background_extraction(),
        "background_models": background_models,
        "color_calibration": starting_settings(op::COLOR_CALIBRATION),
        "narrowband_balance": narrowband_balance(),
    })
}

/// The file's text: the values with a line saying where they come from.
pub fn web_step_defaults_text() -> String {
    let mut file = Map::new();
    file.insert(
        "generated".to_string(),
        "Written from crates/shared/psf-studio-core/src/studio/step_defaults.rs by \
         src/web_step_defaults.rs. Do not edit: run \
         PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults"
            .into(),
    );
    if let Value::Object(values) = web_step_defaults() {
        file.extend(values);
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(file)).unwrap_or_default();
    text.push('\n');
    text
}

/// The controls' file's text: the core's control schema, what PSF Studio
/// edits and the web page does not, and a line saying where it comes from.
pub fn web_step_controls_text() -> String {
    let mut file = Map::new();
    file.insert(
        "generated".to_string(),
        "Written from crates/shared/psf-studio-core/src/studio/controls.rs by \
         src/web_step_defaults.rs. Do not edit: run \
         PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults"
            .into(),
    );
    if let Value::Object(values) = psf_studio_core::studio::control_schema() {
        file.extend(values);
    }
    file.insert(
        "editor_only".to_string(),
        json!(psf_studio_core::studio::EDITOR_ONLY),
    );
    let mut text = serde_json::to_string_pretty(&Value::Object(file)).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Set to rewrite the committed file from the core.
    const WRITE: &str = "PSF_GUARD_WRITE_STEP_DEFAULTS";

    fn committed_path() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../..")).join(WEB_STEP_DEFAULTS_PATH)
    }

    #[test]
    fn the_committed_step_defaults_match_the_core() {
        let expected = web_step_defaults_text();
        let path = committed_path();
        if std::env::var_os(WRITE).is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &expected).unwrap();
            return;
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == expected,
            "{WEB_STEP_DEFAULTS_PATH} differs from the core's starting values. \
             Rewrite it with:\n  {WRITE}=1 cargo test -p psf-guard --lib web_step_defaults\n\
             then run the frontend tests (cd static && npx vitest run).\n\
             The core gives:\n{expected}"
        );
    }

    #[test]
    fn the_committed_step_controls_match_the_core() {
        let expected = web_step_controls_text();
        let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
            .join(WEB_STEP_CONTROLS_PATH);
        if std::env::var_os(WRITE).is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &expected).unwrap();
            return;
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == expected,
            "{WEB_STEP_CONTROLS_PATH} differs from the core's controls. \
             Rewrite it with:\n  {WRITE}=1 cargo test -p psf-guard --lib web_step_defaults\n\
             then run the frontend tests (cd static && npx vitest run)."
        );
    }

    /// The web page shows a control by its entry in the file, so every
    /// control the core shows for a step is in the file under its id.
    #[test]
    fn the_step_controls_file_has_every_control_the_core_shows() {
        let file: Value = serde_json::from_str(&web_step_controls_text()).unwrap();
        for operation in psf_studio_core::studio::STEP_OPERATIONS.map(|operation| operation.name) {
            for control in psf_studio_core::studio::step_controls(operation).list() {
                let listed = file["steps"][operation]["controls"]
                    .as_array()
                    .is_some_and(|controls| controls.iter().any(|one| one["id"] == control.id));
                assert!(listed, "{operation} {}", control.id);
            }
        }
        assert!(file["editor_only"]
            .as_array()
            .is_some_and(|list| !list.is_empty()));
    }

    #[test]
    fn the_web_background_extraction_runs_as_the_core_s_starting_settings() {
        let stored = background_extraction();
        assert!(stored.is_object(), "{stored}");
        assert_eq!(
            psf_studio_core::studio::filled_settings(op::BACKGROUND, &stored),
            starting_settings(op::BACKGROUND)
        );
        assert_eq!(
            stored["config"]["model"],
            starting_background_model("automatic")
        );
    }

    /// The web UI sends every setting of the balance; the ones a person
    /// sets are the core's.
    #[test]
    fn the_web_narrowband_balance_holds_the_core_s_starting_balance() {
        let balance = narrowband_balance();
        for (key, value) in starting_balance().as_object().unwrap() {
            assert_eq!(&balance[key], value, "{key}");
        }
        assert!(balance["max_samples"].is_number(), "{balance}");
    }

    /// A new stretch in the web UI starts as the kind PSF Studio starts an
    /// input's first Stretch step as, with that step's model.
    #[test]
    fn the_web_starts_a_new_stretch_as_the_core_s_starting_kind() {
        let defaults = web_step_defaults();
        let kind = defaults["stretch"]["starting_kind"].as_str().unwrap();
        assert_eq!(kind, "layered-hdr");
        assert!(WEB_STRETCH_KINDS.contains(&kind));
        assert_eq!(
            defaults["stretch"]["models"][kind],
            starting_settings(op::STRETCH)["model"]
        );
    }

    /// Every kind the web UI offers starts as a model of that kind, so the
    /// file never gives the UI the identity stretch the core falls back to.
    #[test]
    fn every_web_stretch_kind_has_its_own_starting_model() {
        let defaults = web_step_defaults();
        for kind in WEB_STRETCH_KINDS {
            assert_eq!(defaults["stretch"]["models"][kind]["type"], kind);
        }
        for kind in WEB_BACKGROUND_KINDS {
            let model = &defaults["background_models"][kind];
            assert_eq!(model["kind"], kind, "{model}");
        }
    }
}
