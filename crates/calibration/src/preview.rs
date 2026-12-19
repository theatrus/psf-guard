//! Calibration pictures the server's preview queue draws. A route never
//! draws one: it asks the server for the picture's status, which queues it
//! when it is not drawn yet, and answers 202 until it is ready.

use std::path::{Path, PathBuf};

/// A calibration picture to draw, and where it is kept.
#[derive(Debug, Clone)]
pub struct CalibrationPreview {
    /// The file the picture is drawn from. The server draws the picture
    /// again when this file changes.
    pub fits_path: PathBuf,
    /// Where the drawn picture is kept, as PNG.
    pub cache_path: PathBuf,
    pub picture: CalibrationPicture,
}

/// What a calibration picture shows.
#[derive(Debug, Clone)]
pub enum CalibrationPicture {
    /// One flat session divided by another, from their cached responses.
    FlatRatio(Box<crate::flat_groups::RatioSpec>),
}

impl CalibrationPicture {
    /// Draw the picture from `source` into `output`, as PNG.
    pub fn draw(&self, _source: &Path, output: &Path) -> anyhow::Result<()> {
        match self {
            Self::FlatRatio(spec) => crate::flat_groups::render_ratio(spec, output),
        }
    }
}
