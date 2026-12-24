//! The fused projects as a catalog that keeps finished stacks, so that color
//! previews, stack pages and PSF Studio read a fused stack as they read one
//! that a rig's catalog built.
//!
//! The catalog has a row for each fused project and target, in memory, made
//! from the fusion database whenever that changes. It has no frames, so
//! there is nothing to grade, calibrate or build. Its slug is
//! [`psf_guard_core::slug::FUSION`], which no database can have.

use crate::model::{FusedProject, FusedProjectId, FusedStack, FusedStackId, FusedTargetId};
use crate::store::{FusionError, FusionStore};
use psf_guard_api::error::AppError;
use psf_guard_core::catalog::{Catalog, CatalogStore};
use psf_guard_core::config::StorageRoots;
use psf_guard_core::exposure_groups::{
    save_settings, ProjectExposureGroupsCache, ProjectProcessingSettings,
};
use psf_guard_quality::astrometry::AstrometryEvidenceCache;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::made_elsewhere::{
    keep_project_stacks, OutsideFiles, OutsideStack, StackStore,
};
use psf_stacking::directory_tree::DirectoryTree;
use psf_stacking::ids::{DatabaseId, ProjectId, StackTarget};
use psf_stacking::models::AcquiredImage;
use psf_stacking::stacking::StackSkyOrientation;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The fused projects of a server, as stack previews see a catalog.
pub struct FusedCatalog {
    catalog: Catalog,
    evidence: Arc<AstrometryEvidenceCache>,
    solving: Arc<tokio::sync::Mutex<()>>,
    exposure_groups: Arc<Mutex<ProjectExposureGroupsCache>>,
    spatial_metrics: psf_guard_quality::spatial_scan::SharedSpatialStore,
    outside_run: psf_guard_stack_preview::wbpp_run::SharedWbppRun,
    publishing: Mutex<()>,
}

/// Where the fused stacks are kept below the storage folders.
pub(crate) fn stack_root(roots: &StorageRoots) -> PathBuf {
    roots.stacks.join(psf_guard_core::slug::FUSION)
}

impl FusedCatalog {
    /// A catalog without projects, whose files are below `roots`.
    pub(crate) fn new(roots: &StorageRoots) -> Result<Self, FusionError> {
        const IN_MEMORY: &str = ":memory:";
        let conn = rusqlite::Connection::open_in_memory()?;
        psf_stacking::ts_schema::apply_schema(&conn)
            .map_err(|error| FusionError::Catalog(format!("{error:#}")))?;
        let folder = |root: &Path| root.join(psf_guard_core::slug::FUSION);
        Ok(Self {
            catalog: Catalog {
                id: DatabaseId::from(psf_guard_core::slug::FUSION),
                name: "Fused projects".into(),
                database_path: IN_MEMORY.into(),
                image_dirs: Vec::new(),
                image_dir_paths: Vec::new(),
                cache_dir_path: folder(&roots.cache),
                stack_root: stack_root(roots),
                calibration_root: folder(&roots.calibration),
                studio_home: Default::default(),
                store: CatalogStore::new(conn, IN_MEMORY),
            },
            evidence: Arc::new(AstrometryEvidenceCache::new()),
            solving: Arc::default(),
            exposure_groups: Arc::default(),
            spatial_metrics: Arc::default(),
            outside_run: Arc::default(),
            publishing: Mutex::default(),
        })
    }

    /// Makes the rows those of the projects `store` has now.
    pub(crate) fn follow(&self, store: &FusionStore) -> Result<(), FusionError> {
        let written = self.catalog.write_blocking(|conn| {
            // Read while no other change is written, so the last one to
            // come here leaves the newest rows.
            let projects = store.projects()?;
            write_rows(conn, &projects)
        });
        // Its rows changed under the cache.
        *self
            .exposure_groups
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Default::default();
        written
    }

    /// The files of one fused stack.
    pub(crate) fn files(&self, stack: FusedStackId) -> OutsideFiles {
        stack_files(&self.catalog.stack_root, stack)
    }

    /// Lists a project's fused stacks for the pages and the color previews.
    /// A stack whose file is away is left out.
    pub(crate) fn publish(&self, store: &FusionStore, id: FusedProjectId) -> Result<(), String> {
        // One at a time, so that the last list written has the newest stacks.
        let _one_at_a_time = self
            .publishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let project = &store.project(id).map_err(|error| error.to_string())?;
        let stacks = store.stacks(id).map_err(|error| error.to_string())?;
        let listed: Vec<OutsideStack> = stacks
            .iter()
            .filter_map(|stack| self.listed(project, stack))
            .collect();
        keep_project_stacks(
            StackStore {
                stack_root: &self.catalog.stack_root,
                database_id: &self.catalog.id,
            },
            project.number,
            &listed,
        )
    }

    fn listed(&self, project: &FusedProject, stack: &FusedStack) -> Option<OutsideStack> {
        let (width, height, channels) = self.files(stack.id).size()?;
        Some(OutsideStack {
            job_id: job_id(stack.id),
            // A fused stack's file is written once.
            artifact_revision: stack.id.to_string(),
            target: project.stack_target(stack.target)?,
            target_name: project.target_name(stack.target).to_owned(),
            filter: stack.filter.clone(),
            channels,
            created_unix_seconds: stack.created_unix_seconds,
            accepted_frames: stack.sources.iter().map(|source| source.frames.len()).sum(),
            exposure_seconds: stack
                .sources
                .iter()
                .map(|source| source.exposure_seconds)
                .sum(),
            // Laid out on the sky, as a mosaic is: no frame has its grid.
            sky_orientation: Some(StackSkyOrientation::source_frame(
                width,
                height,
                psf_studio_core::calibration::MOSAIC_CANVAS,
            )),
        })
    }

    /// Takes a deleted project's stacks and color previews off the lists.
    /// The hourly cleanup removes their files. Call it once the project is out
    /// of the database, so that no list is written after this.
    pub(crate) fn forget(&self, project: ProjectId) {
        let _no_list_being_written = self
            .publishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        psf_guard_stack_preview::forget_project_stacks(&self.catalog, project);
    }
}

impl FusedProject {
    /// What stack previews call one of its targets, or the mosaic of them
    /// all.
    pub(crate) fn stack_target(&self, target: Option<FusedTargetId>) -> Option<StackTarget> {
        match target {
            None => Some(StackTarget::mosaic(self.number)),
            Some(id) => self
                .targets
                .iter()
                .find(|target| target.id == id)
                .map(|target| StackTarget::from(target.number)),
        }
    }

    /// The name of one of its targets, or of the mosaic of them all.
    pub(crate) fn target_name(&self, target: Option<FusedTargetId>) -> &str {
        target
            .and_then(|id| self.targets.iter().find(|target| target.id == id))
            .map_or(&self.name, |target| &target.name)
    }
}

/// The files of one fused stack, below the folder of them all.
pub(crate) fn stack_files(stack_root: impl AsRef<Path>, stack: FusedStackId) -> OutsideFiles {
    OutsideFiles::of(stack_root.as_ref(), &job_id(stack))
}

/// The name of a fused stack's folder, in the form a build's id has.
fn job_id(stack: FusedStackId) -> String {
    Sha256::digest(stack.0.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn write_rows(
    conn: &mut rusqlite::Connection,
    projects: &[FusedProject],
) -> Result<(), FusionError> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM target", [])?;
    tx.execute("DELETE FROM project", [])?;
    for project in projects {
        tx.execute(
            "INSERT INTO project(Id, profileId, name, isMosaic, guid) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                project.number,
                psf_guard_core::slug::FUSION,
                project.name,
                project.mosaic,
                project.id,
            ],
        )?;
        for target in &project.targets {
            tx.execute(
                "INSERT INTO target(Id, name, active, epochcode, projectid, guid)
                 VALUES(?1, ?2, 1, 2, ?3, ?4)",
                rusqlite::params![target.number, target.name, project.number, target.id],
            )?;
        }
    }
    tx.commit()?;
    // Without frames there are no exposure lengths to keep apart.
    for project in projects {
        save_settings(
            conn,
            project.number,
            ProjectProcessingSettings {
                split_exposure_groups: false,
                process_folder: None,
            },
        )
        .map_err(|error| FusionError::Catalog(error.message()))?;
    }
    Ok(())
}

impl StackCatalog for FusedCatalog {
    fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    fn astrometry_evidence(&self) -> &Arc<AstrometryEvidenceCache> {
        &self.evidence
    }
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.solving
    }
    fn quality_analysis_running(&self) -> bool {
        false
    }
    fn find_frame_file(
        &self,
        _image: &AcquiredImage,
        _target_name: &str,
        _filename: &str,
    ) -> Result<PathBuf, AppError> {
        Err(AppError::NotFound)
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<DirectoryTree>> {
        anyhow::bail!("Fused projects have no image folders")
    }
    fn exposure_groups_cache(&self) -> &Arc<Mutex<ProjectExposureGroupsCache>> {
        &self.exposure_groups
    }
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn wbpp_run(&self) -> &psf_guard_stack_preview::wbpp_run::SharedWbppRun {
        &self.outside_run
    }
    fn export_dir(&self) -> Option<&Path> {
        None
    }
    fn process_dir(&self) -> Option<&Path> {
        None
    }
}

#[cfg(test)]
mod tests;
