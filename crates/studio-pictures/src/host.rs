//! What writing Studio pictures needs from the server that keeps them.

/// The server, as code that writes Studio pictures sees it.
pub trait StudioHost: Send + Sync + 'static {
    /// Held while a Studio picture is written, so writes do not overlap.
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()>;
    /// Refuses a Studio write in a database whose Studio folder is moving.
    fn refuse_studio_write_during_move(
        &self,
        database: &str,
    ) -> Result<(), psf_guard_api::error::AppError>;
    /// The folder a database's Studio pictures are kept in, checked.
    fn studio_folder(
        &self,
        database: &str,
        home: &psf_guard_core::catalog::StudioHome,
    ) -> Result<std::path::PathBuf, psf_guard_api::error::AppError>;
    /// The Studio folder Settings chose for the open catalog with slug
    /// `database`; `None` when no open catalog has that slug.
    fn studio_home(&self, database: &str) -> Option<psf_guard_core::catalog::StudioHome>;
    /// Deletes what the server prepared and rendered of a deleted picture.
    /// Runs on a blocking thread.
    fn forget_studio_renders(&self, database: &str, document_id: &str);
}
