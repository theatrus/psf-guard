//! Finished pictures of projects. A person adds the picture they made of a
//! project, processed elsewhere or in PSF Studio, and the Sky shows it over
//! the project's stacks.
//!
//! A catalog may be a database that N.I.N.A. also writes, so the pictures
//! are kept beside the registry ([`store::PictureStore`]). A picture is of
//! one project: a rig's, or one fused from several rigs'. Nothing is
//! counted from it. Its place on the sky comes from its own stars, or from
//! a person who placed it by hand.

pub mod host;
pub mod job;
pub mod model;
mod read;
pub mod routes;
pub mod store;
pub mod view;
