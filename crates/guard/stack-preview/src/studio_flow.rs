//! A PSF-Studio document from PSF Guard's color processing settings.
//!
//! [`psf_studio_core::studio::document_from_color_setup`] works on the settings as
//! JSON. This module is the typed side: it takes and returns
//! [`StackColorProcessing`], so a document made here gives the color pipeline
//! exactly the settings a saved setup would. [`processing_route`] answers a
//! saved picture as those settings.

use axum::response::IntoResponse;

use crate::color::{StackColorProcessing, StackColorRole};
use psf_guard_studio_pictures::processing_setups::{ProcessingSetupKind, ProcessingSetupRecord};
use psf_stacking::ids::DatabaseId;
use psf_studio_core::studio::{
    color_setup_from_document, document_from_color_setup, Document, StudioError,
};

fn refuse(reason: impl std::fmt::Display) -> StudioError {
    StudioError::Document(reason.to_string())
}

/// A document that applies `processing` to the channels of one color card.
/// `channels` stack bottom first.
pub fn document_from_processing(
    name: &str,
    processing: &StackColorProcessing,
    channels: &[StackColorRole],
) -> Result<Document, StudioError> {
    let settings = serde_json::to_value(processing).map_err(refuse)?;
    let names = channels
        .iter()
        .map(|role| psf_studio_core::color::role_name(*role))
        .collect::<Result<Vec<_>, _>>()?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    document_from_color_setup(name, &settings, &names)
}

/// A document from a saved Color processing setup.
pub fn document_from_setup(
    setup: &ProcessingSetupRecord,
    channels: &[StackColorRole],
) -> Result<Document, StudioError> {
    if setup.kind != ProcessingSetupKind::Color {
        return Err(refuse(format!(
            "{} is a {} setup; a document starts from a Color setup",
            setup.name,
            setup.kind.label()
        )));
    }
    // Reading the settings as PSF Guard's type first refuses settings the
    // color pipeline would refuse.
    let processing: StackColorProcessing =
        serde_json::from_value(setup.settings.clone()).map_err(refuse)?;
    document_from_processing(&setup.name, &processing, channels)
}

/// The color processing settings a document's steps hold.
pub fn processing_from_document(document: &Document) -> Result<StackColorProcessing, StudioError> {
    let processing: StackColorProcessing =
        serde_json::from_value(color_setup_from_document(document)?).map_err(refuse)?;
    if let Some(emission) = &processing.emission {
        crate::color::emission::refuse_flux_export(emission).map_err(refuse)?;
    }
    Ok(processing)
}

/// `GET /studio-documents/{id}/processing`: the current revision as
/// PSF Guard's color processing settings, which a Color processing setup
/// keeps. A document with a step PSF Guard's pipeline does not run is
/// refused, with the reason.
pub async fn processing_route<S: psf_guard_studio_pictures::host::StudioHost>(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<S>>,
    ctx: psf_guard_studio_pictures::document_routes::StudioCatalog,
    axum::extract::Path((_db, id)): axum::extract::Path<(DatabaseId, String)>,
) -> Result<axum::response::Response, psf_guard_api::error::AppError> {
    let text = psf_guard_studio_pictures::document_routes::with_store(
        &state,
        &ctx,
        psf_guard_studio_pictures::document_routes::Access::Read,
        move |store| {
            let Some(record) = store.record(&id)? else {
                return Ok(None);
            };
            store.revision(&id, record.current().revision)
        },
    )
    .await?
    .ok_or(psf_guard_api::error::AppError::NotFound)?;
    let document = psf_studio_core::studio::Document::from_json(&text)
        .map_err(|error| psf_guard_api::error::AppError::BadRequest(error.to_string()))?;
    let processing = processing_from_document(&document).map_err(|error| {
        psf_guard_api::error::AppError::BadRequest(format!(
            "This document cannot be a Color processing setup: {error}"
        ))
    })?;
    Ok(axum::Json(psf_guard_api::response::ApiResponse::success(processing)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_studio_pictures::processing_setups::DEFAULT_COLOR_SETTINGS;
    use psf_studio_core::studio::flow_operations as op;
    use serde_json::{json, Value};

    const SHO: [StackColorRole; 3] = [
        StackColorRole::Sii,
        StackColorRole::Ha,
        StackColorRole::Oiii,
    ];

    fn default_processing() -> StackColorProcessing {
        serde_json::from_str(DEFAULT_COLOR_SETTINGS).unwrap()
    }

    fn as_json(processing: &StackColorProcessing) -> Value {
        serde_json::to_value(processing).unwrap()
    }

    /// A new picture's document is built from the default setup as saved,
    /// by `psf_studio_core::prepare::new_document`, which PSF Studio uses
    /// too. It gives the color pipeline the settings PSF Guard's typed
    /// default does.
    #[test]
    fn a_new_document_gives_the_pipeline_the_default_settings() {
        let roles = [
            StackColorRole::Luminance,
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ];
        let typed = document_from_processing("M 31", &default_processing(), &roles).unwrap();
        let mut shared = psf_studio_core::prepare::new_document("M 31", &roles).unwrap();
        let mut typed = typed;
        typed.use_starting_stretch();
        shared.name = typed.name.clone();
        assert_eq!(
            as_json(&processing_from_document(&shared).unwrap()),
            as_json(&processing_from_document(&typed).unwrap())
        );
    }

    #[test]
    fn the_default_setup_gives_the_pipeline_the_same_settings() {
        let processing = default_processing();
        let document = document_from_processing("Default", &processing, &SHO).unwrap();
        let back = processing_from_document(&document).unwrap();
        assert_eq!(as_json(&back), as_json(&processing));
    }

    /// Every field of the typed settings must be one the mapping places in a
    /// stage. A field added to `StackColorProcessing` later fails here until
    /// the mapping gives it a step.
    #[test]
    fn no_typed_setting_lands_in_other_settings() {
        let mut processing = default_processing();
        processing.emission = Some(Default::default());
        processing.narrowband = Some(Default::default());
        // One tool in a chain is enough to carry the setting through: each
        // tool is a step of its own, and a chain with none has no step.
        let chain = |provider: &str| {
            serde_json::from_value(json!({ "steps": [{ "provider": provider, "parameters": {} }] }))
                .unwrap()
        };
        processing.color_rc_astro = Some(chain("nxt"));
        processing
            .input_rc_astro
            .insert(StackColorRole::Ha, chain("bxt"));
        processing.input_deconvolutions.insert(
            StackColorRole::Oiii,
            seiza_deconvolution::DeconvolutionConfig::conservative(3.0),
        );
        processing.output_stretches = processing.input_stretches[&StackColorRole::Ha].clone();

        let document = document_from_processing("All", &processing, &SHO).unwrap();
        let other = document
            .stages()
            .iter()
            .flat_map(|stage| &stage.steps)
            .filter(|step| step.kind.name() == op::OTHER)
            .count();
        assert_eq!(other, 0);
        assert_eq!(
            document
                .layers()
                .iter()
                .filter(|layer| layer.source.is_adjustment())
                .count(),
            1
        );
        let back = processing_from_document(&document).unwrap();
        assert_eq!(as_json(&back), as_json(&processing));
    }

    /// A flux export needs exact weights. A setup with both would be saved,
    /// and then refused by every preview.
    #[test]
    fn continuum_subtraction_by_color_is_made_a_setup_without_a_flux_export() {
        let mut processing = default_processing();
        processing.emission = Some(Default::default());
        processing.emission.as_mut().unwrap().color = Some(Default::default());
        let by_color = document_from_processing("Stars", &processing, &SHO).unwrap();
        let back = processing_from_document(&by_color).unwrap();
        assert_eq!(as_json(&back), as_json(&processing));

        processing.emission.as_mut().unwrap().flux_calibration =
            Some(seiza_stacking::EmissionFluxCalibration {
                revision: "response-v1".into(),
                unit: "flux/pixel".into(),
                lines: vec!["ha".into()],
                sources: Vec::new(),
                narrowband_response: Vec::new(),
                continuum_coefficients: Vec::new(),
                residual_zero_levels: Vec::new(),
                reference_response: Vec::new(),
                residual_covariance: None,
            });
        let with_flux = document_from_processing("Flux", &processing, &SHO).unwrap();
        let refused = processing_from_document(&with_flux).unwrap_err();
        assert!(refused.to_string().contains("One scale"), "{refused}");
    }

    #[test]
    fn a_view_setup_is_refused() {
        let setup = ProcessingSetupRecord {
            name: "Sharp".into(),
            kind: ProcessingSetupKind::View,
            settings: json!({}),
            created_unix_seconds: 0,
            updated_unix_seconds: 0,
            other_fields: Default::default(),
        };
        assert!(matches!(
            document_from_setup(&setup, &SHO),
            Err(StudioError::Document(_))
        ));
    }

    #[test]
    fn settings_the_pipeline_refuses_are_refused() {
        let setup = ProcessingSetupRecord {
            name: "Broken".into(),
            kind: ProcessingSetupKind::Color,
            settings: json!({ "input_stretches": { "not_a_channel": [] } }),
            created_unix_seconds: 0,
            updated_unix_seconds: 0,
            other_fields: Default::default(),
        };
        assert!(document_from_setup(&setup, &SHO).is_err());
    }
}
