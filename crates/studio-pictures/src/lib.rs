//! PSF Studio pictures on a PSF Guard server: each catalog's picture
//! records, revisions and files (`studio_documents`), the folder that holds
//! them (`studio_home`), the saved processing setups (`processing_setups`)
//! and the browser's step defaults (`web_step_defaults`). It knows nothing
//! of the server's routes or state; what writing a picture needs from the
//! server is the `host::StudioHost` trait.

pub mod connect_routes;
pub mod connects;
pub mod document_routes;
pub mod folder_routes;
pub mod home_moves;
pub mod host;
pub mod processing_setups;
pub mod studio_documents;
pub mod studio_home;
pub mod web_step_defaults;

/// What a server keeps for PSF Studio: connects waiting for approval,
/// moves of Studio folders, and the lock that keeps picture writes one at
/// a time.
#[derive(Default)]
pub struct StudioState {
    /// PSF Studio connects waiting for approval, and link tickets.
    pub connects: connects::StudioConnects,
    /// Saves of Studio pictures, one at a time.
    pub documents_write: std::sync::Mutex<()>,
    /// Moves of a database's Studio files to another folder, while they
    /// run.
    pub home_moves: home_moves::StudioHomeMoves,
}
