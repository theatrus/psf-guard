//! The server state as the host traits the auth, backup, installs, settings,
//! stack-preview, worker, Director and MCP crates call.

pub(crate) mod auth_host;
pub(crate) mod backup_host;
mod database_management;
pub(crate) mod director_host;
pub(crate) mod install_host;
pub(crate) mod mcp_host;
pub(crate) mod settings_host;
pub(crate) mod stack_host;
pub(crate) mod worker_host;
