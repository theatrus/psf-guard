//! The catalog's routes. Each takes the catalog in the route's `{db_id}`
//! segment as a [`crate::organized::RouteCatalog`].

pub mod annotated;
pub mod cache;
pub mod image_files;
pub mod newest_lights;
pub mod sequence;
