//! Serving the web app: the embedded page and files, the shared listener and the update notice.

pub mod embedded_static;
pub(crate) mod listener;
pub mod page_build;
pub mod static_file_service;
pub mod update_notice;
