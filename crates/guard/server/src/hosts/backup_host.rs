//! The server state as the host the backup routes and runner use.

use crate::state::AppState;
use psf_guard_backup::job::{BackupHost, BackupManager, Backups};
use psf_guard_core::job_line::catalog::CatalogJobs;

impl BackupHost for AppState {
    fn backups(&self) -> &BackupManager {
        &self.jobs.backups
    }

    fn backup_runner(&self) -> &CatalogJobs<Backups<Self>> {
        &self.jobs.catalogs.backups
    }

    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots {
        &self.storage_roots
    }
}
