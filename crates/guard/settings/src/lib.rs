//! The server settings a person saves in Settings, and their routes under
//! `/api`: stacking and workers, storage folders and limits, export,
//! scoring defaults, star detection, processing and processing setups.
//! Each module asks the server for what it uses through a small host trait;
//! the server implements them in `server/src/hosts/settings_host.rs`.

pub mod export;
pub mod processing;
pub mod processing_setups;
pub mod scoring_defaults;
pub mod stack;
pub mod star_detection;
pub mod storage;

use std::sync::Arc;

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
    Router,
};

/// Routes under `/api`.
pub fn routes<H>() -> Router<Arc<H>>
where
    H: stack::WorkerSettingsHost
        + storage::StorageHost
        + processing::ProcessingHost
        + processing_setups::SetupsHost,
{
    Router::new()
        .route(
            "/settings/export",
            get(export::get_export_settings::<H>).put(export::update_export_settings::<H>),
        )
        .route(
            "/settings/stacking",
            get(stack::get_stack_settings::<H>).put(stack::update_stack_settings::<H>),
        )
        .route(
            "/settings/workers",
            get(stack::get_worker_settings::<H>).put(stack::update_worker_settings::<H>),
        )
        .route(
            "/settings/storage",
            get(storage::get_storage_settings::<H>).put(storage::update_storage_settings::<H>),
        )
        .route(
            "/settings/storage/folders",
            put(storage::update_storage_folders::<H>),
        )
        .route(
            "/settings/star-detection",
            get(star_detection::get_star_detection_settings::<H>)
                .put(star_detection::update_star_detection_settings::<H>),
        )
        .route(
            "/settings/star-detection/rigs/{rig_uuid}",
            put(star_detection::update_rig_star_detection_settings::<H>)
                .delete(star_detection::delete_rig_star_detection_settings::<H>),
        )
        .route(
            "/settings/star-detection/profiles/import",
            post(star_detection::import_profile::<H>).layer(DefaultBodyLimit::max(
                psf_guard_quality::star_detection::nina_profile::MAX_PROFILE_BYTES + 1024,
            )),
        )
        .route(
            "/settings/star-detection/profiles/{profile_id}/manual",
            put(star_detection::update_profile_manual::<H>)
                .delete(star_detection::delete_profile_manual::<H>),
        )
        .route(
            "/settings/star-detection/profiles/{profile_id}/records/{record_id}",
            delete(star_detection::delete_profile_record::<H>),
        )
        .route(
            "/settings/processing",
            get(processing::get::<H>).put(processing::update::<H>),
        )
        .route(
            "/settings/scoring",
            get(scoring_defaults::get_scoring_defaults::<H>)
                .put(scoring_defaults::update_scoring_defaults::<H>),
        )
        .route(
            "/settings/stacking/method",
            get(stack::get_stack_method::<H>).put(stack::update_stack_method::<H>),
        )
        .route(
            "/settings/stacking/gpu",
            get(stack::get_stack_gpu::<H>).put(stack::update_stack_gpu::<H>),
        )
        .route(
            "/settings/stacking/telescopes",
            get(stack::get_stack_telescopes::<H>).put(stack::update_stack_telescopes::<H>),
        )
        .route(
            "/processing-setups",
            get(processing_setups::list_setups::<H>).post(processing_setups::save_setup::<H>),
        )
        .route(
            "/processing-setups/import",
            post(processing_setups::import_setups::<H>),
        )
        .route(
            "/processing-setups/{name}",
            delete(processing_setups::delete_setup::<H>),
        )
        .route(
            "/processing-setups/{name}/default",
            put(processing_setups::mark_default_setup::<H>)
                .delete(processing_setups::clear_default_setup::<H>),
        )
}
