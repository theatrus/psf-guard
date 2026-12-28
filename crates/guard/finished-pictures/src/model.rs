//! What is kept of a finished picture.

use psf_guard_core::sky_preview::SkyTanWcs;
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The id of a finished picture, which its folder has as its name.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ts_rs::TS,
)]
#[serde(transparent)]
#[ts(type = "string")]
pub struct FinishedPictureId(pub Uuid);

impl FinishedPictureId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for FinishedPictureId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for FinishedPictureId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// The project a picture is of. Its GUID identifies it in its catalog; a
/// fused project's catalog is the server's catalog of fused projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectKey {
    pub catalog: DatabaseId,
    pub project: String,
}

impl ProjectKey {
    pub fn is(&self, other: &Self) -> bool {
        self.catalog == other.catalog && self.project.eq_ignore_ascii_case(&other.project)
    }
}

/// The file a person added, as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginalFile {
    /// What the person's file was called.
    pub name: String,
    /// Its name in the picture's folder.
    pub stored: String,
    pub bytes: u64,
}

/// The PSF Studio picture that a finished picture is a copy of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioSource {
    pub document_id: String,
    /// The revision copied. `None` until the copy is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// What the server could not draw of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// The image the Sky draws: a smaller JPEG in sRGB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawn {
    /// Its name in the picture's folder.
    pub stored: String,
    pub width: u32,
    pub height: u32,
    /// The size of the original.
    pub full_width: u32,
    pub full_height: u32,
}

/// Who found a picture's place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum PlacedBy {
    /// Its own stars.
    Stars {
        matched_stars: usize,
        rms_arcsec: f64,
        /// How far its center is from the nearest of the project's targets,
        /// in degrees.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        away_deg: Option<f64>,
    },
    /// A person.
    Hand,
}

/// A picture's place on the sky.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// On the grid of [`Drawn`]'s image.
    pub wcs: SkyTanWcs,
    /// The size of the image that `wcs` is for. A replacement of the same
    /// size keeps the place when its own stars give none.
    pub width: u32,
    pub height: u32,
    pub by: PlacedBy,
}

/// A finished picture's record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FinishedPicture {
    pub id: FinishedPictureId,
    pub of: ProjectKey,
    /// Goes up with every change a person makes. Work for an earlier
    /// revision changes nothing.
    pub revision: u32,
    pub name: String,
    /// `None` until a PSF Studio picture is copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<OriginalFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<StudioSource>,
    /// When this file was added, in Unix seconds.
    pub added_at: i64,
    pub added_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// Why the last work on this revision did not find its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl FinishedPicture {
    /// Its place, when that is of the image drawn now.
    pub fn place_of_drawn(&self) -> Option<&Place> {
        let drawn = self.drawn.as_ref()?;
        self.place
            .as_ref()
            .filter(|place| (place.width, place.height) == (drawn.width, drawn.height))
    }

    /// Whether it still waits to be read or placed.
    pub fn is_unfinished(&self) -> bool {
        self.problem.is_none() && self.place_of_drawn().is_none()
    }
}
