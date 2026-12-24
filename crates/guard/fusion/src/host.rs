//! What fused projects need from the server, and what they keep in it.

use crate::job::{FuseWork, Known};
use crate::model::{FusedProjectId, FusedStackId};
use crate::store::{FusionError, FusionStore};
use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_guard_stack_preview::host::StackHost;
use psf_stacking::ids::DatabaseId;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The server, as fused projects see it.
pub trait FusionHost: StackHost {
    fn fusion(&self) -> &Fusion<Self>;
}

/// The fused projects of a server: their database, their files and the job
/// that fuses.
pub struct Fusion<H: FusionHost> {
    /// The folder with the fused stacks, in the cache folder.
    files: PathBuf,
    store: Mutex<Option<Arc<FusionStore>>>,
    pub(crate) jobs: CatalogJobs<FuseWork<H>>,
    /// What was found out about the rigs' stacks since the server started.
    pub(crate) known: Known,
}

impl<H: FusionHost> Fusion<H> {
    /// Fused projects whose files are in `cache_root`.
    pub fn new(cache_root: impl AsRef<Path>) -> Self {
        Self {
            files: psf_guard_core::server_files::fusion_files(cache_root.as_ref()),
            store: Mutex::default(),
            jobs: CatalogJobs::new(),
            known: Known::default(),
        }
    }

    /// The database at `path`, opened. `None` when there is none yet and
    /// `create` does not ask for it.
    fn open(&self, path: &Path, create: bool) -> Result<Option<Arc<FusionStore>>, FusionError> {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = &*store {
            return Ok(Some(Arc::clone(store)));
        }
        if !create && !path.is_file() {
            return Ok(None);
        }
        let opened = Arc::new(FusionStore::open(path)?);
        *store = Some(Arc::clone(&opened));
        Ok(Some(opened))
    }

    /// The folder with a project's files.
    pub fn folder(&self, project: FusedProjectId) -> PathBuf {
        self.files.join(project.to_string())
    }

    /// The files of one fused stack.
    pub(crate) fn stack_files(&self, project: FusedProjectId, stack: FusedStackId) -> StackFiles {
        StackFiles {
            fits: self.folder(project).join(format!("{stack}.fits")),
        }
    }

    /// The folder with every project's files.
    pub(crate) fn files(&self) -> &Path {
        &self.files
    }
}

/// The server's fusion database, if a fused project was ever saved.
pub(crate) fn existing<H: FusionHost>(state: &H) -> Result<Option<Arc<FusionStore>>, FusionError> {
    match state.registry_path() {
        Some(registry) => state
            .fusion()
            .open(&psf_guard_core::server_files::fusion_path(&registry), false),
        None => Ok(None),
    }
}

/// The server's fusion database, made when there is none yet.
pub(crate) fn store<H: FusionHost>(state: &H) -> Result<Arc<FusionStore>, FusionError> {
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

/// The files of a fused stack.
pub(crate) struct StackFiles {
    pub fits: PathBuf,
}

impl StackFiles {
    pub fn screen(&self) -> PathBuf {
        self.fits.with_extension("png")
    }

    pub fn original(&self) -> PathBuf {
        self.fits.with_extension("original.png")
    }

    pub fn remove(&self) {
        for path in [
            psf_stacking::stacking::maps::stack_maps_path_beside(&self.fits),
            self.screen(),
            self.original(),
            self.fits.clone(),
        ] {
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("Could not remove {}: {error}", path.display());
            }
        }
    }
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
