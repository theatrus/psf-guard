//! What stack previews read from one catalog, and the server work they
//! start on it. The server's `DatabaseContext` implements [`StackCatalog`]
//! in `server/stack_host.rs`; stack previews hold `Arc<dyn StackCatalog>`
//! rather than the server's whole context.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

/// One catalog, as stack previews see it.
pub trait StackCatalog: Send + Sync + 'static {
    /// The catalog's slug, which URLs and cache keys carry.
    fn id(&self) -> &str;
    /// The name people gave the catalog.
    fn name(&self) -> &str;
    /// The path of the catalog's database file.
    fn database_path(&self) -> &str;
    /// The catalog's connection, reopened first when the file was replaced.
    fn db(&self) -> Arc<Mutex<Connection>>;
    /// The folder stacks and their processing are kept in.
    fn stack_root(&self) -> &Path;
    /// The folder per-image results are kept in.
    fn cache_dir_path(&self) -> &Path;
    /// The folder calibration masters are kept in.
    fn calibration_root(&self) -> &Path;
    /// The image folders, as configured.
    fn image_dirs(&self) -> &[String];
    /// The image folders, resolved.
    fn image_dir_paths(&self) -> &[PathBuf];
    /// Where the catalog's Studio pictures are kept.
    fn studio_home(&self) -> &crate::server::studio_home::StudioHome;
    /// The plate-solve results of the catalog's frames.
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache>;
    /// Held while the catalog's frames are plate solved.
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>>;
    /// Whether the catalog's quality analysis is running.
    fn quality_analysis_running(&self) -> bool;
    /// The file of frame `image`, found in the catalog's image folders.
    fn find_frame_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, psf_guard_api::error::AppError>;
    /// The folders and files below the image folders, as last scanned.
    fn directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>>;
    /// A project's exposure groups, from the catalog's cache while the
    /// catalog is unchanged.
    fn exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
        mosaic: bool,
    ) -> Result<
        Arc<crate::server::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    >;
    /// A project's exposure groups, with each panel of a mosaic apart.
    fn project_exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
    ) -> Result<
        Arc<crate::server::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    >;
    /// The spatial metrics measured on the catalog's frames.
    fn spatial_metrics(&self) -> &crate::server::spatial_scan::SharedSpatialStore;
    /// The WBPP run under way in the catalog, with its process id.
    fn running_wbpp_request(
        &self,
    ) -> Option<(crate::server::wbpp_run::StartWbppRunRequest, Option<u32>)>;
}

/// Implements [`StackCatalog`] for a type that holds a catalog, by
/// forwarding each method to the catalog `$catalog` returns.
macro_rules! forward_stack_catalog {
    ($(@generic $generic:ident,)? $ty:ty, $this:ident => $catalog:expr) => {
        impl$(<$generic: StackCatalog + ?Sized>)? StackCatalog for $ty {
            fn id(&self) -> &str {
                let $this = self;
                $catalog.id()
            }
            fn name(&self) -> &str {
                let $this = self;
                $catalog.name()
            }
            fn database_path(&self) -> &str {
                let $this = self;
                $catalog.database_path()
            }
            fn db(&self) -> Arc<Mutex<Connection>> {
                let $this = self;
                $catalog.db()
            }
            fn stack_root(&self) -> &Path {
                let $this = self;
                $catalog.stack_root()
            }
            fn cache_dir_path(&self) -> &Path {
                let $this = self;
                $catalog.cache_dir_path()
            }
            fn calibration_root(&self) -> &Path {
                let $this = self;
                $catalog.calibration_root()
            }
            fn image_dirs(&self) -> &[String] {
                let $this = self;
                $catalog.image_dirs()
            }
            fn image_dir_paths(&self) -> &[PathBuf] {
                let $this = self;
                $catalog.image_dir_paths()
            }
            fn studio_home(&self) -> &crate::server::studio_home::StudioHome {
                let $this = self;
                $catalog.studio_home()
            }
            fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache> {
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
                image: &crate::models::AcquiredImage,
                target_name: &str,
                filename: &str,
            ) -> Result<PathBuf, psf_guard_api::error::AppError> {
                let $this = self;
                $catalog.find_frame_file(image, target_name, filename)
            }
            fn directory_tree(
                &self,
            ) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>> {
                let $this = self;
                $catalog.directory_tree()
            }
            fn exposure_groups(
                &self,
                conn: &Connection,
                project_id: i32,
                mosaic: bool,
            ) -> Result<
                Arc<crate::server::exposure_groups::ProjectExposureGroups>,
                psf_guard_api::error::AppError,
            > {
                let $this = self;
                $catalog.exposure_groups(conn, project_id, mosaic)
            }
            fn project_exposure_groups(
                &self,
                conn: &Connection,
                project_id: i32,
            ) -> Result<
                Arc<crate::server::exposure_groups::ProjectExposureGroups>,
                psf_guard_api::error::AppError,
            > {
                let $this = self;
                $catalog.project_exposure_groups(conn, project_id)
            }
            fn spatial_metrics(&self) -> &crate::server::spatial_scan::SharedSpatialStore {
                let $this = self;
                $catalog.spatial_metrics()
            }
            fn running_wbpp_request(
                &self,
            ) -> Option<(crate::server::wbpp_run::StartWbppRunRequest, Option<u32>)> {
                let $this = self;
                $catalog.running_wbpp_request()
            }
        }
    };
}

forward_stack_catalog!(@generic T, Arc<T>, this => (**this));
forward_stack_catalog!(crate::server::extract::DbContext, this => (*this.0));
