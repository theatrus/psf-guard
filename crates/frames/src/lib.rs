//! A catalog's frames: how they come in (imports and remote uploads), how
//! PSF Guard knows them (frame identity, renamed lights, imported copies,
//! repeated templates), how they leave (removals and the reject archive)
//! and how they are exported, including the outside stacking run. It
//! knows nothing of the server's routes or state.

pub mod astrobin;
pub mod comet_targets;
pub mod commands;
pub mod frame_derivatives;
pub mod imported_copies;
pub mod known_files;
pub mod pixinsight;
pub mod remote_mappings;
pub mod remote_upload_response;
pub mod renamed_lights;
pub mod template_repeats;
pub mod ts_guids;
pub mod wbpp_output;
