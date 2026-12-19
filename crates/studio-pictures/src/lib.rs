//! PSF Studio pictures on a PSF Guard server: each catalog's picture
//! records, revisions and files (`studio_documents`), the folder that holds
//! them (`studio_home`), the saved processing setups (`processing_setups`)
//! and the browser's step defaults (`web_step_defaults`). It knows nothing
//! of the server's routes or state; what writing a picture needs from the
//! server is the `host::StudioHost` trait.

pub mod host;
pub mod processing_setups;
pub mod studio_documents;
pub mod studio_home;
pub mod web_step_defaults;
