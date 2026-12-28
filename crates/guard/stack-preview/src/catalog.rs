//! What stack previews reach in one catalog beyond its [`Catalog`]: the
//! server's caches of its files, groups and measurements. The server's
//! `DatabaseContext` implements [`StackCatalog`] in `server/stack_host.rs`;
//! stack previews hold `Arc<dyn StackCatalog>` rather than the server's
//! whole context.
//!
//! [`Catalog`]: psf_guard_core::catalog::Catalog

use psf_stacking::ids::{ImageId, ProjectId};
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension};

/// One catalog, as stack previews see it.
pub trait StackCatalog: Send + Sync + 'static {
    /// The catalog's slug, name, file, folders and connection.
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog;
    /// The plate-solve results of the catalog's frames.
    fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache>;
    /// Held while the catalog's frames are plate solved.
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>>;
    /// Whether the catalog's quality analysis is running.
    fn quality_analysis_running(&self) -> bool;
    /// The file of frame `image`, found in the catalog's image folders.
    fn find_frame_file(
        &self,
        image: &psf_stacking::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, psf_guard_api::error::AppError>;
    /// The folders and files below the image folders, as last scanned.
    fn directory_tree(&self) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>>;
    /// The catalog's cache of exposure groups and nights, kept while the
    /// catalog is unchanged.
    fn exposure_groups_cache(
        &self,
    ) -> &Arc<std::sync::Mutex<psf_guard_core::exposure_groups::ProjectExposureGroupsCache>>;
    /// A project's exposure groups, from the catalog's cache while the
    /// catalog is unchanged.
    fn exposure_groups(
        &self,
        conn: &Connection,
        project_id: ProjectId,
        mosaic: bool,
    ) -> Result<
        Arc<psf_guard_core::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    > {
        psf_guard_core::exposure_groups::cached_groups(
            self.exposure_groups_cache(),
            conn,
            project_id,
            mosaic,
        )
    }
    /// A project's exposure groups, with each panel of a mosaic apart.
    fn project_exposure_groups(
        &self,
        conn: &Connection,
        project_id: ProjectId,
    ) -> Result<
        Arc<psf_guard_core::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    > {
        psf_guard_core::exposure_groups::cached_project_groups(
            self.exposure_groups_cache(),
            conn,
            project_id,
        )
    }
    /// The spatial metrics measured on the catalog's frames.
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore;
    /// The catalog's outside stacking run: its request and progress.
    fn wbpp_run(&self) -> &crate::wbpp_run::SharedWbppRun;
    /// The folder outside stacking runs export frames to, when Settings
    /// names one.
    fn export_dir(&self) -> Option<&std::path::Path>;
    /// The folder the masters of outside stacking runs are copied to, when
    /// Settings names one.
    fn process_dir(&self) -> Option<&std::path::Path>;
}

/// Implements [`StackCatalog`] for a type that holds a catalog, by
/// forwarding each method to the catalog `$catalog` returns.
macro_rules! forward_stack_catalog {
    ($(@generic $generic:ident,)? $ty:ty, $this:ident => $catalog:expr) => {
        impl$(<$generic: StackCatalog + ?Sized>)? StackCatalog for $ty {
            fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
                let $this = self;
                $catalog.catalog()
            }
            fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache> {
                let $this = self;
                $catalog.astrometry_evidence()
            }
            fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>> {
                let $this = self;
                $catalog.astrometry_solve_mutex()
            }
            fn quality_analysis_running(&self) -> bool {
                let $this = self;
                $catalog.quality_analysis_running()
            }
            fn find_frame_file(
                &self,
                image: &psf_stacking::models::AcquiredImage,
                target_name: &str,
                filename: &str,
            ) -> Result<PathBuf, psf_guard_api::error::AppError> {
                let $this = self;
                $catalog.find_frame_file(image, target_name, filename)
            }
            fn directory_tree(
                &self,
            ) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
                let $this = self;
                $catalog.directory_tree()
            }
            fn exposure_groups_cache(
                &self,
            ) -> &Arc<std::sync::Mutex<psf_guard_core::exposure_groups::ProjectExposureGroupsCache>> {
                let $this = self;
                $catalog.exposure_groups_cache()
            }
            fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
                let $this = self;
                $catalog.spatial_metrics()
            }
            fn wbpp_run(&self) -> &crate::wbpp_run::SharedWbppRun {
                let $this = self;
                $catalog.wbpp_run()
            }
            fn export_dir(&self) -> Option<&std::path::Path> {
                let $this = self;
                $catalog.export_dir()
            }
            fn process_dir(&self) -> Option<&std::path::Path> {
                let $this = self;
                $catalog.process_dir()
            }
        }
    };
}

forward_stack_catalog!(@generic T, Arc<T>, this => (**this));
forward_stack_catalog!(RouteCatalog, this => (*this.0));
forward_stack_catalog!(RouteStacks, this => (*this.0));

/// The file of frame `image_id` for plate solving, and its target's
/// coordinates when the catalog knows them.
pub async fn resolve_astrometry_input(
    ctx: &Arc<dyn StackCatalog>,
    image_id: ImageId,
) -> Result<(PathBuf, Option<(f64, f64)>), psf_guard_api::error::AppError> {
    let (image, file_only, target_name, expected_target) = ctx
        .catalog()
        .read(move |conn| {
            let (image, file_only, target_name) =
                psf_guard_core::image_artifacts::image_meta(conn, image_id)?;
            let expected_target = psf_guard_quality::acquisition_context::load(conn, &image)
                .map_err(psf_guard_api::error::AppError::db)?
                .expected_for_grading();
            Ok::<_, psf_guard_api::error::AppError>((
                image,
                file_only,
                target_name,
                expected_target,
            ))
        })
        .await?;
    let catalog = Arc::clone(ctx);
    let fits_path = tokio::task::spawn_blocking(move || {
        catalog.find_frame_file(&image, &target_name, &file_only)
    })
    .await
    .map_err(|error| {
        psf_guard_api::error::AppError::InternalError(format!(
            "FITS source resolution task failed: {error}"
        ))
    })??;
    Ok((fits_path, expected_target))
}

/// The catalog a stack-preview route names in its `{db_id}` path segment.
/// The route answers 404 when no open catalog has that slug, and 400 when
/// the route was mounted without a `{db_id}` segment.
pub struct RouteCatalog(pub Arc<dyn StackCatalog>);

impl RouteCatalog {
    /// The catalog, for work that outlives the request.
    pub fn stack_catalog(&self) -> Arc<dyn StackCatalog> {
        Arc::clone(&self.0)
    }
}

impl std::ops::Deref for RouteCatalog {
    type Target = dyn StackCatalog;
    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl<S> axum::extract::FromRequestParts<Arc<S>> for RouteCatalog
where
    S: super::host::StackCatalogs,
{
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        use axum::http::StatusCode;
        let db_id = psf_guard_core::route_database::database_id(parts, state).await?;
        state
            .catalog(&db_id)
            .map(RouteCatalog)
            .ok_or((StatusCode::NOT_FOUND, format!("unknown database: {db_id}")))
    }
}

/// What the `{db_id}` path segment of a route names, for a route that reads
/// or processes finished stacks: an open catalog, or the server's fused
/// projects ([`super::host::StackCatalogs::stacks_of`]). A route that reads
/// or changes frames, grades or plans takes [`RouteCatalog`] instead, so it
/// answers 404 for fused projects.
pub struct RouteStacks(pub Arc<dyn StackCatalog>);

impl RouteStacks {
    /// The catalog, for work that outlives the request.
    pub fn stack_catalog(&self) -> Arc<dyn StackCatalog> {
        Arc::clone(&self.0)
    }
}

impl std::ops::Deref for RouteStacks {
    type Target = dyn StackCatalog;
    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl<S> axum::extract::FromRequestParts<Arc<S>> for RouteStacks
where
    S: super::host::StackCatalogs,
{
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        use axum::http::StatusCode;
        let db_id = psf_guard_core::route_database::database_id(parts, state).await?;
        state
            .stacks_of(&db_id)
            .map(RouteStacks)
            .ok_or((StatusCode::NOT_FOUND, format!("unknown database: {db_id}")))
    }
}

/// A project's GUID. `None` when it has none, or when the catalog no longer
/// has the project.
pub fn project_guid(
    catalog: &dyn StackCatalog,
    project: ProjectId,
) -> Result<Option<String>, psf_guard_api::error::AppError> {
    catalog.catalog().read_blocking(|conn| {
        if !psf_stacking::ts_schema::has_column(conn, "project", "guid") {
            return Ok(None);
        }
        let guid: Option<Option<String>> = conn
            .query_row("SELECT guid FROM project WHERE Id = ?1", [project], |row| {
                row.get(0)
            })
            .optional()
            .map_err(psf_guard_api::error::AppError::db)?;
        Ok(guid.flatten().filter(|guid| !guid.trim().is_empty()))
    })
}

/// The project with this GUID. `None` when the catalog has none.
pub fn project_with_guid(
    catalog: &dyn StackCatalog,
    guid: &str,
) -> Result<Option<ProjectId>, psf_guard_api::error::AppError> {
    catalog.catalog().read_blocking(|conn| {
        if !psf_stacking::ts_schema::has_column(conn, "project", "guid") {
            return Ok(None);
        }
        conn.query_row(
            "SELECT Id FROM project WHERE guid = ?1 COLLATE NOCASE",
            [guid],
            |row| row.get(0),
        )
        .optional()
        .map_err(psf_guard_api::error::AppError::db)
    })
}
