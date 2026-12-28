//! What finished pictures need from the server, and what they keep in it.

use crate::job::PlaceWork;
use crate::model::ProjectKey;
use crate::store::PictureStore;
use psf_guard_api::error::AppError;
use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_guard_stack_preview::host::StackHost;
use psf_stacking::ids::{DatabaseId, ProjectId};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, PoisonError};

/// The server, as finished pictures see it.
pub trait PictureHost: StackHost {
    fn finished_pictures(&self) -> &FinishedPictures<Self>;
    /// The projects of open databases that the fused project with this GUID
    /// is made of.
    fn fused_from(&self, project: &str) -> Vec<ProjectRow>;
}

/// A project by its row in an open catalog.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "FinishedPictureProject")]
pub struct ProjectRow {
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
}

/// The finished pictures of a server: their files and the job that finds
/// their places.
pub struct FinishedPictures<H: PictureHost> {
    /// Opened beside the registry the server has now.
    store: Mutex<Option<Arc<PictureStore>>>,
    pub(crate) jobs: CatalogJobs<PlaceWork<H>>,
}

impl<H: PictureHost> Default for FinishedPictures<H> {
    fn default() -> Self {
        Self {
            store: Mutex::default(),
            jobs: CatalogJobs::new(),
        }
    }
}

/// The server's finished pictures. `None` when it was started without a
/// registry, which they are kept beside.
pub(crate) fn existing<H: PictureHost>(state: &H) -> Option<Arc<PictureStore>> {
    let root = psf_guard_core::server_files::finished_pictures_path(&state.registry_path()?);
    let mut store = state
        .finished_pictures()
        .store
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Some(match &*store {
        Some(store) if store.root() == root => Arc::clone(store),
        _ => Arc::clone(store.insert(Arc::new(PictureStore::at(root)))),
    })
}

/// [`existing`], or why nothing can be kept.
pub(crate) fn store<H: PictureHost>(state: &H) -> Result<Arc<PictureStore>, AppError> {
    existing(state).ok_or_else(|| {
        AppError::BadRequest(
            "This server was started without a database registry, which finished pictures are \
             kept beside"
                .into(),
        )
    })
}

/// Follows a database whose registry id changed.
pub fn catalog_renamed<H: PictureHost>(state: &H, before: &DatabaseId, after: &DatabaseId) {
    let Some(store) = existing(state) else {
        return;
    };
    if let Err(error) = store.catalog_renamed(before, after) {
        tracing::error!(
            "Finished pictures still belong to the database {before}, which is {after} now: \
             {error}"
        );
    }
}

/// Follows a project that was merged into another of its database. Both are
/// given by their GUIDs.
pub fn project_merged<H: PictureHost>(state: &H, catalog: &DatabaseId, from: &str, into: &str) {
    let Some(store) = existing(state) else {
        return;
    };
    let key = |project: &str| ProjectKey {
        catalog: catalog.clone(),
        project: project.to_owned(),
    };
    if let Err(error) = store.project_merged(&key(from), &key(into)) {
        tracing::error!("Finished pictures still belong to a project that was merged: {error}");
    }
}
