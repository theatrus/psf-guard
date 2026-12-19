//! One catalog's own state and the work that reads it. The server keeps a
//! `DatabaseContext` for each database it opens, built from these parts:
//! what the catalog knows about its files ([`files`]), finding a frame's
//! file ([`frame_files`]) and the sizes of its frames, for thumbnails
//! ([`frame_shapes`]). The sky coverage map
//! ([`sky_coverage`]) and fixing a target's position from its frames'
//! solves ([`target_position`]) read a catalog through the stack-preview
//! crate's `StackCatalog`.

pub mod files;
pub mod frame_files;
pub mod frame_shapes;
pub mod sky_coverage;
pub mod target_position;
