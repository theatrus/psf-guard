//! WBPP master lights found by a folder import.
//!
//! A master light is a stack, so it never becomes a light row. When WBPP
//! wrote it, the import finds the target it belongs to, and the server then
//! takes it in as a WBPP stack of that target, as it does for a run it
//! started itself.
//!
//! WBPP integrates by filter and exposure, not by target. The run's log
//! lists the lights each master integrated, and those lights' rows in the
//! catalog name the target. Without a log, or when none of its lights are
//! in the catalog, the master's OBJECT name and coordinates are matched as
//! a light's are.

use super::{load_existing_targets, match_existing_target, ImportOptions};
use anyhow::Result;
use psf_stacking::frame_headers::FrameMeta;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// One WBPP master light a folder import found, and where it goes.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, ts_rs::TS)]
pub struct WbppMasterPlan {
    /// The master's path.
    pub path: String,
    /// The master's file name.
    pub file: String,
    pub filter: String,
    pub exposure_seconds: Option<f64>,
    /// The WBPP output folder it came from.
    pub output_dir: String,
    /// The run's log, when the output folder has one.
    pub log: Option<String>,
    /// How many lights the log says the master integrated.
    pub frames: Option<usize>,
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    pub target_id: Option<psf_stacking::ids::TargetId>,
    pub project: Option<String>,
    pub target: Option<String>,
    /// `log`, `name` or `coordinates`: how the target was found.
    pub matched_by: Option<String>,
    /// Why the master has no target, when it has none.
    pub reason: Option<String>,
    /// The server added it as a WBPP stack after the import.
    pub added: bool,
    /// It was a WBPP stack of this target already.
    pub unchanged: bool,
    /// Why adding it as a stack failed.
    pub error: Option<String>,
}

/// Lights in the catalog by the base name of their file, lowercased, with
/// their project and target.
fn catalog_lights_by_stem(
    conn: &Connection,
) -> Result<HashMap<String, (psf_stacking::ids::ProjectId, psf_stacking::ids::TargetId)>> {
    let mut statement = conn.prepare(
        "SELECT projectId, targetId, json_extract(metadata, '$.FileName')
         FROM acquiredimage WHERE json_valid(metadata)",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, psf_stacking::ids::ProjectId>(0)?,
            row.get::<_, psf_stacking::ids::TargetId>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut lights = HashMap::new();
    for (project_id, target_id, file_name) in rows.flatten() {
        let Some(file_name) = file_name else {
            continue;
        };
        // The catalog stores Windows paths too.
        let base = file_name.rsplit(['/', '\\']).next().unwrap_or(&file_name);
        let stem = std::path::Path::new(base)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(base);
        let stem = psf_studio_core::image_io::derivative_base_stem(stem).to_lowercase();
        if !stem.is_empty() {
            lights.insert(stem, (project_id, target_id));
        }
    }
    Ok(lights)
}

/// Find the target of each master light. One master per filter and exposure
/// is kept from each output folder, as for a run PSF Guard started; the
/// count of the others is returned beside the plans.
pub fn plan(
    conn: &Connection,
    masters: Vec<FrameMeta>,
    options: &ImportOptions,
) -> Result<(Vec<WbppMasterPlan>, usize)> {
    if masters.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let mut by_folder: BTreeMap<PathBuf, Vec<FrameMeta>> = BTreeMap::new();
    for frame in masters {
        by_folder
            .entry(crate::wbpp_output::output_dir_of(&frame.path))
            .or_default()
            .push(frame);
    }
    let targets = load_existing_targets(conn)?;
    let lights = catalog_lights_by_stem(conn)?;
    let radius = options
        .match_by_position
        .then_some(options.match_radius_deg);
    let mut plans = Vec::new();
    let mut other_versions = 0;
    for (output_dir, frames) in by_folder {
        let log = crate::wbpp_output::read_log(&output_dir);
        // Masters WBPP named are chosen as a run's are; a master named some
        // other way is taken as it is.
        let named: Vec<PathBuf> = frames
            .iter()
            .filter(|frame| {
                frame
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(crate::wbpp_output::parse_master_name)
                    .is_some()
            })
            .map(|frame| frame.path.clone())
            .collect();
        let chosen = crate::wbpp_output::choose_masters(&named);
        other_versions += named.len() - chosen.len();
        for frame in &frames {
            let file = frame
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = crate::wbpp_output::parse_master_name(&file);
            if name.is_some() && !chosen.iter().any(|(path, _)| path == &frame.path) {
                continue;
            }
            let mut plan = WbppMasterPlan {
                path: frame.path.display().to_string(),
                filter: name
                    .as_ref()
                    .map(|name| name.filter.clone())
                    .filter(|filter| !filter.is_empty())
                    .or_else(|| frame.filter.clone())
                    .unwrap_or_default(),
                exposure_seconds: name
                    .as_ref()
                    .and_then(|name| name.exposure_seconds)
                    .or(frame.exposure_s),
                file: file.clone(),
                output_dir: output_dir.display().to_string(),
                log: log.as_ref().map(|(path, _)| path.display().to_string()),
                ..Default::default()
            };
            let logged = log
                .as_ref()
                .and_then(|(_, log)| log.frames_for(&file))
                .unwrap_or_default();
            if !logged.is_empty() {
                plan.frames = Some(logged.len());
            }
            let mut found: Vec<(psf_stacking::ids::ProjectId, psf_stacking::ids::TargetId)> =
                logged
                    .iter()
                    .filter_map(|stem| lights.get(&stem.to_lowercase()).copied())
                    .collect();
            found.sort_unstable();
            found.dedup();
            match found.as_slice() {
                [(project_id, target_id)] => {
                    plan.project_id = Some(*project_id);
                    plan.target_id = Some(*target_id);
                    plan.matched_by = Some("log".into());
                    if let Some(target) = targets.iter().find(|t| t.id == i64::from(*target_id)) {
                        plan.project = Some(target.project_name.clone());
                        plan.target = Some(target.name.clone());
                    }
                }
                [] => match match_existing_target(frame, &targets, radius) {
                    Some((index, how)) => {
                        let target = &targets[index];
                        plan.project_id =
                            psf_stacking::ids::ProjectId::try_from(target.project_id).ok();
                        plan.target_id = psf_stacking::ids::TargetId::try_from(target.id).ok();
                        plan.project = Some(target.project_name.clone());
                        plan.target = Some(target.name.clone());
                        plan.matched_by = Some(how.into());
                    }
                    None => {
                        plan.reason = Some(
                            "no target in the catalog has its lights, name or position".into(),
                        );
                    }
                },
                several => {
                    plan.reason = Some(format!(
                        "its lights belong to {} targets, and WBPP integrated them together",
                        several.len()
                    ));
                }
            }
            plans.push(plan);
        }
    }
    Ok((plans, other_versions))
}
