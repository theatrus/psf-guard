//! A catalog's frames: how PSF Guard knows them (frame identity, renamed
//! lights, imported copies, repeated templates, files the catalog holds)
//! and how they leave (removals, the reject and calibration archives). It
//! knows nothing of the server's routes or state.

pub mod comet_targets;
pub mod commands;
pub mod error;
pub mod frame_derivatives;
pub mod imported_copies;
pub mod known_files;
pub mod remote_mappings;
pub mod renamed_lights;
pub mod template_repeats;
pub mod ts_guids;
