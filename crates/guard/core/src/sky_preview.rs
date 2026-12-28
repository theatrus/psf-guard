//! A target's latest stack preview as the sky views draw it: the image, its
//! pixel grid and, when known, the TAN solution that places it on the sky.

use serde::{Deserialize, Serialize};

/// The latest stack preview of a target, to draw inside its field.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SkyPreview {
    /// Same-origin URL of the preview PNG.
    pub url: String,
    /// The pixel grid the preview covers, in the stack's output orientation.
    pub width: usize,
    pub height: usize,
    /// `color` or `mono`.
    #[ts(type = "'color' | 'mono'")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub filter: Option<String>,
    /// Which stack this is, the same across rebuilds: `color:<composition>`
    /// or `mono:<filter>`.
    pub key: String,
    /// The composition (`RGB`, `SHO`) or the filter, as the picker names it.
    pub label: String,
    /// A TAN solution for that grid, composed from the reference frame's
    /// plate solution and the stack's orientation, when the cache has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wcs: Option<SkyTanWcs>,
}

/// A TAN projection on a zero-based pixel grid, CD matrix in degrees per pixel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct SkyTanWcs {
    pub crpix1: f64,
    pub crpix2: f64,
    pub crval1: f64,
    pub crval2: f64,
    pub cd11: f64,
    pub cd12: f64,
    pub cd21: f64,
    pub cd22: f64,
}
