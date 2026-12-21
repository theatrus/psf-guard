//! Serving the web app: the embedded page and files, the shared listener and
//! the update notice. The build script builds the React app that
//! `embedded_static` embeds.

pub mod embedded_static;
pub mod listener;
pub mod page_build;
pub mod static_file_service;
pub mod update_notice;
