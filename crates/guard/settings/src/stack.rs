//! Process-wide stack preview settings, persisted in the registry and applied
//! without a restart: the automatic refresh policy, the method every stack
//! integrates its frames with, which of its passes run on the GPU, and what
//! happens to lights from several telescopes.

use psf_guard_core::db_registry::{DbRegistry, StackAutomationSettings};
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::update_registry;
use psf_guard_stack_preview::automatic::{
    self, AutomationPolicy, MAX_DELAY_MINUTES, MAX_NEW_CHANNEL_WINDOW_DAYS,
};
use psf_guard_stack_preview::host::StackHost;

use axum::{extract::State, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_stacking::choices::ChoiceGroup;
use psf_stacking::stacking::{gpu, method, StackGpu, StackMethod};
use psf_stacking::telescopes::{self, TelescopeStacking};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What the stacking and worker settings need beyond stack previews: the
/// worker shares from the server's config file, and a way to apply new ones.
pub trait WorkerSettingsHost: StackHost {
    /// The worker policy from the server's config file, before Settings.
    fn configured_worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy;
    /// Put the shares chosen in Settings over the config file's policy, for
    /// every pool sized from now on.
    fn apply_worker_settings(&self, settings: Option<&psf_guard_core::db_registry::WorkerSettings>);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StackAutomationSettings")]
pub struct StackSettingsResponse {
    /// Remembered stack previews rebuild on their own when frames arrive, a
    /// sync lands, or grades change.
    pub automatic_previews: bool,
    /// Minutes an arrival or sync settles before the refresh runs.
    pub arrival_delay_minutes: u32,
    /// Minutes a grade change settles before the refresh runs.
    pub grade_delay_minutes: u32,
    pub default_arrival_delay_minutes: u32,
    pub default_grade_delay_minutes: u32,
    pub max_delay_minutes: u32,
    /// Automatic refreshes also stack channels with no stack yet, once one
    /// of their frames is recent.
    pub build_new_channels: bool,
    /// Days back a new channel's frames may reach; 0 takes any age.
    pub new_channel_window_days: u32,
    pub default_new_channel_window_days: u32,
    /// A refreshed stack gets the processing its previous revision showed.
    pub reapply_processing: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateStackSettingsRequest {
    pub automatic_previews: bool,
    /// Omitted keeps the current delay.
    #[serde(default)]
    pub arrival_delay_minutes: Option<u32>,
    #[serde(default)]
    pub grade_delay_minutes: Option<u32>,
    /// Omitted keeps the current choice.
    #[serde(default)]
    pub build_new_channels: Option<bool>,
    /// Omitted keeps the current window; 0 takes any age.
    #[serde(default)]
    pub new_channel_window_days: Option<u32>,
    /// Omitted keeps the current choice.
    #[serde(default)]
    pub reapply_processing: Option<bool>,
}

fn response(policy: AutomationPolicy) -> StackSettingsResponse {
    let defaults = AutomationPolicy::default();
    StackSettingsResponse {
        automatic_previews: policy.enabled,
        arrival_delay_minutes: policy.arrival_delay_minutes,
        grade_delay_minutes: policy.grade_delay_minutes,
        default_arrival_delay_minutes: defaults.arrival_delay_minutes,
        default_grade_delay_minutes: defaults.grade_delay_minutes,
        max_delay_minutes: MAX_DELAY_MINUTES,
        build_new_channels: policy.build_new_channels,
        new_channel_window_days: policy.new_channel_window_days,
        default_new_channel_window_days: automatic::DEFAULT_NEW_CHANNEL_WINDOW_DAYS,
        reapply_processing: policy.reapply_processing,
    }
}

/// GET /api/settings/stacking
pub async fn get_stack_settings<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<StackSettingsResponse>>, AppError> {
    // A server without a persistent registry still has a current value: what
    // the scheduler runs with now.
    let policy = match require_registry_path(&state) {
        Ok(path) => DbRegistry::load_or_init(&path)
            .map_err(|error| AppError::InternalError(error.to_string()))?
            .stacking
            .as_ref()
            .map(AutomationPolicy::from_settings)
            .unwrap_or_default(),
        Err(_) => automatic::policy(),
    };
    Ok(Json(ApiResponse::success(response(policy))))
}

/// What one update asks the policy to become, over what is stored now.
fn requested_policy(
    request: &UpdateStackSettingsRequest,
    current: Option<&StackAutomationSettings>,
) -> Result<AutomationPolicy, AppError> {
    let current = current
        .map(AutomationPolicy::from_settings)
        .unwrap_or_default();
    let policy = AutomationPolicy {
        enabled: request.automatic_previews,
        arrival_delay_minutes: request
            .arrival_delay_minutes
            .unwrap_or(current.arrival_delay_minutes),
        grade_delay_minutes: request
            .grade_delay_minutes
            .unwrap_or(current.grade_delay_minutes),
        build_new_channels: request
            .build_new_channels
            .unwrap_or(current.build_new_channels),
        new_channel_window_days: request
            .new_channel_window_days
            .unwrap_or(current.new_channel_window_days),
        reapply_processing: request
            .reapply_processing
            .unwrap_or(current.reapply_processing),
    };
    if policy.new_channel_window_days > MAX_NEW_CHANNEL_WINDOW_DAYS {
        return Err(AppError::BadRequest(format!(
            "the new-channel window must be at most {MAX_NEW_CHANNEL_WINDOW_DAYS} days, or 0 for any age"
        )));
    }
    for (label, minutes) in [
        ("arrival", policy.arrival_delay_minutes),
        ("grade", policy.grade_delay_minutes),
    ] {
        if !(1..=MAX_DELAY_MINUTES).contains(&minutes) {
            return Err(AppError::BadRequest(format!(
                "the {label} delay must be between 1 and {MAX_DELAY_MINUTES} minutes"
            )));
        }
    }
    Ok(policy)
}

/// How stacks are built, apart from when: each part is edited on its own,
/// and kept with the others in one registry entry.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Building {
    method: StackMethod,
    gpu: StackGpu,
    telescopes: TelescopeStacking,
}

impl Building {
    fn stored(settings: Option<&StackAutomationSettings>) -> Self {
        let Some(settings) = settings else {
            return Self::default();
        };
        Self {
            method: settings.method.unwrap_or_default(),
            gpu: settings.gpu.map(StackGpu::clamped).unwrap_or_default(),
            telescopes: settings.telescopes.unwrap_or_default(),
        }
    }
}

/// The registry entry for a policy and how stacks are built: nothing at all
/// when everything is the default, so a registry that only ever held
/// defaults stays clean.
fn stored(policy: AutomationPolicy, building: Building) -> Option<StackAutomationSettings> {
    let defaults = AutomationPolicy::default();
    let usual = Building::default();
    (policy != defaults || building != usual).then_some(StackAutomationSettings {
        automatic_previews: policy.enabled.then_some(true),
        arrival_delay_minutes: (policy.arrival_delay_minutes != defaults.arrival_delay_minutes)
            .then_some(policy.arrival_delay_minutes),
        grade_delay_minutes: (policy.grade_delay_minutes != defaults.grade_delay_minutes)
            .then_some(policy.grade_delay_minutes),
        method: (building.method != usual.method).then_some(building.method),
        gpu: (building.gpu != usual.gpu).then_some(building.gpu),
        telescopes: (building.telescopes != usual.telescopes).then_some(building.telescopes),
        build_new_channels: policy.build_new_channels.then_some(true),
        new_channel_window_days: (policy.new_channel_window_days
            != defaults.new_channel_window_days)
            .then_some(policy.new_channel_window_days),
        reapply_processing: (!policy.reapply_processing).then_some(false),
    })
}

/// How stacks are built, from the registry, or what is in effect on a
/// server without one.
fn current_building<H: WorkerSettingsHost>(state: &Arc<H>) -> Result<Building, AppError> {
    match require_registry_path(state) {
        Ok(path) => Ok(Building::stored(
            DbRegistry::load_or_init(&path)
                .map_err(|error| AppError::InternalError(error.to_string()))?
                .stacking
                .as_ref(),
        )),
        Err(_) => Ok(Building {
            method: method::current(),
            gpu: gpu::current(),
            telescopes: telescopes::current(),
        }),
    }
}

/// Changes how stacks are built in the registry, and keeps the rest.
async fn save_building<H: WorkerSettingsHost>(
    state: &Arc<H>,
    change: impl FnOnce(&mut Building),
) -> Result<(), AppError> {
    update_registry(state, |registry| {
        let current = registry.stacking.as_ref();
        let policy = current
            .map(AutomationPolicy::from_settings)
            .unwrap_or_default();
        let mut building = Building::stored(current);
        change(&mut building);
        registry.stacking = stored(policy, building);
        Ok(())
    })
    .await
}

/// PUT /api/settings/stacking
pub async fn update_stack_settings<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateStackSettingsRequest>,
) -> Result<Json<ApiResponse<StackSettingsResponse>>, AppError> {
    let policy = update_registry(&state, |registry| {
        let policy = requested_policy(&request, registry.stacking.as_ref())?;
        registry.stacking = stored(policy, Building::stored(registry.stacking.as_ref()));
        Ok(policy)
    })
    .await?;
    automatic::configure(policy);
    if !policy.enabled {
        state.auto_stacks().clear();
    }
    if !policy.reapply_processing {
        psf_guard_stack_preview::reapply::turned_off(&state);
    }
    Ok(Json(ApiResponse::success(response(policy))))
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StackMethodSettings")]
pub struct StackMethodResponse {
    /// What new stacks use now.
    pub method: StackMethod,
    /// Seiza's recommended method, the default.
    pub recommended: StackMethod,
    /// What PSF Guard did before the method could be chosen.
    pub classic: StackMethod,
    /// The largest reference rotation margin a method may have, in degrees.
    pub max_reference_rotation_margin_degrees: f64,
    /// The presets, sections and every choice, with their labels and help, as PSF
    /// Studio shows them too.
    pub choices: psf_stacking::choices::ChoiceList,
}

fn method_response(method: StackMethod) -> StackMethodResponse {
    StackMethodResponse {
        method,
        recommended: StackMethod::default(),
        classic: StackMethod::classic(),
        max_reference_rotation_margin_degrees: method::MAX_REFERENCE_ROTATION_MARGIN_DEGREES,
        choices: psf_stacking::stacking::method_choices(),
    }
}

/// GET /api/settings/stacking/method
pub async fn get_stack_method<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<StackMethodResponse>>, AppError> {
    let method = current_building(&state)?.method;
    Ok(Json(ApiResponse::success(method_response(method))))
}

/// PUT /api/settings/stacking/method
///
/// Applies to stacks started from now on, including automatic refreshes.
/// Stacks already built keep the method they record, and show as out of date
/// beside the new one.
pub async fn update_stack_method<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
    Json(method): Json<StackMethod>,
) -> Result<Json<ApiResponse<StackMethodResponse>>, AppError> {
    method.validate().map_err(AppError::BadRequest)?;
    save_building(&state, |building| building.method = method).await?;
    method::configure(method);
    Ok(Json(ApiResponse::success(method_response(method))))
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StackGpuSettings")]
pub struct StackGpuResponse {
    /// What builds starting now use.
    pub gpu: StackGpu,
    /// Seiza's default: every pass on the GPU.
    pub recommended: StackGpu,
    /// The most frame calls the settings allow on the GPU at once.
    pub max_concurrency: u32,
}

fn gpu_response(gpu: StackGpu) -> StackGpuResponse {
    StackGpuResponse {
        gpu,
        recommended: StackGpu::default(),
        max_concurrency: gpu::MAX_GPU_CONCURRENCY,
    }
}

/// GET /api/settings/stacking/gpu
pub async fn get_stack_gpu<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<StackGpuResponse>>, AppError> {
    let gpu = current_building(&state)?.gpu;
    Ok(Json(ApiResponse::success(gpu_response(gpu))))
}

/// PUT /api/settings/stacking/gpu
///
/// Applies to builds that start from now on, including automatic refreshes.
/// Builds already running keep the choice they started with, and built
/// stacks are not out of date.
pub async fn update_stack_gpu<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
    Json(gpu): Json<StackGpu>,
) -> Result<Json<ApiResponse<StackGpuResponse>>, AppError> {
    gpu.validate().map_err(AppError::BadRequest)?;
    save_building(&state, |building| building.gpu = gpu).await?;
    gpu::configure(gpu);
    // The backend of Seiza's models follows the main switch, and with it
    // what this server offers.
    state.workers().forget_local_offers();
    Ok(Json(ApiResponse::success(gpu_response(gpu))))
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StackTelescopeSettings")]
pub struct StackTelescopesResponse {
    /// What builds prepared now do.
    pub stacking: TelescopeStacking,
    /// The choices, with their labels and help, as PSF Studio shows them
    /// too.
    pub groups: Vec<ChoiceGroup>,
}

fn telescopes_response(stacking: TelescopeStacking) -> StackTelescopesResponse {
    let default = serde_json::to_value(TelescopeStacking::default()).unwrap_or_default();
    StackTelescopesResponse {
        stacking,
        groups: telescopes::choices(
            &default,
            "How much of the sky a target's fused stacks cover. All of the target's filters \
             share one canvas. A mosaic always covers all of its panels.",
        )
        .to_vec(),
    }
}

/// GET /api/settings/stacking/telescopes
pub async fn get_stack_telescopes<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<StackTelescopesResponse>>, AppError> {
    let stacking = current_building(&state)?.telescopes;
    Ok(Json(ApiResponse::success(telescopes_response(stacking))))
}

/// PUT /api/settings/stacking/telescopes
///
/// Applies to stacks prepared from now on, including automatic refreshes.
pub async fn update_stack_telescopes<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
    Json(stacking): Json<TelescopeStacking>,
) -> Result<Json<ApiResponse<StackTelescopesResponse>>, AppError> {
    save_building(&state, |building| building.telescopes = stacking).await?;
    telescopes::configure(stacking);
    Ok(Json(ApiResponse::success(telescopes_response(stacking))))
}

/// How much of the processor background work may take.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "WorkerSettings")]
pub struct WorkerSettingsResponse {
    /// In effect now, 0.05–1.
    pub interactive_ratio: f64,
    pub background_ratio: f64,
    /// The server config file's values, which "default" goes back to.
    pub default_interactive_ratio: f64,
    pub default_background_ratio: f64,
    pub logical_cores: usize,
    pub memory_budget_fraction: f64,
    pub default_memory_budget_fraction: f64,
    pub available_memory_bytes: Option<u64>,
    pub memory_basis: &'static str,
}

fn worker_response<H: WorkerSettingsHost>(state: &H) -> WorkerSettingsResponse {
    let policy = state.worker_policy();
    let base = state.configured_worker_policy();
    WorkerSettingsResponse {
        interactive_ratio: policy.interactive_ratio,
        background_ratio: policy.background_ratio,
        default_interactive_ratio: base.interactive_ratio,
        default_background_ratio: base.background_ratio,
        logical_cores: psf_stacking::concurrency::logical_cores(),
        memory_budget_fraction: policy.memory_budget_fraction,
        default_memory_budget_fraction: base.memory_budget_fraction,
        available_memory_bytes: psf_stacking::concurrency::available_memory_bytes(),
        memory_basis: psf_stacking::concurrency::memory_budget_basis(),
    }
}

/// GET /api/settings/workers
pub async fn get_worker_settings<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
) -> Json<ApiResponse<WorkerSettingsResponse>> {
    Json(ApiResponse::success(worker_response(&*state)))
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateWorkerSettingsRequest {
    /// `null` goes back to the config file's share.
    pub interactive_ratio: Option<f64>,
    pub background_ratio: Option<f64>,
    /// Omitted preserves the current memory budget; null restores the config default.
    #[serde(default, deserialize_with = "present_memory_budget")]
    pub memory_budget_fraction: Option<Option<f64>>,
}

fn present_memory_budget<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<f64>>, D::Error> {
    Ok(Some(Option::<f64>::deserialize(deserializer)?))
}

/// The registry entry for a request: a share equal to the config file's is
/// not written, so changing the file later still reaches it.
fn stored_workers(
    request: &UpdateWorkerSettingsRequest,
    base: psf_stacking::concurrency::WorkerPolicy,
    current_memory_budget: Option<f64>,
) -> Result<Option<psf_guard_core::db_registry::WorkerSettings>, AppError> {
    let check = |label: &str, ratio: Option<f64>, default: f64| match ratio {
        Some(ratio) if !(0.05..=1.0).contains(&ratio) || !ratio.is_finite() => Err(
            AppError::BadRequest(format!("the {label} share must be between 5% and 100%")),
        ),
        Some(ratio) if (ratio - default).abs() < 1e-9 => Ok(None),
        other => Ok(other),
    };
    let settings = psf_guard_core::db_registry::WorkerSettings {
        interactive_ratio: check(
            "interactive",
            request.interactive_ratio,
            base.interactive_ratio,
        )?,
        background_ratio: check(
            "background",
            request.background_ratio,
            base.background_ratio,
        )?,
        memory_budget_fraction: check(
            "processing memory",
            request
                .memory_budget_fraction
                .unwrap_or(current_memory_budget),
            base.memory_budget_fraction,
        )?,
    };
    Ok((settings != psf_guard_core::db_registry::WorkerSettings::default()).then_some(settings))
}

/// PUT /api/settings/workers — applies to every pool sized from now on;
/// work already running keeps the threads it has.
pub async fn update_worker_settings<H: WorkerSettingsHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateWorkerSettingsRequest>,
) -> Result<Json<ApiResponse<WorkerSettingsResponse>>, AppError> {
    let base = state.configured_worker_policy();
    let workers = update_registry(&state, |registry| {
        let current_memory = registry
            .workers
            .as_ref()
            .and_then(|w| w.memory_budget_fraction);
        let workers = stored_workers(&request, base, current_memory)?;
        registry.workers = workers;
        Ok(workers)
    })
    .await?;
    state.apply_worker_settings(workers.as_ref());
    Ok(Json(ApiResponse::success(worker_response(&*state))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_policy_is_not_written_and_a_chosen_one_round_trips() {
        assert_eq!(
            stored(AutomationPolicy::default(), Building::default()),
            None
        );
        let chosen = AutomationPolicy {
            enabled: true,
            arrival_delay_minutes: 5,
            grade_delay_minutes: 30,
            build_new_channels: false,
            new_channel_window_days: 7,
            reapply_processing: false,
        };
        let entry = stored(chosen, Building::default()).expect("a chosen policy is stored");
        assert_eq!(entry.method, None, "the recommended method is not written");
        assert_eq!(entry.automatic_previews, Some(true));
        assert_eq!(
            entry.arrival_delay_minutes, None,
            "the default delay is not written"
        );
        assert_eq!(entry.grade_delay_minutes, Some(30));
        assert_eq!(
            entry.reapply_processing,
            Some(false),
            "re-applying is on unless written off"
        );
        assert_eq!(AutomationPolicy::from_settings(&entry), chosen);
        assert!(
            AutomationPolicy::from_settings(&StackAutomationSettings::default()).reapply_processing
        );
    }

    #[test]
    fn an_update_keeps_the_delays_it_omits_and_refuses_nonsense() {
        let current = StackAutomationSettings {
            automatic_previews: Some(true),
            arrival_delay_minutes: Some(10),
            grade_delay_minutes: None,
            method: None,
            gpu: None,
            telescopes: None,
            build_new_channels: None,
            new_channel_window_days: None,
            reapply_processing: None,
        };
        let policy = requested_policy(
            &UpdateStackSettingsRequest {
                automatic_previews: false,
                arrival_delay_minutes: None,
                grade_delay_minutes: Some(45),
                build_new_channels: None,
                new_channel_window_days: None,
                reapply_processing: None,
            },
            Some(&current),
        )
        .unwrap();
        assert!(!policy.enabled);
        assert_eq!(policy.arrival_delay_minutes, 10);
        assert_eq!(policy.grade_delay_minutes, 45);
        assert!(requested_policy(
            &UpdateStackSettingsRequest {
                automatic_previews: true,
                arrival_delay_minutes: Some(0),
                grade_delay_minutes: None,
                build_new_channels: None,
                new_channel_window_days: None,
                reapply_processing: None,
            },
            None,
        )
        .is_err());
        assert!(requested_policy(
            &UpdateStackSettingsRequest {
                automatic_previews: true,
                arrival_delay_minutes: None,
                grade_delay_minutes: Some(MAX_DELAY_MINUTES + 1),
                build_new_channels: None,
                new_channel_window_days: None,
                reapply_processing: None,
            },
            None,
        )
        .is_err());
    }

    #[test]
    fn a_chosen_method_is_stored_alone_and_survives_a_policy_change() {
        let draft = StackMethod {
            final_pass: psf_stacking::stacking::StackFinalPass::Draft,
            ..StackMethod::default()
        };
        let building = Building {
            method: draft,
            ..Building::default()
        };
        let entry =
            stored(AutomationPolicy::default(), building).expect("a chosen method is stored");
        assert_eq!(entry.automatic_previews, None);
        assert_eq!(entry.method, Some(draft));
        // The automation route rebuilds the entry; the method rides along.
        let policy = AutomationPolicy {
            enabled: true,
            ..AutomationPolicy::default()
        };
        let rebuilt = stored(policy, Building::stored(Some(&entry))).unwrap();
        assert_eq!(rebuilt.method, Some(draft));
        assert_eq!(Building::stored(None), Building::default());
    }

    #[test]
    fn each_part_of_a_build_is_stored_alone_and_survives_the_others() {
        let off = StackGpu {
            enabled: false,
            ..StackGpu::default()
        };
        let together = TelescopeStacking {
            telescopes: telescopes::Telescopes::Together,
            ..TelescopeStacking::default()
        };
        let mut building = Building {
            gpu: off,
            ..Building::default()
        };
        let entry = stored(AutomationPolicy::default(), building).expect("a GPU choice is stored");
        assert_eq!(entry.gpu, Some(off));
        assert_eq!(entry.method, None, "the recommended method is not written");
        assert_eq!(entry.telescopes, None, "fusing is not written");
        // Another setting changes one part and keeps the others.
        building = Building::stored(Some(&entry));
        building.telescopes = together;
        let entry = stored(AutomationPolicy::default(), building).unwrap();
        assert_eq!(
            (entry.gpu, entry.telescopes),
            (Some(off), Some(together)),
            "both choices are kept"
        );
        // Back to the default, nothing is written for it.
        building.gpu = StackGpu::default();
        let reset = stored(AutomationPolicy::default(), building).unwrap();
        assert_eq!((reset.gpu, reset.telescopes), (None, Some(together)));
    }

    #[test]
    fn memory_budget_is_persisted_applied_and_preserved_by_older_clients() {
        let base = psf_stacking::concurrency::WorkerPolicy::default();
        let request: UpdateWorkerSettingsRequest =
            serde_json::from_value(serde_json::json!({"memory_budget_fraction":0.75})).unwrap();
        let settings = stored_workers(&request, base, None).unwrap().unwrap();
        let json = serde_json::to_vec(&settings).unwrap();
        let loaded: psf_guard_core::db_registry::WorkerSettings =
            serde_json::from_slice(&json).unwrap();
        assert_eq!(loaded.apply(base).memory_budget_fraction, 0.75);
        let older: UpdateWorkerSettingsRequest =
            serde_json::from_value(serde_json::json!({"interactive_ratio":0.6})).unwrap();
        assert_eq!(
            stored_workers(&older, base, Some(0.75))
                .unwrap()
                .unwrap()
                .memory_budget_fraction,
            Some(0.75)
        );
        let reset: UpdateWorkerSettingsRequest =
            serde_json::from_value(serde_json::json!({"memory_budget_fraction":null})).unwrap();
        assert_eq!(stored_workers(&reset, base, Some(0.75)).unwrap(), None);
        for ratio in [0.0, -0.1, 1.01, f64::NAN, f64::INFINITY] {
            let request = UpdateWorkerSettingsRequest {
                interactive_ratio: None,
                background_ratio: None,
                memory_budget_fraction: Some(Some(ratio)),
            };
            assert!(stored_workers(&request, base, None).is_err());
        }
    }

    #[test]
    fn a_share_equal_to_the_config_file_is_not_stored_and_nonsense_is_refused() {
        let base = psf_stacking::concurrency::WorkerPolicy::default();
        let request = |interactive, background| UpdateWorkerSettingsRequest {
            interactive_ratio: interactive,
            background_ratio: background,
            memory_budget_fraction: None,
        };
        assert_eq!(
            stored_workers(&request(None, None), base, None).unwrap(),
            None
        );
        assert_eq!(
            stored_workers(&request(Some(base.interactive_ratio), None), base, None).unwrap(),
            None
        );
        let chosen = stored_workers(&request(Some(0.75), Some(0.1)), base, None)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.interactive_ratio, Some(0.75));
        assert_eq!(chosen.background_ratio, Some(0.1));
        let applied = chosen.apply(base);
        assert_eq!(applied.interactive_ratio, 0.75);
        assert_eq!(applied.background_ratio, 0.1);
        assert!(stored_workers(&request(Some(0.0), None), base, None).is_err());
        assert!(stored_workers(&request(None, Some(1.5)), base, None).is_err());
    }
}
