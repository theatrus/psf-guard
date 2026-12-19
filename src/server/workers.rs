//! Workers: the board, this server's own worker and the license checks
//! are in `psf_guard_workers::workers`; the server adds their routes.

pub use psf_guard_workers::workers::*;

pub mod routes;
