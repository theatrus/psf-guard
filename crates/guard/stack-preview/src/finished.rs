//! A project's finished stacks, for work that uses them outside their
//! catalog, such as fusing the stacks of several rigs.

use super::*;
use psf_stacking::frame_headers::{read_frame_meta, FrameMeta};
use psf_stacking::ids::ImageId;
use psf_studio_core::calibration::PointingHint;
use std::collections::BTreeSet;

/// One finished stack: of all the lights of a filter, or of the lights one
/// telescope took, when a card is fused from several.
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedStack {
    pub target: StackTarget,
    pub target_name: String,
    pub filter: String,
    /// The build that made it, its place in the build, and its telescope's
    /// place on a fused card.
    pub job: String,
    pub group: usize,
    pub telescope: Option<usize>,
    pub telescope_label: Option<String>,
    /// Which run of the build made the file.
    pub revision: String,
    pub path: PathBuf,
    /// 1 for a mono stack, 3 for a color one.
    pub channels: usize,
    /// The frames that went into it.
    pub frames: Vec<ImageId>,
    pub exposure_seconds: f64,
    /// The calibration masters its frames were calibrated with.
    pub masters: Vec<String>,
}

/// What the frames of a stack say of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StackLights {
    pub telescope: Option<String>,
    pub camera: Option<String>,
    pub focal_length_mm: Option<f64>,
    /// Where the stack points and its pixel scale.
    pub hint: PointingHint,
    /// The stack's frames that the catalog still has, with their GUIDs.
    pub frames: Vec<(ImageId, Option<String>)>,
    /// The nights they are from, as dates at the rig, in order.
    pub nights: Vec<String>,
}

/// The project's finished stacks whose files are there. Left out are stacks
/// made on a comet, which show each comet's stars trailed, and stacks that
/// another program made.
pub fn finished_stacks(
    ctx: &dyn StackCatalog,
    project_id: ProjectId,
) -> Result<Vec<FinishedStack>, AppError> {
    let stack_root = ctx.catalog().stack_root.as_path();
    let latest = match std::fs::read(latest_path(stack_root, project_id)) {
        Ok(bytes) => serde_json::from_slice::<LatestStackPreviews>(&bytes).map_err(|error| {
            AppError::InternalError(format!("Invalid latest stack preview index: {error}"))
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(AppError::InternalError(format!(
                "Failed to read latest stack preview index: {error}"
            )))
        }
    };
    if latest.project_id != project_id {
        return Err(AppError::NotFound);
    }
    let latest = current_project_latest_stacks(ctx, project_id, latest)?;
    Ok(latest
        .groups
        .iter()
        .filter(|entry| {
            entry.group.state == StackGroupState::Ready
                && entry.group.comet.is_none()
                && entry.wbpp.is_none()
                && entry.osc.is_none()
        })
        .flat_map(|entry| of_card(stack_root, entry))
        .filter(|stack| stack.path.is_file())
        .collect())
}

/// The stacks of one card: its telescopes', when it is fused from them.
fn of_card(stack_root: &FsPath, entry: &LatestStackPreviewGroup) -> Vec<FinishedStack> {
    let group = &entry.group;
    let stacks = group.integrated_stacks();
    let fused = group.fusion.as_ref();
    stacks
        .into_iter()
        .enumerate()
        .map(|(at, (label, stack))| {
            let telescope = fused.map(|_| at);
            FinishedStack {
                target: group.target_id,
                target_name: group.target_name.clone(),
                filter: group.filter_name.clone(),
                job: entry.job_id.clone(),
                group: group.index,
                telescope,
                telescope_label: label,
                revision: entry.artifact_revision.clone(),
                path: match telescope {
                    Some(at) => fused_channel::telescope_fits_path(
                        stack_root,
                        &entry.job_id,
                        group.index,
                        at,
                    ),
                    None => fits_path(stack_root, &entry.job_id, group.index),
                },
                channels: group.output_channels.max(1),
                frames: stack
                    .frames
                    .iter()
                    .filter(|frame| matches!(frame.disposition.as_str(), "reference" | "accepted"))
                    .map(|frame| ImageId(frame.image_id))
                    .collect(),
                exposure_seconds: fused
                    .and_then(|fusion| fusion.telescopes.get(at))
                    .map_or(group.total_exposure_seconds, |telescope| {
                        telescope.total_exposure_seconds
                    }),
                masters: masters(&stack.calibration),
            }
        })
        .collect()
}

fn masters(calibration: &psf_stacking::calibration::AppliedCalibration) -> Vec<String> {
    [
        &calibration.bias_master,
        &calibration.dark_master,
        &calibration.dark_flat_master,
        &calibration.flat_master,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect()
}

/// How many frames of a target the pointing is read from. More would read
/// every file of a long project to learn nothing new.
const POINTING_FRAMES: usize = 5;

/// What the frames of `stack` say of it, from the catalog and from the
/// headers of a few of its files. Frames whose files are away leave the
/// telescope unknown; the stack can still be plate solved around its
/// target's position.
pub fn lights_of(ctx: &dyn StackCatalog, stack: &FinishedStack) -> Result<StackLights, AppError> {
    let catalog = ctx.catalog();
    let (images, targets, nights) = catalog.read_blocking(|conn| {
        let db = Database::new(conn);
        let images = psf_stacking::db::images::by_ids(&db, &stack.frames).map_err(AppError::db)?;
        let ids: BTreeSet<_> = images.iter().map(|image| image.target_id).collect();
        let targets = psf_stacking::db::targets::by_ids(&db, &ids.into_iter().collect::<Vec<_>>())
            .map_err(AppError::db)?;
        let split = psf_guard_core::exposure_groups::cached_light_nights(
            ctx.exposure_groups_cache(),
            conn,
            None,
        )?;
        let nights: BTreeSet<String> = images
            .iter()
            .filter_map(|image| {
                Some(split.night_of(image.profile_id.as_deref(), image.acquired_date?))
            })
            .collect();
        Ok::<_, AppError>((images, targets, nights))
    })?;
    let mut headers: Vec<(psf_stacking::ids::TargetId, FrameMeta)> = Vec::new();
    for target in &targets {
        let shown: Vec<&AcquiredImage> = images
            .iter()
            .filter(|image| image.target_id == target.id)
            .collect();
        let step = shown.len().div_ceil(POINTING_FRAMES).max(1);
        headers.extend(
            shown
                .into_iter()
                .step_by(step)
                .filter_map(|image| light_header(ctx, image, &target.name))
                .map(|header| (target.id, header)),
        );
    }
    let lights: Vec<&FrameMeta> = headers.iter().map(|(_, header)| header).collect();
    let mut hint = if targets.len() > 1 {
        let panels: HashMap<&FsPath, _> = headers
            .iter()
            .map(|(target, header)| (header.path.as_path(), *target))
            .collect();
        psf_stacking::telescopes::mosaic_hint(&lights, &stack.path, |light| {
            panels.get(light.path.as_path()).copied()
        })
    } else {
        psf_stacking::telescopes::pointing_hint(&lights, &stack.path)
    };
    if hint.center.is_none()
        && let [target] = targets.as_slice()
    {
        // Target Scheduler keeps right ascension in hours.
        hint.center = target.ra.map(|hours| hours * 15.0).zip(target.dec);
    }
    let recorded = |read: fn(&FrameMeta) -> Option<String>| lights.iter().find_map(|l| read(l));
    Ok(StackLights {
        telescope: recorded(|light| light.telescope.clone()),
        camera: recorded(|light| light.camera.clone()),
        focal_length_mm: lights.iter().find_map(|light| light.focal_length_mm),
        hint,
        frames: images
            .into_iter()
            .map(|image| (image.id, image.guid))
            .collect(),
        nights: nights.into_iter().collect(),
    })
}

/// The header of a light, when its file can be found and read.
fn light_header(
    ctx: &dyn StackCatalog,
    image: &AcquiredImage,
    target_name: &str,
) -> Option<FrameMeta> {
    let metadata: serde_json::Value = serde_json::from_str(&image.metadata).ok()?;
    let name = metadata["FileName"].as_str()?.rsplit(['\\', '/']).next()?;
    let path = ctx.find_frame_file(image, target_name, name).ok()?;
    Some(read_frame_meta(&path)).filter(|header| header.readable)
}

/// Draws the card picture of a linear stack, at `screen` for the page and
/// at `original` in its own size, as a mono stack's card is drawn.
pub fn draw_stack(
    image: &seiza_stacking::LinearImage,
    screen: &FsPath,
    original: &FsPath,
) -> Result<(), String> {
    stretch::render_image_previews_atomic(
        image,
        &stretch::default_linear_config(),
        stretch::StackStretchSourceTransfer::Linear,
        screen,
        original,
    )
    .map(drop)
}

#[cfg(test)]
mod tests;
