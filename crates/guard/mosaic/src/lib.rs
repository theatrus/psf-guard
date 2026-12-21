//! A Target Scheduler project's mosaic panels. The Library shows a mosaic's
//! targets together, Stacks integrates them on one canvas, and the planner
//! takes the same grid in when it imports a project.
//!
//! `scope` reads a project's panels, from the Director's records when it
//! activated the project, else from `grid`, which finds the grid the
//! targets' coordinates and rotation form.

pub mod grid;
pub mod scope;
