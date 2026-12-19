//! A catalog's frames: how they come in (imports), how PSF Guard knows them
//! (frame identity, renamed lights, imported copies, repeated templates),
//! how they go between catalogs (Target Scheduler sync, remote upload),
//! how they leave (removals, the reject archive) and how they are exported,
//! including the outside stacking run. It knows nothing of the server's
//! routes or state.

pub mod astrobin;
pub mod comet_targets;
pub mod commands;
pub mod frame_derivatives;
pub mod imported_copies;
pub mod known_files;
pub mod pixinsight;
pub mod remote_audit;
pub mod remote_mappings;
pub mod remote_upload_response;
pub mod renamed_lights;
pub mod scheduler_sync;
pub mod sync_plugin;
pub mod sync_sequence;
pub mod template_repeats;
pub mod ts_guids;
pub mod ts_sync;
pub mod wbpp_output;
