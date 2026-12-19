//! The evidence PSF Guard grades by: star detection and PSF fits,
//! photometry, spatial screening, astrometry, satellite trails and the
//! sequence analysis that scores each frame. It reads frames and Target
//! Scheduler rows through `psf-stacking` and `psf-studio-core`, and knows
//! nothing of catalogs, servers or jobs.

pub mod acquisition_context;
pub mod astrometry;
pub mod frame_stars;
pub mod grading;
pub mod image_analysis;
pub mod nina_metadata;
pub mod photometry;
pub mod quality_merge;
pub mod satellites;
pub mod sequence_analysis;
pub mod spatial_analysis;
pub mod spatial_scan;
pub mod star_detection;
pub mod zero_point;
