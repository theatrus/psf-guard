//! Tests of frame identity and removals that run an import. They are here
//! because the frames crate does not depend on imports. The renamed-light
//! fixtures are public under `test-support` for the sync crate's and the
//! server's tests.

#[cfg(test)]
mod frame_derivatives;
#[cfg(test)]
mod reject_removal;
#[cfg_attr(not(test), allow(dead_code))]
pub mod renamed_lights;
