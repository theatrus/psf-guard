//! The server's scoring defaults: how hard each kind of event evidence hits
//! a frame's quality score, and the absolute reject limits. One copy for the
//! whole server, kept in the registry and edited in Settings › Review or with
//! the Scoring control's Save as default. Every view's scoring starts from
//! it, and every automatic stack build scores with it, so a refreshed stack
//! records the scoring the page compares it with.
//!
//! Before this copy existed, each person's browser or user preferences kept
//! the defaults. A page that finds the copy never stored saves the person's
//! own values once (see `useScoringDefaultsMigration` in the frontend).

use axum::{
    extract::{Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::DbRegistry;
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::update_registry;
use psf_guard_core::scoring_defaults::{checked, configure, current, usable};
use psf_guard_stack_preview::automatic::RefreshReason;
use psf_guard_stack_preview::host::StackHost;
use psf_stacking::stacking::StackScoringSettings;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One save at a time, from its registry write to the value in force, so
/// two saves at once cannot leave the server using one and the registry
/// holding the other.
static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "ScoringDefaultsSettings")]
pub struct ScoringDefaultsResponse {
    /// What every view starts from and automatic builds use now.
    pub scoring: StackScoringSettings,
    /// PSF Guard's own values, which Reset goes back to.
    pub builtin: StackScoringSettings,
    /// Whether the server holds a copy. Until it does, `scoring` is the
    /// built-in values and a page may save the person's earlier defaults.
    pub stored: bool,
}

fn response(scoring: Option<StackScoringSettings>, stored: bool) -> ScoringDefaultsResponse {
    ScoringDefaultsResponse {
        scoring: scoring.unwrap_or_default(),
        builtin: StackScoringSettings::default(),
        stored,
    }
}

/// GET /api/settings/scoring
pub async fn get_scoring_defaults<H: StackHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<ScoringDefaultsResponse>>, AppError> {
    // A server without a persistent registry has nothing to save to, so a
    // page there never tries to copy its own values over.
    let body = match require_registry_path(&state) {
        Ok(path) => {
            let stored = DbRegistry::load_or_init(&path)
                .map_err(|error| AppError::InternalError(error.to_string()))?
                .scoring;
            response(stored.and_then(usable), stored.is_some())
        }
        Err(_) => response(Some(current()), true),
    };
    Ok(Json(ApiResponse::success(body)))
}

#[derive(Debug, Default, Deserialize)]
pub struct UpdateScoringQuery {
    /// Save only when the server holds no copy yet, as the page's one-time
    /// copy of a person's earlier defaults does; otherwise the stored copy
    /// stays and comes back. The first editor's page decides.
    #[serde(default)]
    pub only_if_unstored: bool,
}

/// PUT /api/settings/scoring
///
/// Applies to every view from its next load and to automatic builds from
/// now on. When the values change and automatic previews are on, every
/// database's projects refresh, so their cards are built with the new
/// scoring.
pub async fn update_scoring_defaults<H: StackHost>(
    State(state): State<Arc<H>>,
    Query(query): Query<UpdateScoringQuery>,
    Json(request): Json<StackScoringSettings>,
) -> Result<Json<ApiResponse<ScoringDefaultsResponse>>, AppError> {
    let scoring = checked(request).map_err(AppError::BadRequest)?;
    let _saving = SAVING.lock().await;
    let outcome = update_registry(&state, |registry| {
        let previous = registry.scoring;
        if query.only_if_unstored && previous.is_some() {
            return Ok(Err(previous.and_then(usable)));
        }
        registry.scoring = Some(scoring);
        Ok(Ok(previous.and_then(usable).unwrap_or_default()))
    })
    .await?;
    let previous = match outcome {
        Ok(previous) => previous,
        // A copy was stored first: it stays, and the page adopts it.
        Err(stored) => return Ok(Json(ApiResponse::success(response(stored, true)))),
    };
    configure(Some(&scoring));
    if previous != scoring {
        for ctx in state.all_databases() {
            state
                .auto_stacks()
                .touch_database(&ctx.catalog().id, RefreshReason::Scoring);
        }
    }
    Ok(Json(ApiResponse::success(response(Some(scoring), true))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_core::user_preferences::MAX_HFR_REJECT_LIMIT;

    #[test]
    fn the_built_in_values_pass_and_a_penalty_is_put_on_its_step() {
        let builtin = StackScoringSettings::default();
        assert_eq!(checked(builtin), Ok(builtin));
        let noisy = StackScoringSettings {
            penalty_satellite: 0.1 + 0.2,
            hfr_reject_above: Some(4.5),
            star_count_reject_below: Some(50.0),
            ..builtin
        };
        let stored = checked(noisy).unwrap();
        assert_eq!(stored.penalty_satellite, 0.3);
        let off = checked(StackScoringSettings {
            penalty_pointing: -0.0,
            ..builtin
        })
        .unwrap();
        assert_eq!(off.penalty_pointing.to_bits(), 0.0f64.to_bits());
        assert_eq!(stored.hfr_reject_above, Some(4.5));
        assert_eq!(stored.star_count_reject_below, Some(50.0));
    }

    #[test]
    fn the_star_source_is_kept_and_stays_out_of_settings_at_its_default() {
        use psf_guard_quality::sequence_analysis::StarSource;
        let builtin = StackScoringSettings::default();
        let capture = StackScoringSettings {
            star_source: StarSource::Capture,
            ..builtin
        };
        assert_eq!(checked(capture).unwrap().star_source, StarSource::Capture);
        // Settings recorded before the source existed read and compare as
        // they did: the default is not written, and its absence reads as it.
        let json = serde_json::to_value(builtin).unwrap();
        assert!(json.get("star_source").is_none());
        assert_eq!(
            serde_json::from_value::<StackScoringSettings>(json).unwrap(),
            builtin
        );
        let json = serde_json::to_value(capture).unwrap();
        assert_eq!(json["star_source"], "capture");
    }

    #[test]
    fn values_the_scoring_control_cannot_set_are_refused() {
        let builtin = StackScoringSettings::default();
        for refused in [
            StackScoringSettings {
                penalty_pointing: 2.5,
                ..builtin
            },
            StackScoringSettings {
                penalty_temporal: 0.25,
                ..builtin
            },
            StackScoringSettings {
                penalty_star_loss: f64::NAN,
                ..builtin
            },
            StackScoringSettings {
                hfr_reject_above: Some(0.0),
                ..builtin
            },
            StackScoringSettings {
                hfr_reject_above: Some(MAX_HFR_REJECT_LIMIT + 1.0),
                ..builtin
            },
            StackScoringSettings {
                star_count_reject_below: Some(12.5),
                ..builtin
            },
            StackScoringSettings {
                star_count_reject_below: Some(0.0),
                ..builtin
            },
        ] {
            assert!(checked(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_hand_edited_registry_value_is_not_used() {
        let edited = StackScoringSettings {
            penalty_satellite: 5.0,
            ..StackScoringSettings::default()
        };
        assert_eq!(usable(edited), None);
        let saved = StackScoringSettings {
            penalty_satellite: 0.5,
            ..StackScoringSettings::default()
        };
        assert_eq!(usable(saved), Some(saved));
    }

    #[test]
    fn a_registry_without_a_copy_reads_as_the_built_in_values_not_stored() {
        let body = response(None, false);
        assert_eq!(body.scoring, StackScoringSettings::default());
        assert!(!body.stored);
    }
}
