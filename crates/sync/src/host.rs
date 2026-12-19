//! What the sync routes need from the server that mounts them.

use std::sync::Arc;

use psf_guard_api::error::AppError;
use psf_guard_core::db_registry::DbEntry;
use psf_guard_core::host::ServerSettings;

/// The server's remote-client records and open catalogs, as pairing and
/// remote sync use them. The registry file and its lock come from core's
/// `ServerSettings`.
pub trait SyncHost: ServerSettings {
    /// A catalog opened from its registry entry and not yet in use.
    type Opened: Send;

    /// The pairing codes waiting to be used.
    fn pairing(&self) -> &crate::pairing::PairingStore;
    /// The record of what remote clients did.
    fn remote_audit(&self) -> &crate::remote_audit::RemoteAuditLog;
    /// Whether a catalog with this slug is open.
    fn database_is_open(&self, id: &str) -> bool;
    /// Opens a catalog from its registry entry without putting it in use,
    /// so a caller can save the registry only once the catalog opened.
    fn open_database(&self, entry: &DbEntry) -> Result<Self::Opened, AppError>;
    /// Puts an opened catalog in use in place of the one with its slug.
    fn use_database(self: &Arc<Self>, opened: Self::Opened);
}
