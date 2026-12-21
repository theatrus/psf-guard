//! Sync between catalogs: Target Scheduler sync, the plugin's sync
//! records, the planning push, remote audits and the `sync` command. It
//! builds on the frames crate's frame identity and removals, and knows
//! nothing of the server's routes or state.

pub mod bundle;
pub mod client;
pub mod commands;
pub mod database_sync;
pub mod flat_history;
#[cfg(test)]
mod frame_tests;
pub mod host;
pub mod pairing;
pub mod peers;
pub mod previews;
pub mod remote_audit;
pub mod remote_sync;
pub mod remote_upload;
pub mod remote_upload_layout;
pub mod remote_upload_settings;
pub mod rig_plugins;
pub mod route_catalog;
pub mod scheduler_sync;
pub mod scheduler_sync_run;
pub mod sync_plugin;
pub mod sync_sequence;
pub mod ts_sync;
pub mod ts_sync_run;
