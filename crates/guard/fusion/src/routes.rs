//! The fused projects' routes, under `/api/fusion`.

use crate::host::{existing, projects, projects_to_change, FusionHost};
use crate::matching::{candidates, propose, refuse_copies, Candidate};
use crate::model::{
    FusedProject, FusedProjectDraft, FusedProjectId, FusedStackId, LeftOutSource, Member,
};
use crate::sources::find;
use crate::store::FusionError;
use crate::together::{together, ProjectsTogether};
use crate::view::{self, FusedMemberView, FusedProjectSummary, FusedProjectView, FusionUse};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::{Json, Router};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_stack_preview::catalog::project_guid;
use psf_guard_stack_preview::made_elsewhere::OutsideFiles;
use psf_guard_stack_preview::{
    stack_fits_response, stack_png_response, StackPreviewImageQuery, StackPreviewImageSize,
};
use psf_stacking::ids::{DatabaseId, ImageId, ProjectId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

type Answer<T> = Result<Json<ApiResponse<T>>, AppError>;

impl From<FusionError> for AppError {
    fn from(error: FusionError) -> Self {
        match error {
            FusionError::NotFound => {
                AppError::NotFoundMessage("That fused project or stack is no longer there".into())
            }
            FusionError::Changed => AppError::Conflict(error.to_string()),
            FusionError::Invalid(why) => AppError::BadRequest(why),
            FusionError::Database(_)
            | FusionError::Io(_)
            | FusionError::NotAFusionDatabase(_)
            | FusionError::Catalog(_)
            | FusionError::Newer { .. } => AppError::InternalError(error.to_string()),
        }
    }
}

/// Runs work that reads databases and files off the async runtime.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Answer<T> {
    let result = tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(result)))
}

async fn list<H: FusionHost>(State(state): State<Arc<H>>) -> Answer<Vec<FusedProjectSummary>> {
    blocking(move || view::list(&*state)).await
}

async fn page<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
) -> Answer<FusedProjectView> {
    blocking(move || view::page(&*state, id)).await
}

/// A project of one catalog, by its row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct ProjectChoice {
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
}

/// The project of [`ProjectChoice`], and one of its frames.
#[derive(Debug, Clone, Deserialize)]
pub struct UsesQuery {
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
    #[serde(default)]
    pub image_id: Option<ImageId>,
}

async fn list_candidates<H: FusionHost>(
    State(state): State<Arc<H>>,
    Query(of): Query<ProjectChoice>,
) -> Answer<Vec<Candidate>> {
    blocking(move || candidates(&*state, &of.catalog, of.project_id)).await
}

/// Projects that belong together, as `catalog:row` with commas between.
#[derive(Debug, Clone, Deserialize)]
pub struct TogetherQuery {
    projects: String,
}

impl TogetherQuery {
    fn choices(&self) -> Result<Vec<ProjectChoice>, AppError> {
        self.projects
            .split(',')
            .filter(|one| !one.is_empty())
            .map(|one| {
                one.rsplit_once(':')
                    .and_then(|(catalog, row)| {
                        Some(ProjectChoice {
                            catalog: DatabaseId::from(catalog),
                            project_id: ProjectId(row.parse().ok()?),
                        })
                    })
                    .ok_or_else(|| {
                        AppError::BadRequest(format!("{one} is not a database and project"))
                    })
            })
            .collect()
    }
}

async fn show_together<H: FusionHost>(
    State(state): State<Arc<H>>,
    Query(of): Query<TogetherQuery>,
) -> Answer<ProjectsTogether> {
    let projects = of.choices()?;
    blocking(move || together(&*state, &projects)).await
}

async fn list_uses<H: FusionHost>(
    State(state): State<Arc<H>>,
    Query(of): Query<UsesQuery>,
) -> Answer<Vec<FusionUse>> {
    blocking(move || view::uses(&*state, &of.catalog, of.project_id, of.image_id)).await
}

/// The projects to fuse, the first of which names the fused project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct MatchProjectsRequest {
    pub projects: Vec<ProjectChoice>,
    /// Their targets are the panels of one mosaic, even if no project is
    /// marked as one: a rig that shoots a single panel has no mark.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub mosaic: bool,
}

/// A fused project of chosen projects, with their targets matched.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusionProposal {
    pub draft: FusedProjectDraft,
    /// The chosen projects with the targets to choose from.
    pub members: Vec<FusedMemberView>,
}

/// Matches the targets of the chosen projects, for a person to look over.
/// Nothing is saved.
async fn match_projects<H: FusionHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<MatchProjectsRequest>,
) -> Answer<FusionProposal> {
    blocking(move || {
        let rigs = request
            .projects
            .iter()
            .map(|choice| {
                let catalog = state.catalog(&choice.catalog).ok_or(AppError::NotFound)?;
                let name = catalog.catalog().name.clone();
                let guid = project_guid(&*catalog, choice.project_id)?.ok_or_else(|| {
                    AppError::BadRequest(format!(
                        "This project of {name} has no GUID, which identifies it in a fused \
                         project. Fill in the database's GUIDs in Settings › Databases first."
                    ))
                })?;
                let member = Member {
                    catalog: choice.catalog.clone(),
                    catalog_name: name,
                    project: guid,
                    project_name: String::new(),
                };
                find(&*state, &member)
                    .map_err(|missing| AppError::BadRequest(missing.sentence(&member)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        refuse_copies(&rigs)?;
        Ok(FusionProposal {
            draft: propose(&rigs, request.mosaic),
            members: rigs.iter().map(FusedMemberView::of).collect(),
        })
    })
    .await
}

async fn create<H: FusionHost>(
    State(state): State<Arc<H>>,
    Json(draft): Json<FusedProjectDraft>,
) -> Answer<FusedProject> {
    blocking(move || Ok(projects_to_change(&*state)?.create(&draft)?)).await
}

/// A change to a fused project that was read at `revision`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct UpdateFusedProjectRequest {
    #[ts(type = "number")]
    pub revision: u64,
    pub draft: FusedProjectDraft,
}

async fn update<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
    Json(request): Json<UpdateFusedProjectRequest>,
) -> Answer<FusedProject> {
    blocking(move || {
        Ok(projects_to_change(&*state)?.update(id, request.revision, &request.draft)?)
    })
    .await
}

/// Deletes a fused project and its fused stacks. The rigs' projects and
/// stacks stay.
async fn delete<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
) -> Answer<()> {
    blocking(move || {
        projects(&*state)?
            .ok_or(FusionError::NotFound)?
            .delete(id)?;
        crate::job::stop(&*state, id);
        let folder = state.fusion().folder(id);
        if let Err(error) = std::fs::remove_dir_all(&folder)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            // The daily cleanup tries again.
            tracing::warn!("Could not remove {}: {error}", folder.display());
        }
        Ok(())
    })
    .await
}

async fn fuse<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
) -> Answer<()> {
    blocking(move || {
        existing(&*state)?
            .ok_or(FusionError::NotFound)?
            .project(id)?;
        crate::job::ask(&state, id);
        Ok(())
    })
    .await
}

/// The projects and targets that a person leaves out of a fused project on
/// purpose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct DismissLeftOutRequest {
    pub sources: Vec<LeftOutSource>,
}

async fn dismiss<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
    Json(request): Json<DismissLeftOutRequest>,
) -> Answer<()> {
    blocking(move || {
        existing(&*state)?
            .ok_or(FusionError::NotFound)?
            .dismiss(id, &request.sources)?;
        Ok(())
    })
    .await
}

async fn stop<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedProjectId>,
) -> Answer<()> {
    crate::job::stop(&*state, id);
    Ok(Json(ApiResponse::success(())))
}

/// The files of a fused stack, and what to call a download of it.
async fn files<H: FusionHost>(
    state: Arc<H>,
    id: FusedStackId,
) -> Result<(OutsideFiles, String), AppError> {
    tokio::task::spawn_blocking(move || {
        let store = existing(&*state)?.ok_or(FusionError::NotFound)?;
        let stack = store.stack(id)?;
        let project = store.project(stack.project)?;
        let target = Some(project.target_name(stack.target))
            .filter(|name| !name.eq_ignore_ascii_case(&project.name));
        let name: Vec<&str> = [Some(project.name.as_str()), target, Some(&stack.filter)]
            .into_iter()
            .flatten()
            .collect();
        Ok((
            crate::catalog::stack_files(state.fusion().folders(), id),
            file_name(&name.join("-")),
        ))
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))?
}

/// A name every file system takes.
fn file_name(name: &str) -> String {
    let mut plain = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            plain.push(character);
        } else if !plain.ends_with('-') {
            plain.push('-');
        }
    }
    let plain = plain.trim_matches('-');
    format!(
        "{}-fused.fits",
        if plain.is_empty() { "stack" } else { plain }
    )
}

async fn stack_image<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedStackId>,
    Query(query): Query<StackPreviewImageQuery>,
) -> Result<Response, AppError> {
    let (files, _) = files(state, id).await?;
    let path = match query.size {
        StackPreviewImageSize::Screen => files.screen,
        StackPreviewImageSize::Original => files.original,
    };
    stack_png_response(&path, false).await
}

async fn stack_fits<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedStackId>,
) -> Result<Response, AppError> {
    let (files, name) = files(state, id).await?;
    stack_fits_response(&files.fits, &name).await
}

/// The linear pixel values around the pointer.
async fn stack_window<H: FusionHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FusedStackId>,
    Query(window): Query<psf_guard_core::pixel_window::WindowQuery>,
) -> Answer<psf_guard_core::pixel_window::PixelWindowResponse> {
    let (files, _) = files(state, id).await?;
    psf_guard_core::pixel_window::read(files.fits, window).await
}

pub fn routes<H: FusionHost>() -> Router<Arc<H>> {
    use axum::routing::{get, post};
    Router::new()
        .route("/fusion/projects", get(list::<H>).post(create::<H>))
        .route(
            "/fusion/projects/{id}",
            get(page::<H>).put(update::<H>).delete(delete::<H>),
        )
        .route("/fusion/projects/{id}/fuse", post(fuse::<H>))
        .route("/fusion/projects/{id}/stop", post(stop::<H>))
        .route("/fusion/projects/{id}/dismiss", post(dismiss::<H>))
        .route("/fusion/candidates", get(list_candidates::<H>))
        .route("/fusion/together", get(show_together::<H>))
        .route("/fusion/match", post(match_projects::<H>))
        .route("/fusion/uses", get(list_uses::<H>))
        .route("/fusion/stacks/{id}/image", get(stack_image::<H>))
        .route("/fusion/stacks/{id}/fits", get(stack_fits::<H>))
        .route("/fusion/stacks/{id}/fits/window", get(stack_window::<H>))
}

#[cfg(test)]
mod tests;
