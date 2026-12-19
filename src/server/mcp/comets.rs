//! Tools that take a folder of frames to a finished comet picture: a new
//! catalog from the folder, the target marked as a comet, and the color
//! picture that joins each channel's comet and star stacks.
//!
//! Each tool sends its request through the API as the caller, so the
//! database-management gate, the read-only role and each route's checks
//! apply as they do in the app.

use axum::http::Method;
use rmcp::{
    handler::server::wrapper::Parameters, service::RequestContext, tool, tool_router, RoleServer,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{api, failure, stacks, PsfGuardMcp, ToolResult};
use psf_guard_stack_preview::color::{StackColorKind, StackColorProcessing, StackColorRole};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateDatabaseArgs {
    /// A name for the new catalog, such as the comet's.
    pub name: String,
    /// Folders on the server that hold the frames, FITS or XISF, lights and
    /// calibration frames alike. Subfolders are read too.
    pub image_dirs: Vec<String>,
    /// The catalog's id; made from the name when absent.
    pub slug: Option<String>,
    /// Queue the quality scan for the frames once they are imported.
    pub backfill: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TargetArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The target id from `list_targets`.
    pub target_id: psf_stacking::ids::TargetId,
}

/// What makes a target a comet, or not.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CometMarkArg {
    /// The target is the comet named in `comet`.
    Comet,
    /// The target is not a comet, even if its name is a comet's.
    NotAComet,
    /// Remove the mark: the target's name decides again.
    FromName,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SetTargetCometArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The target id from `list_targets`.
    pub target_id: psf_stacking::ids::TargetId,
    /// `comet`, `not_a_comet` or `from_name`.
    pub mark: CometMarkArg,
    /// For `comet`: the comet's name or designation, such as `C/2025 A6`,
    /// as `search_sky` lists it.
    pub comet: Option<String>,
}

/// The color pictures these tools build. Narrowband pictures are built in
/// the app, which chooses their palette.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorKindArg {
    Rgb,
    Lrgb,
}

impl ColorKindArg {
    fn kind(self) -> StackColorKind {
        match self {
            Self::Rgb => StackColorKind::Rgb,
            Self::Lrgb => StackColorKind::Lrgb,
        }
    }

    fn roles(self) -> &'static [StackColorRole] {
        match self {
            Self::Rgb => &[
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
            Self::Lrgb => &[
                StackColorRole::Luminance,
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StartColorPictureArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: psf_stacking::ids::ProjectId,
    /// The target to compose.
    pub target_id: psf_stacking::ids::TargetId,
    /// `rgb` or `lrgb`.
    pub kind: ColorKindArg,
    /// For a comet target: join each channel's stack made on the comet with
    /// its stack made on the stars, so both are sharp. Default: on for a
    /// comet target. Off shows the star stacks alone, with the comet
    /// smeared along its path.
    pub comet: Option<bool>,
    /// Build again even when a current picture of these stacks exists.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ColorPictureArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: psf_stacking::ids::ProjectId,
    /// The picture's job id, from `start_color_picture`.
    pub job_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ColorPictureImageArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: psf_stacking::ids::ProjectId,
    /// The picture's job id, from `start_color_picture`.
    pub job_id: String,
    /// Show only this part, as fractions of the width and height from the
    /// top left, e.g. `{"x": 0.4, "y": 0.4, "width": 0.2, "height": 0.2}`.
    pub crop: Option<stacks::CropArgs>,
    /// Longest side of the returned image, 256 to 2048 pixels (default 1024).
    pub max_size: Option<u32>,
}

/// The default Color setup's processing for a picture of `kind`: the
/// settings of channels it lacks are left out, as the Stacks page does.
fn processing_for(
    mut processing: StackColorProcessing,
    kind: ColorKindArg,
) -> StackColorProcessing {
    let roles = kind.roles();
    processing
        .input_stretches
        .retain(|role, _| roles.contains(role));
    processing
        .input_deconvolutions
        .retain(|role, _| roles.contains(role));
    processing
        .input_rc_astro
        .retain(|role, _| roles.contains(role));
    processing
}

#[tool_router(router = comet_tools, vis = "pub(super)")]
impl PsfGuardMcp {
    #[tool(
        description = "Make a new catalog from folders of frames on the server and import them: PSF Guard reads each frame's headers and makes the projects, targets and exposure plans they describe, files the lights and the calibration frames, and returns at once with the import under way (get_jobs follows it). A comet's frames make a target named as their OBJECT header names it; set_target_comet marks it when that name is not the comet's. Needs write access and database management."
    )]
    async fn create_database(
        &self,
        Parameters(args): Parameters<CreateDatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({
            "name": args.name,
            "image_dirs": args.image_dirs,
            "slug": args.slug,
            "backfill": args.backfill,
        });
        self.answer(&ctx, Method::POST, "/databases/create", Some(body))
            .await
    }

    #[tool(
        description = "Whether a target is a comet, and which: `comet` is the comet's name in the minor-body catalog, and `source` says why (`name`: the target's name is the comet's; `chosen`: marked; `not_a_comet`: marked as not one). A comet target's stacks are built twice per channel, on the stars and on the comet."
    )]
    async fn get_target_comet(
        &self,
        Parameters(args): Parameters<TargetArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/targets/{}/comet",
            api::encode(&db.id),
            args.target_id
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Mark a target as a comet (`mark: comet` with the comet's name or designation, checked against the minor-body catalog), as not a comet (`not_a_comet`), or remove the mark so the target's name decides (`from_name`). The next stack build of a comet target adds a stack made on the comet for each channel. Needs write access."
    )]
    async fn set_target_comet(
        &self,
        Parameters(args): Parameters<SetTargetCometArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/targets/{}/comet",
            api::encode(&db.id),
            args.target_id
        );
        match args.mark {
            CometMarkArg::FromName => self.answer(&ctx, Method::DELETE, &path, None).await,
            CometMarkArg::NotAComet => {
                self.answer(&ctx, Method::PUT, &path, Some(json!({ "comet": null })))
                    .await
            }
            CometMarkArg::Comet => match args.comet.as_deref().map(str::trim) {
                Some(name) if !name.is_empty() => {
                    self.answer(&ctx, Method::PUT, &path, Some(json!({ "comet": name })))
                        .await
                }
                _ => Ok(failure(
                    "Give the comet's name or designation in `comet`, as search_sky lists it",
                )),
            },
        }
    }

    #[tool(
        description = "Compose a target's RGB or LRGB color picture from its latest channel stacks, with the server's default Color setup. For a comet target it joins each channel's stack made on the comet with its stack made on the stars, so both the comet and the stars are sharp; this needs StarXTerminator on the server. Build the stacks first with start_stack. Returns at once with the picture's job; get_color_picture follows it and get_color_picture_image shows it. Needs write access."
    )]
    async fn start_color_picture(
        &self,
        Parameters(args): Parameters<StartColorPictureArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let comet = match args.comet {
            Some(comet) => comet,
            None => {
                let path = format!(
                    "/db/{}/targets/{}/comet",
                    api::encode(&db.id),
                    args.target_id
                );
                let marked = attempt!(self.get(&ctx, &path).await);
                marked["comet"].is_string()
            }
        };
        let processing = processing_for(
            psf_guard_stack_preview::host::StackHost::default_color_processing(&*self.state),
            args.kind,
        );
        let body = json!({
            "target_id": args.target_id,
            "kind": args.kind.kind(),
            "comet": comet,
            "force": args.force,
            "processing": processing,
        });
        let path = format!(
            "/db/{}/projects/{}/stack-previews/color",
            api::encode(&db.id),
            args.project_id
        );
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "A color picture's job: its state and progress, the channel stacks it used, for a comet picture each channel's comet stack and where the comet lies in it, and the error when it failed."
    )]
    async fn get_color_picture(
        &self,
        Parameters(args): Parameters<ColorPictureArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/stack-previews/color/{}",
            api::encode(&db.id),
            args.project_id,
            api::encode(&args.job_id)
        );
        let job: Value = attempt!(self.get(&ctx, &path).await);
        Ok(super::text_result(&job))
    }

    #[tool(
        description = "Look at a color picture: its preview as the app shows it. Crop to a region, such as a comet's head, and choose the size. Returns a PNG image and a note of what part it shows."
    )]
    async fn get_color_picture_image(
        &self,
        Parameters(args): Parameters<ColorPictureImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        // The job is read first so a picture of another project is refused.
        let job = format!(
            "/db/{}/projects/{}/stack-previews/color/{}",
            api::encode(&db.id),
            args.project_id,
            api::encode(&args.job_id)
        );
        attempt!(self.get(&ctx, &job).await);
        let path = format!(
            "/db/{}/stack-previews/color/{}/preview",
            api::encode(&db.id),
            api::encode(&args.job_id)
        );
        self.image_answer(
            &ctx,
            &path,
            "color picture",
            "This picture has no image yet: it is still building, or it failed",
            super::ImageView {
                crop: args.crop,
                max_size: args.max_size,
                stretch: stacks::ImageStretch::Display,
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_rgb_picture_leaves_out_the_luminance_settings() {
        let mut processing = StackColorProcessing::default();
        for role in [
            StackColorRole::Luminance,
            StackColorRole::Red,
            StackColorRole::Ha,
        ] {
            processing.input_stretches.insert(role, Vec::new());
        }
        let rgb = processing_for(processing.clone(), ColorKindArg::Rgb);
        assert_eq!(
            rgb.input_stretches.keys().copied().collect::<Vec<_>>(),
            vec![StackColorRole::Red]
        );
        let lrgb = processing_for(processing, ColorKindArg::Lrgb);
        assert_eq!(lrgb.input_stretches.len(), 2);
    }
}
