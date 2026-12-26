//! Fused projects: one target's stacks from the catalogs of several rigs,
//! fused into one for each filter.
//!
//! A project belongs to one catalog, and a catalog may be a database that
//! N.I.N.A. also writes. A picture from several rigs belongs to none of
//! them, so fused projects are kept in a database of their own, beside the
//! registry ([`store::FusionStore`]). It has no frames, grades or
//! calibration files: those stay in the rigs' catalogs. See
//! `docs/design/multi-rig-views.md`, §4.10.

mod catalog;
pub mod host;
pub mod job;
pub mod matching;
pub mod model;
pub mod routes;
pub mod sky;
mod sources;
pub mod store;
pub mod together;
pub mod view;
