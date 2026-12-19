//! The calibration catalog's server work: the health of each project's
//! calibration ([`health`]), grading the library's frames ([`quality`]) and
//! the sessions, masters and flat groups each project's lights use
//! ([`scope`]). The server supplies what the work needs through
//! [`host::CalibrationHost`].

pub mod flat_measure;
pub mod health;
pub mod host;
pub mod quality;
pub mod scope;

#[cfg(any(test, feature = "test-support"))]
pub mod test_host;
#[cfg(any(test, feature = "test-support"))]
pub mod test_library;
