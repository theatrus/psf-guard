//! What fused projects need from the server, and what they keep in it.

use crate::catalog::FusedCatalog;
use crate::job::{FuseWork, Known};
use crate::model::{FusedProject, FusedProjectDraft, FusedProjectId};
use crate::store::{FusionError, FusionStore};
use psf_guard_core::config::StorageRoots;
use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_guard_stack_preview::catalog::{project_with_guid, StackCatalog};
use psf_guard_stack_preview::host::StackHost;
use psf_stacking::ids::{DatabaseId, ProjectId};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The server, as fused projects see it.
pub trait FusionHost: StackHost {
    fn fusion(&self) -> &Fusion<Self>;
}

/// The fused projects of a server: their database, their files and the job
/// that fuses.
pub struct Fusion<H: FusionHost> {
    roots: StorageRoots,
    opened: Mutex<Option<FusedProjects>>,
    pub(crate) jobs: CatalogJobs<FuseWork<H>>,
    /// What was found out about the rigs' stacks since the server started.
    pub(crate) known: Known,
}

/// The fusion database, and the catalog that lists its stacks. A change to
/// a project goes through here, so that the catalog follows it.
#[derive(Clone)]
pub(crate) struct FusedProjects {
    pub store: Arc<FusionStore>,
    pub catalog: Arc<FusedCatalog>,
}

impl FusedProjects {
    pub fn create(&self, draft: &FusedProjectDraft) -> Result<FusedProject, FusionError> {
        let project = self.store.create(draft)?;
        self.catalog.follow(&self.store)?;
        Ok(project)
    }

    pub fn update(
        &self,
        id: FusedProjectId,
        revision: u64,
        draft: &FusedProjectDraft,
    ) -> Result<FusedProject, FusionError> {
        let project = self.store.update(id, revision, draft)?;
        self.catalog.follow(&self.store)?;
        self.catalog
            .publish(&self.store, id)
            .map_err(FusionError::Catalog)?;
        Ok(project)
    }

    pub fn delete(&self, id: FusedProjectId) -> Result<(), FusionError> {
        let project = self.store.project(id)?;
        self.store.delete(id)?;
        self.catalog.follow(&self.store)?;
        self.catalog.forget(project.number);
        Ok(())
    }
}

impl<H: FusionHost> Fusion<H> {
    /// Fused projects whose files are below the server's storage folders.
    pub fn new(roots: impl Into<StorageRoots>) -> Self {
        Self {
            roots: roots.into(),
            opened: Mutex::default(),
            jobs: CatalogJobs::new(),
            known: Known::default(),
        }
    }

    /// The database at `path`, opened. `None` when there is none yet and
    /// `create` does not ask for it.
    fn open(&self, path: &Path, create: bool) -> Result<Option<FusedProjects>, FusionError> {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(projects) = &*opened {
            return Ok(Some(projects.clone()));
        }
        if !create && !path.is_file() {
            return Ok(None);
        }
        let projects = FusedProjects {
            store: Arc::new(FusionStore::open(path)?),
            catalog: Arc::new(FusedCatalog::new(&self.roots)?),
        };
        projects.catalog.follow(&projects.store)?;
        *opened = Some(projects.clone());
        Ok(Some(projects))
    }

    /// The folder with what a project's stacks were laid out on.
    pub(crate) fn folder(&self, project: FusedProjectId) -> PathBuf {
        self.folders().join(project.to_string())
    }

    /// The folder with a folder for each project.
    pub(crate) fn folders(&self) -> PathBuf {
        crate::catalog::stack_root(&self.roots)
    }
}

/// The server's fused projects, if one was ever saved.
pub(crate) fn projects<H: FusionHost>(state: &H) -> Result<Option<FusedProjects>, FusionError> {
    match state.registry_path() {
        Some(registry) => state
            .fusion()
            .open(&psf_guard_core::server_files::fusion_path(&registry), false),
        None => Ok(None),
    }
}

/// The server's fusion database, if a fused project was ever saved.
pub(crate) fn existing<H: FusionHost>(state: &H) -> Result<Option<Arc<FusionStore>>, FusionError> {
    Ok(projects(state)?.map(|projects| projects.store))
}

/// The server's fused projects, with a database made when there is none yet.
pub(crate) fn projects_to_change<H: FusionHost>(state: &H) -> Result<FusedProjects, FusionError> {
    let registry = state.registry_path().ok_or_else(|| {
        FusionError::Invalid(
            "This server was started without a database registry, which fused projects are kept \
             beside"
                .into(),
        )
    })?;
    let path = psf_guard_core::server_files::fusion_path(&registry);
    Ok(state
        .fusion()
        .open(&path, true)?
        .expect("an opened or created store"))
}

/// The fused projects as a catalog of finished stacks, for the server's
/// [`psf_guard_stack_preview::host::StackCatalogs::stacks_of`]. `None` when
/// no fused project was ever saved.
pub fn stacks<H: FusionHost>(state: &H) -> Option<Arc<dyn StackCatalog>> {
    match projects(state) {
        Ok(projects) => projects.map(|projects| projects.catalog as Arc<dyn StackCatalog>),
        Err(error) => {
            tracing::warn!("The fused stacks could not be listed: {error}");
            None
        }
    }
}

/// The projects of open databases that the fused project `id` is made of.
/// None when there is no such fused project.
pub fn members<H: FusionHost>(state: &H, id: &str) -> Vec<(DatabaseId, ProjectId)> {
    let Ok(id) = id.parse::<FusedProjectId>() else {
        return Vec::new();
    };
    let Ok(Some(store)) = existing(state) else {
        return Vec::new();
    };
    let Ok(project) = store.project(id) else {
        return Vec::new();
    };
    project
        .members
        .iter()
        .filter_map(|member| {
            let catalog = state.catalog(&member.catalog)?;
            let row = project_with_guid(&*catalog, &member.project).ok()??;
            Some((member.catalog.clone(), row))
        })
        .collect()
}

/// Follows a database whose registry id or name changed.
pub fn catalog_renamed<H: FusionHost>(
    state: &H,
    before: &DatabaseId,
    after: &DatabaseId,
    name: &str,
) {
    let followed = existing(state).and_then(|store| match store {
        Some(store) => store.catalog_renamed(before, after, name),
        None => Ok(()),
    });
    if let Err(error) = followed {
        tracing::error!(
            "Fused projects still list the database {before}, which is {after} now: {error}"
        );
    }
}
