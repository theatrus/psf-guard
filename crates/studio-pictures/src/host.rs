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

/// A Studio token minted when a person approves a PSF Studio connect.
#[derive(Debug, Clone)]
pub struct StudioToken {
    /// The secret, which PSF Studio keeps.
    pub token: String,
    pub username: String,
    /// The role of the account the token belongs to.
    pub role: psf_guard_core::auth_registry::AccessRole,
    pub expires_at: Option<i64>,
}

/// The server's sign-in, as connecting PSF Studio uses it.
pub trait StudioSignIn: Send + Sync + 'static {
    /// The connects waiting for approval, and link tickets.
    fn studio_connects(&self) -> &crate::connects::StudioConnects;
    /// Whether the server has user accounts. Without them PSF Studio
    /// connects without a code.
    fn has_sign_in(&self) -> bool;
    /// Spends one sign-in attempt. False when too many were spent lately;
    /// true on a server without user accounts.
    fn claim_sign_in_attempt(&self) -> bool;
    /// Mints a Studio token for `username`, named `label`, lasting `days`.
    /// Writes the account file, so it runs on a blocking thread.
    fn mint_studio_token(
        &self,
        username: &str,
        label: &str,
        days: u32,
    ) -> Result<StudioToken, psf_guard_api::error::AppError>;
    /// Revokes the Studio token whose secret is `secret`: 404 when no
    /// token has it. Writes the account file, so it runs on a blocking
    /// thread.
    fn revoke_studio_token(&self, secret: &str) -> Result<(), psf_guard_api::error::AppError>;
}

/// What the Studio folder routes need from a server: its Studio state,
/// storage folders and registry file, a person's-work guard and the
/// shutdown hold for the move.
pub trait StudioFolders:
    StudioHost
    + psf_guard_core::host::InteractiveWork
    + psf_guard_core::host::ServerRuntime
    + psf_guard_core::host::ServerSettings
{
    fn studio_state(&self) -> &crate::StudioState;
    /// The server's cache, stack and calibration folders, which a Studio
    /// folder may not overlap.
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots;
    /// Refuses unless this server lets people choose server folders.
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError>;
    /// The lock every edit of the registry file holds. Blocks, so it is
    /// taken only on a job's thread.
    fn lock_registry_file(&self) -> tokio::sync::MutexGuard<'_, ()>;
}
