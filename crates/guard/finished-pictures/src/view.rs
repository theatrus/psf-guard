//! A finished picture as the pages show it.

use crate::host::{existing, PictureHost, ProjectRow};
use crate::job::{job_of, FinishedPictureJob};
use crate::model::{FinishedPicture, FinishedPictureId, PlacedBy, ProjectKey};
use psf_guard_api::error::AppError;
use psf_guard_core::sky_preview::SkyTanWcs;
use psf_guard_stack_preview::catalog::project_with_guid;
use psf_stacking::ids::{DatabaseId, ProjectId};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FinishedPictureView {
    pub id: FinishedPictureId,
    /// The catalog of its project: a database, or the server's fused
    /// projects.
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
    /// The project's GUID, which is a fused project's id.
    pub project: String,
    /// The projects whose stacks it stands for on the Sky: its own, or
    /// those that its fused project is made of.
    pub projects: Vec<ProjectRow>,
    pub name: String,
    /// The file as it was added. `None` until a PSF Studio picture is
    /// copied.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub file: Option<PictureFile>,
    /// The PSF Studio picture it is a copy of.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub studio: Option<PictureOfStudio>,
    /// When this file was added, in Unix seconds.
    #[ts(type = "number")]
    pub added_at: i64,
    pub added_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image: Option<PictureImage>,
    /// Its place on the sky, on the pixels of `image`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub place: Option<PicturePlace>,
    /// Why the last search did not find its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub job: Option<FinishedPictureJob>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "FinishedPictureFile")]
pub struct PictureFile {
    pub name: String,
    #[ts(type = "number")]
    pub bytes: u64,
    /// Where it is downloaded.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "FinishedPictureOfStudio")]
pub struct PictureOfStudio {
    pub document_id: String,
    /// The revision copied.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<u32>,
    /// What the server could not draw of it.
    pub left_out: Vec<String>,
}

/// The image the Sky draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "FinishedPictureImage")]
pub struct PictureImage {
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// The size of the original.
    pub full_width: u32,
    pub full_height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "FinishedPicturePlace")]
pub struct PicturePlace {
    pub wcs: SkyTanWcs,
    pub placed: PlacedBy,
}

/// The projects of open databases that a picture of `of` shows.
pub(crate) fn projects_of<H: PictureHost>(state: &H, of: &ProjectKey) -> Vec<ProjectRow> {
    if of.catalog.as_str() == psf_guard_core::slug::FUSION {
        return state.fused_from(&of.project);
    }
    row_of(state, of)
        .map(|project_id| ProjectRow {
            catalog: of.catalog.clone(),
            project_id,
        })
        .into_iter()
        .collect()
}

/// The row of a picture's project. `None` while its database is not open,
/// and once the project is deleted.
fn row_of<H: PictureHost>(state: &H, of: &ProjectKey) -> Option<ProjectId> {
    let catalog = state.stacks_of(&of.catalog)?;
    project_with_guid(&*catalog, &of.project)
        .inspect_err(|error| {
            tracing::warn!(
                "Could not look for the project of a finished picture: {}",
                error.message()
            );
        })
        .ok()
        .flatten()
}

/// The finished pictures of the projects that can be shown now, the newest
/// first.
pub(crate) fn list<H: PictureHost>(state: &H) -> Result<Vec<FinishedPictureView>, AppError> {
    let Some(store) = existing(state) else {
        return Ok(Vec::new());
    };
    Ok(store
        .pictures()?
        .into_iter()
        .filter_map(|picture| view(state, picture))
        .collect())
}

pub(crate) fn view<H: PictureHost>(
    state: &H,
    picture: FinishedPicture,
) -> Option<FinishedPictureView> {
    let place = picture.place_of_drawn().map(|place| PicturePlace {
        wcs: place.wcs,
        placed: place.by,
    });
    let base = format!("/api/finished-pictures/{}", picture.id);
    Some(FinishedPictureView {
        id: picture.id,
        project_id: row_of(state, &picture.of)?,
        projects: projects_of(state, &picture.of),
        catalog: picture.of.catalog,
        project: picture.of.project,
        name: picture.name,
        file: picture.file.map(|file| PictureFile {
            name: file.name,
            bytes: file.bytes,
            url: format!("{base}/file"),
        }),
        studio: picture.studio.map(|studio| PictureOfStudio {
            document_id: studio.document_id,
            revision: studio.revision,
            left_out: studio.left_out,
        }),
        added_at: picture.added_at,
        added_by: picture.added_by,
        image: picture.drawn.map(|drawn| PictureImage {
            // A replaced picture has another file, and so another address.
            url: format!("{base}/image?file={}", drawn.stored),
            width: drawn.width,
            height: drawn.height,
            full_width: drawn.full_width,
            full_height: drawn.full_height,
        }),
        place,
        problem: picture.problem,
        job: job_of(state, picture.id),
    })
}

/// The pictures being read or placed and those waiting for their turn, for
/// the server's list of jobs.
pub fn jobs<H: PictureHost>(state: &H) -> Vec<FinishedPictureView> {
    if state
        .finished_pictures()
        .jobs
        .existing(crate::job::RUNNER)
        .is_none_or(|job| job.queue().is_empty())
    {
        return Vec::new();
    }
    list(state)
        .unwrap_or_default()
        .into_iter()
        .filter(|picture| picture.job.is_some())
        .collect()
}
