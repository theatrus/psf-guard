//! Frames in and out of a catalog: header-first imports from folders,
//! remote uploads, exports (including the outside stacking run and its
//! install), and AstroBin acquisition lists. It builds on the frames
//! crate's frame identity, and knows nothing of the server's routes or
//! state.

pub mod astrobin;
pub mod commands;
#[cfg(any(test, feature = "test-support"))]
pub mod frame_tests;
pub mod pixinsight;
pub mod remote_upload_response;
pub mod wbpp_output;
