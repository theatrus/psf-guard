//! The calibration settings panel: one process-global block in the database
//! registry, shared by every database and both serving modes, with each
//! rig's own values beside it.
//!
//! GET is open to viewers so the panel can show the current values; PUT and
//! DELETE land in `requires_write`. A change applies immediately — the next
//! match, check, grade or stack uses it — and persists through the
//! registry, so browser and desktop modes read the same value after a
//! restart.
//!
//! A value comes from the light's rig when it has one, then the server's,
//! then the default (see [`psf_stacking::calibration::rules`]). Every value is
//! checked against [`psf_stacking::calibration::rules::fields`] here: a key the
//! list does not know, a value of the wrong kind or out of range is refused
//! with a message naming it.

use axum::{
    extract::{Path, State},
    Json,
};
use psf_guard_core::host::require_registry_path;
use psf_stacking::ids::ImageId;
use rusqlite::OpenFlags;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::host::CalibrationHost;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::{CalibrationSettings, DbRegistry, RigCalibrationSettings};
use psf_guard_core::host::update_registry;
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::calibration::overscan::{OverscanLevel, RigOverscan, SensorRegion};
use psf_stacking::calibration::rig_filters::RigFilters;
use psf_stacking::calibration::rules::{self, FieldSpec, RuleValues, SettingKey};
use psf_stacking::calibration::{DarkChoice, ExternalMasterPolicy};
use psf_stacking::ids::DatabaseId;
use psf_studio_core::filter_sets::{filter_choices, FilterChoices, FilterSets};

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "CalibrationSettings")]
pub struct CalibrationSettingsResponse {
    /// The configured override, absent when the library default applies.
    pub rotation_tolerance_deg: Option<f64>,
    /// What applies when no override is set, so the panel can label the
    /// placeholder honestly instead of hard-coding a number that drifts.
    pub default_rotation_tolerance_deg: f64,
    /// How masters built by other software are used. Always populated: the
    /// default is `prefer`.
    pub external_masters: ExternalMasterPolicy,
    pub flat_star_masking: bool,
    /// Days; absent when the default applies.
    pub dark_reach_days: Option<f64>,
    pub default_dark_reach_days: f64,
    /// Frames; absent when the default applies.
    pub complete_dark_frames: Option<usize>,
    pub default_complete_dark_frames: usize,
    /// Which darks a master starts from. Always populated: the default is
    /// `complete`.
    pub dark_choice: DarkChoice,
    /// Days; absent when the default applies, zero when the limit is lifted.
    pub flat_max_age_days: Option<f64>,
    pub default_flat_max_age_days: f64,
    /// Stacks leave out lights that cannot be calibrated.
    pub exclude_uncalibrated: bool,
    /// Every tunable setting, with its range, default and what changing it
    /// changes.
    pub fields: &'static [FieldSpec],
    /// The server's values, by key; a key not listed uses the default.
    #[ts(as = "BTreeMap<String, rules::RuleValue>")]
    pub rules: RuleValues,
    /// Every rig an open catalog records, and every rig with values of its
    /// own, by name.
    pub rigs: Vec<RigSettingsView>,
    /// The filter sets a rig can have.
    pub filter_choices: FilterChoices,
}

/// One rig, and the values it sets for itself.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "CalibrationRigSettings")]
pub struct RigSettingsView {
    pub rig_uuid: String,
    pub name: String,
    /// Its frame size and binning, which tell two rigs of one name apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    /// The databases that record it, by name.
    pub databases: Vec<String>,
    /// The same databases by id, in the same order, so Settings › Rigs can
    /// link each catalog to the calibration rigs it records.
    pub database_ids: Vec<DatabaseId>,
    /// Calibration frames those databases hold from it.
    pub frames: usize,
    /// Its own values; a key not listed inherits.
    #[ts(as = "BTreeMap<String, rules::RuleValue>")]
    pub rules: RuleValues,
    /// The camera its frames name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub camera: Option<String>,
    /// Its raw frame size and binning, which an overscan setting must fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sensor: Option<RigSensor>,
    /// Its overscan setting, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub overscan: Option<OverscanView>,
    /// The filters its images are taken through, when a person set them.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub filters: Option<FilterSets>,
}

/// A rig's raw frame size and binning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct RigSensor {
    pub width: usize,
    pub height: usize,
    pub binning_x: i64,
    pub binning_y: i64,
}

/// A rig's overscan setting as the panel edits it: regions as one-based FITS
/// sections, `[x1:x2,y1:y2]`, the form `TRIMSEC` and `BIASSEC` take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "RigOverscan")]
pub struct OverscanView {
    /// The optical area kept for calibration and stacking.
    pub image: String,
    /// Regions whose level is subtracted; empty trims only.
    #[serde(default)]
    pub bias: Vec<String>,
    #[serde(default)]
    pub level: OverscanLevel,
    #[serde(default)]
    pub hide_in_viewer: bool,
}

impl From<&RigOverscan> for OverscanView {
    fn from(setting: &RigOverscan) -> Self {
        Self {
            image: setting.image.fits_section(),
            bias: setting
                .bias
                .iter()
                .map(|region| region.fits_section())
                .collect(),
            level: setting.level,
            hide_in_viewer: setting.hide_in_viewer,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRigOverscanRequest {
    /// The rig's name as the panel showed it.
    #[serde(default)]
    pub name: Option<String>,
    /// The optical area, as a FITS section.
    pub image: String,
    /// Overscan regions, as FITS sections; empty trims only.
    #[serde(default)]
    pub bias: Vec<String>,
    #[serde(default)]
    pub level: OverscanLevel,
    #[serde(default)]
    pub hide_in_viewer: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRigFiltersRequest {
    /// The rig's name as the panel showed it.
    #[serde(default)]
    pub name: Option<String>,
    /// The LRGB filters; absent when they are not set.
    #[serde(default)]
    pub lrgb: Option<String>,
    /// The narrowband filters; absent when they are not set.
    #[serde(default)]
    pub narrowband: Option<String>,
}

/// The rig an image was taken with, as its file's header records it, with
/// what the rig's settings add that the file does not record.
#[derive(Debug, Serialize)]
pub struct ImageRig {
    pub rig_uuid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telescope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// The filters set for the rig; empty when none are.
    pub filters: FilterSets,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCalibrationSettingsRequest {
    /// Degrees. Omitted preserves the saved value; `null` restores the
    /// default.
    #[serde(default, deserialize_with = "present")]
    pub rotation_tolerance_deg: Option<Option<f64>>,
    /// Omitted preserves the saved policy.
    #[serde(default)]
    pub external_masters: Option<ExternalMasterPolicy>,
    /// Omitted preserves the existing setting, including requests from older clients.
    #[serde(default)]
    pub flat_star_masking: Option<bool>,
    /// Days. Omitted preserves the saved value; `null` restores the default.
    #[serde(default, deserialize_with = "present")]
    pub dark_reach_days: Option<Option<f64>>,
    /// Frames. Omitted preserves the saved value; `null` restores the default.
    #[serde(default, deserialize_with = "present")]
    pub complete_dark_frames: Option<Option<usize>>,
    /// Omitted preserves the saved choice.
    #[serde(default)]
    pub dark_choice: Option<DarkChoice>,
    /// Days, zero for no limit. Omitted preserves the saved value; `null`
    /// restores the default.
    #[serde(default, deserialize_with = "present")]
    pub flat_max_age_days: Option<Option<f64>>,
    /// Omitted preserves the existing setting.
    #[serde(default)]
    pub exclude_uncalibrated: Option<bool>,
    /// Any setting of [`rules::fields`], by key. A key left out keeps its
    /// value; `null` restores the default.
    #[serde(default)]
    pub rules: Option<serde_json::Map<String, Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRigSettingsRequest {
    /// The rig's name as the panel showed it, kept to name the rig when no
    /// open catalog holds it.
    #[serde(default)]
    pub name: Option<String>,
    /// Every value the rig sets for itself, replacing what it set before.
    /// A key left out, or `null`, inherits.
    pub rules: serde_json::Map<String, Value>,
}

/// A field that was sent, `null` included, as opposed to one left out.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// The longest rig name kept.
pub const MAX_RIG_NAME: usize = 200;

/// A stored value as the panel should see it: only what this build can read
/// and would apply.
fn readable_values(values: &RuleValues) -> RuleValues {
    values
        .iter()
        .filter(|(key, value)| {
            key.parse::<SettingKey>()
                .is_ok_and(|key| key.field().validate(value).is_ok())
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn current_response(
    settings: Option<&CalibrationSettings>,
    rigs: Vec<RigSettingsView>,
) -> CalibrationSettingsResponse {
    let values = settings
        .map(|settings| readable_values(&settings.rules))
        .unwrap_or_default();
    let number = |key: SettingKey| values.get(key.as_str()).and_then(Value::as_f64);
    let resolved = rules::RuleBook::new(values.clone(), BTreeMap::new()).global();
    CalibrationSettingsResponse {
        rotation_tolerance_deg: number(SettingKey::RotationToleranceDeg),
        default_rotation_tolerance_deg: seiza_calibration::MatchTolerances::default().rotation_deg,
        external_masters: resolved.external_masters,
        flat_star_masking: settings
            .and_then(|settings| settings.flat_star_masking)
            .unwrap_or(false),
        dark_reach_days: number(SettingKey::DarkReachDays),
        default_dark_reach_days: psf_stacking::calibration::DEFAULT_DARK_REACH_DAYS,
        complete_dark_frames: values
            .get(SettingKey::CompleteDarkFrames.as_str())
            .and_then(Value::as_u64)
            .map(|frames| frames as usize),
        default_complete_dark_frames: psf_stacking::calibration::DEFAULT_COMPLETE_DARK_FRAMES,
        dark_choice: resolved.dark_choice,
        flat_max_age_days: number(SettingKey::FlatMaxAgeDays),
        default_flat_max_age_days: psf_stacking::calibration::DEFAULT_FLAT_MAX_AGE_DAYS,
        exclude_uncalibrated: settings
            .and_then(|settings| settings.exclude_uncalibrated)
            .unwrap_or(false),
        fields: rules::fields(),
        rules: values,
        rigs,
        filter_choices: filter_choices(),
    }
}

/// Check one value against its setting; `null` passes as "unset".
fn checked(key: &str, value: &Value) -> Result<(), AppError> {
    let setting: SettingKey = key
        .parse()
        .map_err(|_| AppError::BadRequest(format!("unknown calibration setting `{key}`")))?;
    if value.is_null() {
        return Ok(());
    }
    setting
        .field()
        .validate(value)
        .map_err(AppError::BadRequest)?;
    rules::stacker_accepts(setting, value).map_err(AppError::BadRequest)
}

/// The global edits a request makes, key to new value (`None` clears),
/// every one checked.
fn global_edits(
    request: &UpdateCalibrationSettingsRequest,
) -> Result<Vec<(String, Option<Value>)>, AppError> {
    let mut edits: Vec<(String, Option<Value>)> = Vec::new();
    let mut set = |key: &str, value: Option<Value>| edits.push((key.to_string(), value));
    if let Some(sent) = request.rotation_tolerance_deg {
        set(
            SettingKey::RotationToleranceDeg.as_str(),
            sent.map(Value::from),
        );
    }
    if let Some(policy) = request.external_masters {
        set(
            SettingKey::ExternalMasters.as_str(),
            Some(Value::from(policy.as_str())),
        );
    }
    if let Some(sent) = request.dark_reach_days {
        set(SettingKey::DarkReachDays.as_str(), sent.map(Value::from));
    }
    if let Some(sent) = request.complete_dark_frames {
        set(
            SettingKey::CompleteDarkFrames.as_str(),
            sent.map(Value::from),
        );
    }
    if let Some(choice) = request.dark_choice {
        set(
            SettingKey::DarkChoice.as_str(),
            Some(serde_json::to_value(choice).expect("a choice serializes")),
        );
    }
    if let Some(sent) = request.flat_max_age_days {
        set(SettingKey::FlatMaxAgeDays.as_str(), sent.map(Value::from));
    }
    if let Some(values) = &request.rules {
        for (key, value) in values {
            set(key, (!value.is_null()).then(|| value.clone()));
        }
    }
    for (key, value) in &edits {
        checked(key, value.as_ref().unwrap_or(&Value::Null))?;
    }
    Ok(edits)
}

/// A default is not written down, so a registry that only ever held
/// defaults stays clean and older builds see nothing new.
fn apply_edits(values: &mut RuleValues, edits: Vec<(String, Option<Value>)>) {
    for (key, value) in edits {
        let is_default = value
            .as_ref()
            .zip(key.parse::<SettingKey>().ok())
            .is_some_and(|(value, key)| key.field().is_default(value));
        match value {
            Some(value) if !is_default => {
                values.insert(key, value);
            }
            _ => {
                values.remove(&key);
            }
        }
    }
}

/// Keep `calibration` only when it holds anything.
fn tidy(settings: CalibrationSettings) -> Option<CalibrationSettings> {
    (settings != CalibrationSettings::default()).then_some(settings)
}

/// The registry's calibration block as it stands, or none.
fn load_settings<H: CalibrationHost>(state: &H) -> Result<Option<CalibrationSettings>, AppError> {
    // A server without a persistent registry still has a current value: the
    // default. The panel shows it read-only rather than erroring.
    match require_registry_path(state) {
        Ok(path) => Ok(DbRegistry::load_or_init(&path)
            .map_err(|error| AppError::InternalError(error.to_string()))?
            .calibration),
        Err(_) => Ok(None),
    }
}

/// Every rig the open catalogs record, merged by UUID, with every rig that
/// has values of its own; rigs with values first, then by name.
async fn rig_views<H: CalibrationHost>(
    state: &Arc<H>,
    settings: Option<&CalibrationSettings>,
) -> Vec<RigSettingsView> {
    merge_rig_views(catalog_rigs(state).await, settings)
}

/// The rigs each open catalog records, as (database id, database name,
/// rigs). A catalog that cannot be read lists none.
pub async fn catalog_rigs<H: CalibrationHost>(
    state: &Arc<H>,
) -> Vec<(
    DatabaseId,
    String,
    Vec<psf_stacking::calibration::RigListing>,
)> {
    let catalogs: Vec<(DatabaseId, String, String)> = state
        .all_databases()
        .iter()
        .map(|ctx| {
            (
                ctx.catalog().id.clone(),
                ctx.catalog().name.clone(),
                ctx.catalog().database_path.clone(),
            )
        })
        .collect();
    tokio::task::spawn_blocking(move || {
        catalogs
            .into_iter()
            .filter_map(|(id, name, path)| {
                let conn =
                    psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
                        &path,
                        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
                    )
                    .ok()?;
                match psf_stacking::calibration::rig_listing(&conn) {
                    Ok(rigs) => Some((id, name, rigs)),
                    Err(error) => {
                        tracing::debug!("listing rigs in {path}: {error:#}");
                        None
                    }
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

/// Merges each catalog's rigs by UUID, keeping the catalogs that record a
/// rig by name and by id, then adds the rigs with values of their own.
fn merge_rig_views(
    listed: Vec<(
        DatabaseId,
        String,
        Vec<psf_stacking::calibration::RigListing>,
    )>,
    settings: Option<&CalibrationSettings>,
) -> Vec<RigSettingsView> {
    let mut views: BTreeMap<String, RigSettingsView> = BTreeMap::new();
    for (database_id, database, rigs) in listed {
        for rig in rigs {
            let view = views
                .entry(rig.rig_uuid.clone())
                .or_insert_with(|| RigSettingsView {
                    rig_uuid: rig.rig_uuid.clone(),
                    name: rig.name.clone(),
                    detail: rig_detail(&rig),
                    databases: Vec::new(),
                    database_ids: Vec::new(),
                    frames: 0,
                    rules: RuleValues::new(),
                    camera: rig.camera.clone(),
                    sensor: rig_sensor(&rig),
                    overscan: None,
                    filters: None,
                });
            view.frames += rig.frames;
            if !view.database_ids.contains(&database_id) {
                view.databases.push(database.clone());
                view.database_ids.push(database_id.clone());
            }
        }
    }
    for (uuid, rig) in settings
        .map(|settings| &settings.rigs)
        .into_iter()
        .flatten()
    {
        let view = views
            .entry(uuid.clone())
            .or_insert_with(|| RigSettingsView {
                rig_uuid: uuid.clone(),
                name: rig.name.clone().unwrap_or_else(|| "Unnamed rig".into()),
                detail: None,
                databases: Vec::new(),
                database_ids: Vec::new(),
                frames: 0,
                rules: RuleValues::new(),
                camera: None,
                sensor: None,
                overscan: None,
                filters: None,
            });
        view.rules = readable_values(&rig.rules);
    }
    for (uuid, setting) in settings
        .map(|settings| &settings.overscan)
        .into_iter()
        .flatten()
    {
        let view = views
            .entry(uuid.clone())
            .or_insert_with(|| RigSettingsView {
                rig_uuid: uuid.clone(),
                name: setting.name.clone().unwrap_or_else(|| "Unnamed rig".into()),
                detail: Some(format!(
                    "{}×{} · bin {}×{}",
                    setting.width, setting.height, setting.binning_x, setting.binning_y
                )),
                databases: Vec::new(),
                database_ids: Vec::new(),
                frames: 0,
                rules: RuleValues::new(),
                camera: setting.camera.clone(),
                sensor: Some(RigSensor {
                    width: setting.width,
                    height: setting.height,
                    binning_x: setting.binning_x,
                    binning_y: setting.binning_y,
                }),
                overscan: None,
                filters: None,
            });
        view.overscan = Some(OverscanView::from(setting));
    }
    for (uuid, filters) in settings
        .map(|settings| &settings.filters)
        .into_iter()
        .flatten()
    {
        let view = views
            .entry(uuid.clone())
            .or_insert_with(|| RigSettingsView {
                rig_uuid: uuid.clone(),
                name: filters.name.clone().unwrap_or_else(|| "Unnamed rig".into()),
                detail: None,
                databases: Vec::new(),
                database_ids: Vec::new(),
                frames: 0,
                rules: RuleValues::new(),
                camera: None,
                sensor: None,
                overscan: None,
                filters: None,
            });
        view.filters = Some(filters.sets.known()).filter(|sets| !sets.is_empty());
    }
    let mut views: Vec<RigSettingsView> = views.into_values().collect();
    let plain = |view: &RigSettingsView| {
        view.rules.is_empty() && view.overscan.is_none() && view.filters.is_none()
    };
    views.sort_by(|left, right| {
        plain(left)
            .cmp(&plain(right))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.rig_uuid.cmp(&right.rig_uuid))
    });
    views
}

/// A rig's raw frame size and binning, when its frames recorded a size.
fn rig_sensor(rig: &psf_stacking::calibration::RigListing) -> Option<RigSensor> {
    let (width, height) = rig
        .width
        .zip(rig.height)
        .filter(|(width, height)| *width > 0 && *height > 0)?;
    let binning_x = rig.binning_x.unwrap_or(1);
    Some(RigSensor {
        width: width as usize,
        height: height as usize,
        binning_x,
        binning_y: rig.binning_y.unwrap_or(binning_x),
    })
}

pub fn rig_detail(rig: &psf_stacking::calibration::RigListing) -> Option<String> {
    let size = rig
        .width
        .zip(rig.height)
        .filter(|(width, height)| *width > 0 && *height > 0)
        .map(|(width, height)| format!("{width}×{height}"));
    let binning = rig
        .binning_x
        .map(|x| format!("bin {x}×{}", rig.binning_y.unwrap_or(x)));
    let parts: Vec<String> = [size, binning].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

async fn respond<H: CalibrationHost>(
    state: &Arc<H>,
    settings: Option<CalibrationSettings>,
) -> Json<ApiResponse<CalibrationSettingsResponse>> {
    let rigs = rig_views(state, settings.as_ref()).await;
    Json(ApiResponse::success(current_response(
        settings.as_ref(),
        rigs,
    )))
}

/// The most rigs that may have values of their own. Far more than any
/// observatory has, and a bound on what one editor can make the registry
/// hold.
const MAX_RIGS: usize = 256;

/// Writes of the calibration block, numbered in the order they were made
/// under the registry's lock.
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// The newest write put in force.
static APPLIED: Mutex<u64> = Mutex::new(0);

/// Change the calibration block, save the registry, and only once it is
/// saved put the settings in force. A save that fails changes nothing in
/// force. Writes go into force in the order they were saved: a write that
/// lost the race to a newer one is already part of it, so it is skipped.
async fn save_and_apply<H: CalibrationHost>(
    state: &Arc<H>,
    edit: impl FnOnce(&mut CalibrationSettings) -> Result<(), AppError>,
) -> Result<Option<CalibrationSettings>, AppError> {
    let (written, calibration) = update_registry(state, |registry| {
        let mut settings = registry.calibration.clone().unwrap_or_default();
        edit(&mut settings)?;
        registry.calibration = tidy(settings);
        Ok((
            WRITTEN.fetch_add(1, Ordering::SeqCst) + 1,
            registry.calibration.clone(),
        ))
    })
    .await?;
    let mut applied = APPLIED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if written > *applied {
        apply(state, calibration.as_ref());
        *applied = written;
    }
    Ok(calibration)
}

/// Put the saved settings in force and judge what they decide again: grades
/// when a setting grading reads changed (the health pass follows the
/// grading), else only the lights' health. No pixels are read for either.
fn apply<H: CalibrationHost>(state: &Arc<H>, settings: Option<&CalibrationSettings>) {
    let before = psf_stacking::calibration::rule_book();
    psf_stacking::calibration::configure(settings);
    let after = psf_stacking::calibration::rule_book();
    if before.grades_differ(&after) {
        crate::quality::request_all(state);
    } else {
        crate::health::request_all(state);
    }
    // Grouping regroups from the stored measurements as soon as it is read;
    // only a rig whose new grouping asks for something not measured yet
    // (switched from time to measured) has pixels read, by the flat job.
    crate::flat_measure::settings_changed(state, &before, &after);
}

/// GET /api/settings/calibration
pub async fn get_calibration_settings<H: CalibrationHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let settings = load_settings(&*state)?;
    Ok(respond(&state, settings).await)
}

/// PUT /api/settings/calibration
pub async fn update_calibration_settings<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateCalibrationSettingsRequest>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let edits = global_edits(&request)?;
    let calibration = save_and_apply(&state, |settings| {
        apply_edits(&mut settings.rules, edits);
        if let Some(masking) = request.flat_star_masking {
            settings.flat_star_masking = masking.then_some(true);
        }
        if let Some(exclude) = request.exclude_uncalibrated {
            settings.exclude_uncalibrated = exclude.then_some(true);
        }
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

/// The registry's key for a rig: its UUID, as the library writes it.
pub fn rig_key(rig_uuid: &str) -> Result<String, AppError> {
    uuid::Uuid::parse_str(rig_uuid.trim())
        .map(|uuid| uuid.hyphenated().to_string())
        .map_err(|_| AppError::BadRequest(format!("`{rig_uuid}` is not a rig's UUID")))
}

/// PUT /api/settings/calibration/rigs/{rig_uuid}
pub async fn update_rig_calibration_settings<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Path(rig_uuid): Path<String>,
    Json(request): Json<UpdateRigSettingsRequest>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let key = rig_key(&rig_uuid)?;
    let name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    if name
        .as_ref()
        .is_some_and(|name| name.chars().count() > MAX_RIG_NAME)
    {
        return Err(AppError::BadRequest(format!(
            "a rig's name is at most {MAX_RIG_NAME} characters"
        )));
    }
    let mut values = RuleValues::new();
    for (field, value) in &request.rules {
        checked(field, value)?;
        if !value.is_null() {
            values.insert(field.clone(), value.clone());
        }
    }
    let calibration = save_and_apply(&state, |settings| {
        if values.is_empty() {
            settings.rigs.remove(&key);
        } else {
            if !settings.rigs.contains_key(&key) && settings.rigs.len() >= MAX_RIGS {
                return Err(AppError::BadRequest(format!(
                    "at most {MAX_RIGS} rigs can have settings of their own; let one \
                     inherit everything first"
                )));
            }
            settings.rigs.insert(
                key.clone(),
                RigCalibrationSettings {
                    name: name.clone(),
                    rules: values.clone(),
                },
            );
        }
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

/// DELETE /api/settings/calibration/rigs/{rig_uuid}: the rig inherits every
/// value again.
pub async fn delete_rig_calibration_settings<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Path(rig_uuid): Path<String>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let key = rig_key(&rig_uuid)?;
    let calibration = save_and_apply(&state, |settings| {
        settings.rigs.remove(&key);
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

/// Read a rig's overscan request into the setting it stores, for a rig of
/// `sensor`. The message explains a section that cannot be read or does not
/// fit.
fn overscan_setting(
    request: &UpdateRigOverscanRequest,
    name: Option<String>,
    camera: Option<String>,
    sensor: RigSensor,
) -> Result<RigOverscan, AppError> {
    let region = |what: &str, text: &str| -> Result<SensorRegion, AppError> {
        SensorRegion::from_fits_section(text).map_err(|_| {
            AppError::BadRequest(format!(
                "The {what} `{}` is not a FITS section. Write it as [x1:x2,y1:y2], \
                 counting from 1.",
                text.trim()
            ))
        })
    };
    let setting = RigOverscan {
        name,
        camera,
        width: sensor.width,
        height: sensor.height,
        binning_x: sensor.binning_x,
        binning_y: sensor.binning_y,
        image: region("optical area", &request.image)?,
        bias: request
            .bias
            .iter()
            .filter(|text| !text.trim().is_empty())
            .map(|text| region("overscan region", text))
            .collect::<Result<_, _>>()?,
        level: request.level,
        hide_in_viewer: request.hide_in_viewer,
    };
    psf_stacking::calibration::overscan::validate(&setting).map_err(AppError::BadRequest)?;
    Ok(setting)
}

/// PUT /api/settings/calibration/rigs/{rig_uuid}/overscan: trim the rig's
/// frames to an optical area and subtract the level of its overscan.
pub async fn update_rig_overscan<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Path(rig_uuid): Path<String>,
    Json(request): Json<UpdateRigOverscanRequest>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let key = rig_key(&rig_uuid)?;
    let saved = load_settings(&*state)?;
    let listed = catalog_rigs(&state)
        .await
        .into_iter()
        .flat_map(|(_, _, rigs)| rigs)
        .find(|rig| rig.rig_uuid == key);
    let stored = saved
        .as_ref()
        .and_then(|settings| settings.overscan.get(&key))
        .cloned();
    // The size and camera come from the catalog, or from the setting saved
    // before when no open catalog holds the rig any more.
    let (camera, sensor) = match (&listed, &stored) {
        (Some(rig), _) => (rig.camera.clone(), rig_sensor(rig)),
        (None, Some(stored)) => (
            stored.camera.clone(),
            Some(RigSensor {
                width: stored.width,
                height: stored.height,
                binning_x: stored.binning_x,
                binning_y: stored.binning_y,
            }),
        ),
        (None, None) => {
            return Err(AppError::NotFoundMessage(
                "No open catalog records this rig.".into(),
            ))
        }
    };
    let Some(sensor) = sensor else {
        return Err(AppError::BadRequest(
            "This rig's frames record no size, so overscan cannot be set for it.".into(),
        ));
    };
    let name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(MAX_RIG_NAME).collect::<String>())
        .or_else(|| listed.as_ref().map(|rig| rig.name.clone()));
    let setting = overscan_setting(&request, name, camera, sensor)?;
    let calibration = save_and_apply(&state, |settings| {
        if !settings.overscan.contains_key(&key) && settings.overscan.len() >= MAX_RIGS {
            return Err(AppError::BadRequest(format!(
                "At most {MAX_RIGS} rigs can have an overscan setting."
            )));
        }
        settings.overscan.insert(key.clone(), setting.clone());
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

/// The filters a request sets, each one this build offers. The message
/// explains a set that it does not.
fn requested_filters(request: &UpdateRigFiltersRequest) -> Result<FilterSets, AppError> {
    let asked = FilterSets {
        lrgb: request.lrgb.clone(),
        narrowband: request.narrowband.clone(),
    };
    let known = asked.known();
    for (what, asked, known) in [
        ("LRGB", &asked.lrgb, &known.lrgb),
        ("narrowband", &asked.narrowband, &known.narrowband),
    ] {
        if let (Some(asked), None) = (asked, known) {
            return Err(AppError::BadRequest(format!(
                "`{asked}` is not a set of {what} filters PSF Guard knows."
            )));
        }
    }
    Ok(known)
}

/// PUT /api/settings/calibration/rigs/{rig_uuid}/filters: the filters the
/// rig's images are taken through. A request with neither set removes them.
pub async fn update_rig_filters<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Path(rig_uuid): Path<String>,
    Json(request): Json<UpdateRigFiltersRequest>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let key = rig_key(&rig_uuid)?;
    let sets = requested_filters(&request)?;
    let name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(MAX_RIG_NAME).collect::<String>());
    let calibration = save_and_apply(&state, |settings| {
        if sets.is_empty() {
            settings.filters.remove(&key);
            return Ok(());
        }
        if !settings.filters.contains_key(&key) && settings.filters.len() >= MAX_RIGS {
            return Err(AppError::BadRequest(format!(
                "At most {MAX_RIGS} rigs can have filters."
            )));
        }
        settings
            .filters
            .insert(key.clone(), RigFilters { name, sets });
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

/// GET /api/db/{db_id}/images/{image_id}/rig: the rig an image was taken
/// with, and the filters set for it. PSF Studio asks for a stack's reference
/// frame, so a stack built before its rig's filters were set has them too.
pub async fn get_image_rig(
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(DatabaseId, ImageId)>,
) -> Result<Json<ApiResponse<ImageRig>>, AppError> {
    let (path, _) =
        psf_guard_stack_preview::catalog::resolve_astrometry_input(&ctx.stack_catalog(), image_id)
            .await?;
    let rig = tokio::task::spawn_blocking(move || image_rig(&path))
        .await
        .map_err(|error| AppError::InternalError(format!("Reading the image failed: {error}")))??;
    Ok(Json(ApiResponse::success(rig)))
}

/// The rig of the image file at `path`.
fn image_rig(path: &std::path::Path) -> Result<ImageRig, AppError> {
    let meta = psf_stacking::frame_headers::read_frame_meta(path);
    if !meta.readable {
        return Err(AppError::BadRequest(
            "The image's header could not be read.".into(),
        ));
    }
    Ok(ImageRig {
        rig_uuid: rules::light_rig_uuid(&meta),
        filters: psf_stacking::calibration::rig_filters::for_frame(&meta),
        telescope: meta.telescope,
        camera: meta.camera,
    })
}

/// DELETE /api/settings/calibration/rigs/{rig_uuid}/overscan: calibrate the
/// rig's frames whole again.
pub async fn delete_rig_overscan<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    Path(rig_uuid): Path<String>,
) -> Result<Json<ApiResponse<CalibrationSettingsResponse>>, AppError> {
    let key = rig_key(&rig_uuid)?;
    let calibration = save_and_apply(&state, |settings| {
        settings.overscan.remove(&key);
        Ok(())
    })
    .await?;
    Ok(respond(&state, calibration).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dark_reach_is_left_out_kept_or_cleared() {
        let left_out: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null}"#).unwrap();
        assert_eq!(left_out.dark_reach_days, None);
        let cleared: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null,"dark_reach_days":null}"#)
                .unwrap();
        assert_eq!(cleared.dark_reach_days, Some(None));
        let set: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null,"dark_reach_days":90}"#)
                .unwrap();
        assert_eq!(set.dark_reach_days, Some(Some(90.0)));
        let response = current_response(None, Vec::new());
        assert_eq!(response.dark_reach_days, None);
        assert_eq!(response.default_dark_reach_days, 183.0);
        assert_eq!(response.default_complete_dark_frames, 10);
        assert_eq!(response.default_flat_max_age_days, 60.0);
        let lifted: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null,"flat_max_age_days":0}"#)
                .unwrap();
        assert_eq!(lifted.flat_max_age_days, Some(Some(0.0)));
        assert!(!response.exclude_uncalibrated, "off unless turned on");
        assert_eq!(lifted.exclude_uncalibrated, None);
        assert_eq!(response.dark_choice, DarkChoice::Complete);
        assert_eq!(lifted.dark_choice, None, "left out keeps the saved choice");
        let nearest: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null,"dark_choice":"nearest"}"#)
                .unwrap();
        assert_eq!(nearest.dark_choice, Some(DarkChoice::Nearest));
    }

    #[test]
    fn a_left_out_rotation_keeps_its_value_and_null_clears_it() {
        let left_out: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"flat_star_masking":true}"#).unwrap();
        assert_eq!(left_out.rotation_tolerance_deg, None);
        assert!(global_edits(&left_out).unwrap().is_empty());
        let cleared: UpdateCalibrationSettingsRequest =
            serde_json::from_str(r#"{"rotation_tolerance_deg":null}"#).unwrap();
        assert_eq!(
            global_edits(&cleared).unwrap(),
            vec![("rotation_tolerance_deg".to_string(), None)]
        );
    }

    #[test]
    fn flat_star_masking_defaults_off_and_settings_keep_it() {
        assert!(!current_response(None, Vec::new()).flat_star_masking);
        let settings = CalibrationSettings {
            flat_star_masking: Some(true),
            ..Default::default()
        };
        assert!(current_response(Some(&settings), Vec::new()).flat_star_masking);
    }

    #[test]
    fn an_unknown_key_or_value_is_refused_with_its_name() {
        assert!(
            serde_json::from_str::<UpdateCalibrationSettingsRequest>(r#"{"rotation":2}"#).is_err(),
            "unknown top-level keys are refused"
        );
        let unknown: UpdateCalibrationSettingsRequest =
            serde_json::from_value(json!({"rules": {"dark_temperatur_c": 2}})).unwrap();
        match global_edits(&unknown) {
            Err(AppError::BadRequest(message)) => assert!(message.contains("dark_temperatur_c")),
            other => panic!("expected a refusal, got {other:?}"),
        }
        for (key, value) in [
            ("dark_temperature_tolerance_c", json!(25)),
            ("dark_temperature_tolerance_c", json!("2")),
            ("thin_master_frames", json!(1)),
            ("thin_master_frames", json!(3.5)),
            ("check_no_flat", json!("poor")),
            ("use_darks", json!("no")),
            ("external_masters", json!("sometimes")),
            ("grade_flat_dim", json!({"suspect": 0.01, "poor": 0.05})),
            ("grade_flat_illumination", json!(0.05)),
        ] {
            let request: UpdateCalibrationSettingsRequest =
                serde_json::from_value(json!({ "rules": { key: value } })).unwrap();
            assert!(
                matches!(global_edits(&request), Err(AppError::BadRequest(_))),
                "{key} = {value} is refused"
            );
        }
        let legacy: UpdateCalibrationSettingsRequest =
            serde_json::from_value(json!({"rotation_tolerance_deg": 200})).unwrap();
        assert!(matches!(
            global_edits(&legacy),
            Err(AppError::BadRequest(_))
        ));
        let good: UpdateCalibrationSettingsRequest = serde_json::from_value(json!({
            "rules": {
                "dark_temperature_tolerance_c": 2,
                "check_no_flat": "advisory",
                "grade_flat_dim": {"suspect": 0.05, "poor": null},
                "thin_master_frames": null,
            }
        }))
        .unwrap();
        assert_eq!(global_edits(&good).unwrap().len(), 4);
    }

    #[test]
    fn a_default_is_not_written_down() {
        let mut values = RuleValues::new();
        apply_edits(
            &mut values,
            vec![
                ("dark_reach_days".into(), Some(json!(90))),
                ("rotation_tolerance_deg".into(), Some(json!(2.0))),
                ("check_no_flat".into(), Some(json!("flag"))),
            ],
        );
        assert_eq!(values.keys().collect::<Vec<_>>(), vec!["dark_reach_days"]);
        apply_edits(&mut values, vec![("dark_reach_days".into(), None)]);
        assert!(values.is_empty());
        assert_eq!(tidy(CalibrationSettings::default()), None);
    }

    #[test]
    fn a_rig_key_must_be_a_uuid() {
        assert_eq!(
            rig_key("5A1E0000-0000-5000-8000-000000000001").unwrap(),
            "5a1e0000-0000-5000-8000-000000000001"
        );
        assert!(rig_key("../../etc").is_err());
        let request: Result<UpdateRigSettingsRequest, _> =
            serde_json::from_value(json!({"rules": {}, "colour": "red"}));
        assert!(request.is_err(), "unknown keys are refused");
    }

    fn overscan_request(image: &str, bias: &[&str]) -> UpdateRigOverscanRequest {
        serde_json::from_value(json!({
            "image": image,
            "bias": bias,
            "level": "row",
            "hide_in_viewer": true,
        }))
        .unwrap()
    }

    const QHY600: RigSensor = RigSensor {
        width: 9600,
        height: 6422,
        binning_x: 1,
        binning_y: 1,
    };

    #[test]
    fn an_overscan_request_reads_fits_sections_and_checks_them_against_the_rig() {
        let setting = overscan_setting(
            &overscan_request("[25:9600,1:6388]", &["[1:20,1:6388]", "  "]),
            Some("RASA".into()),
            Some("QHY600M".into()),
            QHY600,
        )
        .unwrap();
        assert_eq!(
            setting.image,
            SensorRegion {
                x: 24,
                y: 0,
                width: 9576,
                height: 6388
            }
        );
        assert_eq!(setting.bias.len(), 1);
        assert_eq!(setting.level, OverscanLevel::Row);
        assert!(setting.hide_in_viewer);
        assert_eq!((setting.width, setting.height), (9600, 6422));
        // The view sends back what was entered.
        let view = OverscanView::from(&setting);
        assert_eq!(view.image, "[25:9600,1:6388]");
        assert_eq!(view.bias, vec!["[1:20,1:6388]".to_string()]);

        let unreadable =
            overscan_setting(&overscan_request("25:9600", &[]), None, None, QHY600).unwrap_err();
        assert!(
            matches!(&unreadable, AppError::BadRequest(message) if message.contains("is not a FITS section"))
        );
        let outside = overscan_setting(
            &overscan_request("[1:9700,1:6388]", &[]),
            None,
            None,
            QHY600,
        )
        .unwrap_err();
        assert!(
            matches!(&outside, AppError::BadRequest(message) if message.contains("does not fit a 9600x6422 sensor"))
        );
        let overlapping = overscan_setting(
            &overscan_request("[1:9600,1:6388]", &["[1:20,1:6388]"]),
            None,
            None,
            QHY600,
        )
        .unwrap_err();
        assert!(
            matches!(&overlapping, AppError::BadRequest(message) if message.contains("overlaps the optical area"))
        );
    }

    #[test]
    fn a_rig_with_overscan_is_listed_with_its_setting_and_sensor() {
        let setting = overscan_setting(
            &overscan_request("[25:9600,1:6388]", &["[1:20,1:6388]"]),
            Some("RASA · QHY600M".into()),
            Some("QHY600M".into()),
            QHY600,
        )
        .unwrap();
        let settings = CalibrationSettings {
            overscan: BTreeMap::from([("u9".to_string(), setting)]),
            ..Default::default()
        };
        let views = merge_rig_views(Vec::new(), Some(&settings));
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].name, "RASA · QHY600M");
        assert_eq!(views[0].sensor, Some(QHY600));
        assert_eq!(views[0].camera.as_deref(), Some("QHY600M"));
        assert_eq!(
            views[0].overscan.as_ref().unwrap().image,
            "[25:9600,1:6388]"
        );
    }

    #[test]
    fn an_image_s_rig_has_the_filters_set_for_it() {
        use psf_stacking::calibration::rig_filters;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("light.fits");
        psf_stacking::test_support::write_test_fits(&path, "LIGHT", 1);
        let bare = image_rig(&path).unwrap();
        assert!(bare.filters.is_empty());
        assert_eq!(bare.camera.as_deref(), Some("Camera"));
        let sets = FilterSets {
            lrgb: Some("chroma".into()),
            narrowband: None,
        };
        rig_filters::set_test_settings(Some(BTreeMap::from([(
            bare.rig_uuid.clone(),
            RigFilters {
                name: None,
                sets: sets.clone(),
            },
        )])));
        let rig = image_rig(&path);
        rig_filters::set_test_settings(None);
        assert_eq!(
            serde_json::to_value(rig.unwrap()).unwrap(),
            serde_json::json!({
                "rig_uuid": bare.rig_uuid,
                "telescope": "Scope",
                "camera": "Camera",
                "filters": { "lrgb": "chroma" },
            })
        );
        assert!(image_rig(&folder.path().join("missing.fits")).is_err());
    }

    #[test]
    fn a_rig_names_every_catalog_that_records_it_by_name_and_id() {
        let rig = |uuid: &str, frames| psf_stacking::calibration::RigListing {
            rig_uuid: uuid.into(),
            name: "C925".into(),
            camera: Some("ASI2600MM Pro".into()),
            width: Some(6248),
            height: Some(4176),
            binning_x: Some(1),
            binning_y: Some(1),
            frames,
        };
        let views = merge_rig_views(
            vec![
                ("db-a".into(), "C925".into(), vec![rig("u1", 10)]),
                ("db-b".into(), "C925 copy".into(), vec![rig("u1", 5)]),
            ],
            None,
        );
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].databases, vec!["C925", "C925 copy"]);
        assert_eq!(views[0].database_ids, vec!["db-a", "db-b"]);
        assert_eq!(views[0].frames, 15);
    }

    #[test]
    fn the_response_lists_only_values_this_build_reads() {
        let settings = CalibrationSettings {
            rules: [
                ("dark_choice".to_string(), json!("by_gain")),
                ("dark_reach_days".to_string(), json!(90)),
                ("from_the_future".to_string(), json!(true)),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let response = current_response(Some(&settings), Vec::new());
        assert_eq!(
            response.rules.keys().collect::<Vec<_>>(),
            vec!["dark_reach_days"]
        );
        assert_eq!(response.dark_reach_days, Some(90.0));
        assert_eq!(response.dark_choice, DarkChoice::Complete);
        assert!(response.fields.len() > 30);
    }
}
