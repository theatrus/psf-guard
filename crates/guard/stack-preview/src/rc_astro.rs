//! Post-processing on stacked linear FITS: RC-Astro's BlurXTerminator,
//! NoiseXTerminator, and StarXTerminator through their standalone CLI, and
//! Seiza's noise model and sharpen model, steps of their own that need no
//! RC-Astro license.
//!
//! This is a reversible view-processing tier like deconvolution: the
//! integration artifact is never touched, results cache under their own
//! identity, and "Revert processing" simply stops requesting them. Star
//! removal keeps both halves — the starless image becomes the processed
//! linear source and the stars image is stored beside it — so each can be
//! stretched on its own.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;

use axum::Json;
use seiza_stacking::{ExternalToolRequest, ExternalToolSchema, LinearImage};
use serde::{Deserialize, Serialize};

use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_workers::remote_work::steps;

// The chain's types, its identities and the cache of its results are
// shared with PSF Studio, which runs the same chains on its own computer.
// Only a test that runs a stand-in tool, which is a Unix script, uses it.
use psf_stacking::ids::DatabaseId;
#[cfg(all(test, unix))]
pub(super) use psf_studio_core::tools::chain::rc_astro_dir;
pub(crate) use psf_studio_core::tools::chain::{keep_linear_stars, normalize_against_schemas};
pub(super) use psf_studio_core::tools::chain::{
    rc_astro_chain_cached, rc_astro_fits_path, rc_astro_stars_path,
};
use psf_studio_core::tools::chain::{rc_astro_manifest_path, CachedRcAstro, ChainSteps};
pub use psf_studio_core::tools::chain::{
    ProcessingChain, ProcessingStep, RcAstroOutcome, RcAstroProcessing, RcAstroStep,
    RcAstroStepResult, StackRcAstroResult,
};

/// The cache identities of one processing chain over one source, as
/// [`psf_studio_core::tools::chain::rc_astro_chain_ids`] makes them.
pub(crate) fn rc_astro_chain_ids(
    database_id: &DatabaseId,
    source_key: &str,
    source_revision: &str,
    config: &RcAstroProcessing,
    schemas: &[(String, ExternalToolSchema)],
    deconvolution_id: Option<&str>,
) -> Result<Vec<String>, AppError> {
    use psf_studio_core::tools::chain::ChainIdError;
    psf_studio_core::tools::chain::rc_astro_chain_ids(
        database_id.as_str(),
        source_key,
        source_revision,
        config,
        schemas,
        deconvolution_id,
    )
    .map_err(|error| match error {
        ChainIdError::Encode(error) => {
            AppError::InternalError(format!("Failed to encode RC-Astro request: {error}"))
        }
        ChainIdError::NoSchema(provider) => {
            AppError::BadRequest(format!("no schema for processing step {provider:?}"))
        }
    })
}

/// What `GET /api/tools/processing` reports: every provider of a
/// processing step with its state, so the UI builds its pickers and
/// controls from the contract the run will use. `GET /api/tools/rc-astro`
/// gives the same answer: the fields before `providers` are the ones it
/// had while RC-Astro's tools were the only providers, and still mean
/// RC-Astro alone.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct ProcessingCapabilities {
    /// Whether this server or a connected worker has rc-astro.
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub executable: Option<String>,
    /// The schema of each provider a machine has.
    pub tools: Vec<ExternalToolSchema>,
    /// Whether this server has rc-astro.
    pub this_server: bool,
    /// The connected workers that have rc-astro, by name.
    pub workers: Vec<String>,
    /// For each provider, the connected workers that take it, by name. A
    /// provider no worker takes runs on this server.
    pub tool_workers: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// Every provider, in the order a chain runs their categories.
    pub providers: Vec<psf_guard_workers::workers::rc_astro::ProviderState>,
    /// What this server has installed for Seiza's models, and the download
    /// under way.
    pub seiza: psf_guard_workers::seiza_install::SeizaInstall,
}

fn capabilities<S: StackHost>(state: &S) -> ProcessingCapabilities {
    // The download first: one that reads as finished has already had this
    // server's tools probed again, so the providers include what it
    // installed.
    let seiza = state.noise_model_install();
    let providers = state.workers().providers();
    let rc_astro: Vec<_> = providers
        .iter()
        .filter(|provider| steps::is_rc_astro(&provider.provider))
        .collect();
    let mut workers: Vec<String> = rc_astro
        .iter()
        .flat_map(|provider| provider.workers.iter().cloned())
        .collect();
    workers.sort();
    workers.dedup();
    ProcessingCapabilities {
        available: rc_astro.iter().any(|provider| provider.schema.is_some()),
        executable: psf_guard_workers::remote_work::rc_astro::locate(None)
            .map(|cli| cli.executable().display().to_string()),
        tools: providers
            .iter()
            .filter_map(|provider| provider.schema.clone())
            .collect(),
        this_server: rc_astro.iter().any(|provider| provider.this_server),
        workers,
        tool_workers: providers
            .iter()
            .map(|provider| (provider.provider.clone(), provider.workers.clone()))
            .collect(),
        error: state.workers().local_rc_astro_problem(),
        seiza,
        providers,
    }
}

/// GET /api/tools/processing, and GET /api/tools/rc-astro
pub async fn get_rc_astro_capabilities<S: StackHost>(
    axum::extract::State(state): axum::extract::State<Arc<S>>,
) -> Result<Json<ApiResponse<ProcessingCapabilities>>, AppError> {
    let probed = Arc::clone(&state);
    // Spawns rc-astro, and opens ONNX Runtime when its library is installed.
    let mut capabilities = tokio::task::spawn_blocking(move || capabilities(probed.as_ref()))
        .await
        .map_err(|error| AppError::InternalError(format!("Processing probe failed: {error}")))?;
    // Every viewer may see which providers exist; the license line names
    // the licensee, and the executable, the library and the download folder
    // are server paths, so those stay with the operator role.
    for tool in &mut capabilities.tools {
        tool.license_message = None;
    }
    for provider in &mut capabilities.providers {
        if let Some(schema) = &mut provider.schema {
            schema.license_message = None;
        }
    }
    if !state.database_management_allowed() {
        capabilities.executable = None;
        capabilities.seiza = capabilities.seiza.for_viewer();
    }
    Ok(Json(ApiResponse::success(capabilities)))
}

/// Read the schemas the requested steps need, from this server or a
/// connected worker, or explain which tool cannot run. May spawn
/// short-lived processes; callers wrap it in `spawn_blocking`.
pub(crate) fn schemas_for(
    workers: &psf_guard_workers::workers::Workers,
    config: &RcAstroProcessing,
) -> Result<Vec<(String, ExternalToolSchema)>, psf_guard_workers::workers::rc_astro::StepUnavailable>
{
    config
        .ordered()
        .into_iter()
        .map(|step| {
            workers
                .step_schema(&step.provider)
                .map(|schema| (step.provider.clone(), schema))
        })
        .collect()
}

#[derive(Default, Deserialize)]
pub struct RcAstroDownloadQuery {
    #[serde(default)]
    stars: bool,
}

pub async fn download_rc_astro_fits(
    ctx: crate::catalog::RouteCatalog,
    axum::extract::Path((_db_id, id)): axum::extract::Path<(DatabaseId, String)>,
    axum::extract::Query(query): axum::extract::Query<RcAstroDownloadQuery>,
) -> Result<axum::response::Response, AppError> {
    super::validate_job_id(&id)?;
    let cached = std::fs::read(rc_astro_manifest_path(
        ctx.catalog().stack_root.as_path(),
        &id,
    ))
    .ok()
    .and_then(|bytes| serde_json::from_slice::<CachedRcAstro>(&bytes).ok())
    .filter(|manifest| manifest.rc_astro_id == id && (!query.stars || manifest.result.has_stars))
    .ok_or(AppError::NotFound)?;
    let path = if query.stars {
        rc_astro_stars_path(ctx.catalog().stack_root.as_path(), &cached.rc_astro_id)
    } else {
        rc_astro_fits_path(ctx.catalog().stack_root.as_path(), &cached.rc_astro_id)
    };
    let label = if query.stars { "stars" } else { "processed" };
    super::color::stream_artifact(
        path,
        "application/fits",
        Some(format!("psf-guard-{label}-{}.fits", &id[..12])),
    )
    .await
}

/// Run (or reuse) the chain over one linear image. Every canonical prefix
/// caches under its own identity from `rc_astro_chain_ids`, so this resumes
/// from the deepest prefix already on disk: changing or adding a later step
/// reruns only from that step. The final prefix's FITS files are what the
/// download handlers serve; the returned images feed the stretch renders
/// directly.
///
/// Each tool runs as a task on a worker: this server's own, or a connected
/// one that offers the tool at the schema's version. `cancel` stops the tool
/// in hand when it fires; on this server the child is killed and reaped and
/// its exchange folder removed before this returns. `before_step` is read before each
/// tool starts; an error ends the chain there, keeping the steps already
/// cached.
pub(crate) fn apply_rc_astro(
    runner: psf_guard_workers::workers::rc_astro::RcAstroRunner<'_>,
    chain: ChainSteps<'_>,
    image: &LinearImage,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
    on_progress: &mut dyn FnMut(&str, f32),
    cancel: Option<&seiza_stacking::CancelSignal>,
    before_step: &mut dyn FnMut() -> Result<(), String>,
) -> Result<RcAstroOutcome, String> {
    apply_rc_astro_with_runner(
        chain,
        image,
        reference_headers,
        on_progress,
        before_step,
        &mut |schema, request, input, headers, progress| {
            tracing::info!(
                "Processing: running {} on {}x{}x{}",
                schema.name,
                input.width,
                input.height,
                input.channels
            );
            runner.run(schema, request, input, headers, cancel, progress)
        },
    )
}

/// One step of a chain, run by `run`, as the shared chain asks for it:
/// an engine says whether it reads uncovered pixels, and a model gives its
/// own version line.
struct StepsRunBy<'a, R> {
    run: &'a mut R,
}

impl<R> psf_studio_core::tools::chain::StepRun for StepsRunBy<'_, R>
where
    R: FnMut(
        &ExternalToolSchema,
        &ExternalToolRequest,
        &LinearImage,
        &[(String, seiza_fits::HeaderValue)],
        &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<seiza_stacking::ProcessedStackImage, String>,
{
    fn reads_holes(&self, provider: &str) -> bool {
        steps::provider(provider)
            .is_some_and(|provider| steps::runner(provider.engine).reads_holes())
    }

    fn version(&self, _provider: &str, schema: &ExternalToolSchema) -> String {
        psf_guard_workers::remote_work::noise_model::display_version(&schema.cli_version)
            .to_string()
    }

    fn run(
        &mut self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<seiza_stacking::ProcessedStackImage, String> {
        (self.run)(schema, request, image, headers, progress)
    }
}

/// [`apply_rc_astro`] with each step run by `run`.
fn apply_rc_astro_with_runner(
    chain: ChainSteps<'_>,
    image: &LinearImage,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
    on_progress: &mut dyn FnMut(&str, f32),
    before_step: &mut dyn FnMut() -> Result<(), String>,
    run: &mut impl FnMut(
        &ExternalToolSchema,
        &ExternalToolRequest,
        &LinearImage,
        &[(String, seiza_fits::HeaderValue)],
        &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<seiza_stacking::ProcessedStackImage, String>,
) -> Result<RcAstroOutcome, String> {
    psf_studio_core::tools::chain::apply_chain(
        chain,
        image,
        reference_headers,
        on_progress,
        before_step,
        &mut StepsRunBy { run },
    )
}

/// A chain result whose manifest has gone untouched this long is abandoned:
/// nobody re-applied those settings for two weeks. A reuse refreshes the
/// manifest's mtime, so live variants survive.
const RC_ASTRO_RETENTION: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 3600);

/// Sweep abandoned chain results and orphaned temp files. Each entry can be
/// hundreds of megabytes (processed plus stars FITS), and version bumps
/// deliberately mint new identities, so the directory grows without this.
pub(super) fn prune_rc_astro_cache(
    stack_root: &FsPath,
    active_sources: &std::collections::HashMap<String, String>,
) {
    let root =
        psf_stacking::hosted::stack_folder(stack_root, psf_stacking::hosted::stack_kind::RC_ASTRO);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    let mut retained = super::stretch::selected_rc_astro_ids(stack_root, active_sources);
    retained.extend(super::color::latest_color_rc_astro_ids(stack_root));
    let stale = |path: &std::path::Path, retention: std::time::Duration| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > retention)
    };
    for entry in entries.flatten() {
        let directory = entry.path();
        if !directory.is_dir() {
            continue;
        }
        if directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|id| retained.contains(id))
        {
            continue;
        }
        let manifest = directory.join("manifest.json");
        let remove = if manifest.is_file() {
            stale(&manifest, RC_ASTRO_RETENTION)
        } else {
            // No manifest means a write crashed part way: give a running
            // build a day, then sweep the debris.
            stale(&directory, std::time::Duration::from_secs(24 * 3600))
        };
        if remove {
            let _ = std::fs::remove_dir_all(&directory);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_workers::remote_work::steps::Category;
    use psf_studio_core::tools::chain::{cached_prefix_manifest, persist_prefix, restore_coverage};
    use seiza_stacking::ExternalParameterValue;

    #[test]
    fn tool_chain_preserves_coverage_stars_and_metadata_on_cache_hit() {
        let cache = tempfile::tempdir().unwrap();
        let config = RcAstroProcessing {
            steps: vec![step("sxt")],
        };
        let schemas = vec![("sxt".into(), schema("sxt", "2.6.6", 11))];
        let ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "color-input:red",
            "revision",
            &config,
            &schemas,
            None,
        )
        .unwrap();
        let source =
            LinearImage::new(3, 2, 1, vec![f32::NAN, 10.0, 20.0, 10.0, 20.0, f32::NAN]).unwrap();
        let mut runs = 0;
        let mut runner = |_schema: &ExternalToolSchema,
                          _request: &ExternalToolRequest,
                          input: &LinearImage,
                          _headers: &[(String, seiza_fits::HeaderValue)],
                          progress: &mut dyn FnMut(f32, Option<&str>)| {
            runs += 1;
            assert!(input.data.iter().all(|sample| sample.is_finite()));
            assert!((10.0..=20.0).contains(&input.data[0]));
            progress(1.0, None);
            let mut starless = input.clone();
            for sample in &mut starless.data {
                *sample *= 0.75;
            }
            let mut stars = input.clone();
            for sample in &mut stars.data {
                *sample *= 0.25;
            }
            Ok(seiza_stacking::ProcessedStackImage {
                image: starless,
                stars: Some(stars),
                device: Some("test-cpu".into()),
                warnings: vec!["fixture".into()],
            })
        };
        let first = apply_rc_astro_with_runner(
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &ids,
                config: &config,
                schemas: &schemas,
            },
            &source,
            &[],
            &mut |_, _| {},
            &mut || Ok(()),
            &mut runner,
        )
        .unwrap();
        let second = apply_rc_astro_with_runner(
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &ids,
                config: &config,
                schemas: &schemas,
            },
            &source,
            &[],
            &mut |_, _| {},
            &mut || Ok(()),
            &mut runner,
        )
        .unwrap();
        assert_eq!(runs, 1, "cache hit must not invoke an external executable");
        for outcome in [first, second] {
            assert_eq!(outcome.result.cli_version, "2.6.6");
            assert_eq!(outcome.result.steps[0].ml_version, Some(11));
            assert_eq!(outcome.result.steps[0].device.as_deref(), Some("test-cpu"));
            let stars = outcome.stars.unwrap();
            for (index, original) in source.data.iter().enumerate() {
                if original.is_finite() {
                    assert!(
                        (outcome.image.data[index] + stars.data[index] - original).abs() < 1.0e-5
                    );
                } else {
                    assert!(outcome.image.data[index].is_nan());
                    assert!(stars.data[index].is_nan());
                }
            }
        }
    }

    #[test]
    fn rc_astro_reads_the_rows_in_the_order_they_are_stored() {
        let cache = tempfile::tempdir().unwrap();
        let config = RcAstroProcessing {
            steps: vec![step("nxt")],
        };
        let schemas = vec![("nxt".into(), schema("nxt", "2.6.6", 3))];
        let source = LinearImage::new(2, 2, 1, vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        // A WBPP master has no ROWORDER, and another camera's stack may say
        // BOTTOM-UP: rc-astro would reverse the rows of either.
        for reference in [
            Vec::new(),
            vec![(
                "ROWORDER".to_string(),
                seiza_fits::HeaderValue::String("BOTTOM-UP".into()),
            )],
        ] {
            let ids = rc_astro_chain_ids(
                &DatabaseId::from("db"),
                &format!("mono:{}", reference.len()),
                "revision",
                &config,
                &schemas,
                None,
            )
            .unwrap();
            let mut sent = Vec::new();
            apply_rc_astro_with_runner(
                ChainSteps {
                    stack_root: cache.path(),
                    chain_ids: &ids,
                    config: &config,
                    schemas: &schemas,
                },
                &source,
                &reference,
                &mut |_, _| {},
                &mut || Ok(()),
                &mut |_schema: &ExternalToolSchema,
                      _request: &ExternalToolRequest,
                      input: &LinearImage,
                      headers: &[(String, seiza_fits::HeaderValue)],
                      _progress: &mut dyn FnMut(f32, Option<&str>)| {
                    sent = headers
                        .iter()
                        .filter(|(key, _)| key == "ROWORDER")
                        .map(|(_, value)| value.clone())
                        .collect();
                    Ok(seiza_stacking::ProcessedStackImage {
                        image: input.clone(),
                        stars: None,
                        device: None,
                        warnings: Vec::new(),
                    })
                },
            )
            .unwrap();
            assert_eq!(
                sent,
                [seiza_fits::HeaderValue::String("TOP-DOWN".into())],
                "{reference:?}"
            );
        }
    }

    #[test]
    fn an_earlier_result_serves_only_when_its_stack_said_top_down() {
        let cache = tempfile::tempdir().unwrap();
        let config = RcAstroProcessing {
            steps: vec![step("nxt")],
        };
        let image = LinearImage::new(2, 2, 1, vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        let result = StackRcAstroResult {
            cli_version: "2.6.6".into(),
            steps: Vec::new(),
            has_stars: false,
        };
        let top_down = vec![(
            "ROWORDER".to_string(),
            seiza_fits::HeaderValue::String("TOP-DOWN".into()),
        )];
        for (id, headers, served) in [
            ("a".repeat(64), top_down, true),
            ("b".repeat(64), Vec::new(), false),
        ] {
            persist_prefix(cache.path(), &id, &config, &image, None, &result, &headers).unwrap();
            assert!(cached_prefix_manifest(cache.path(), &id, &config).is_some());
            // Rewrite the manifest as a release before the fix wrote it.
            let path = rc_astro_manifest_path(cache.path(), &id);
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            manifest.as_object_mut().unwrap().remove("rows_as_stored");
            std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
            assert_eq!(
                cached_prefix_manifest(cache.path(), &id, &config).is_some(),
                served,
                "{headers:?}"
            );
        }
    }

    #[test]
    fn non_finite_tool_output_inside_valid_coverage_is_an_error() {
        let source = LinearImage::new(2, 1, 1, vec![10.0, f32::NAN]).unwrap();
        let mut invalid = LinearImage::new(2, 1, 1, vec![f32::NAN, 0.0]).unwrap();
        assert!(restore_coverage(&source, &mut invalid)
            .unwrap_err()
            .contains("non-finite"));
    }

    fn step(tool: &str) -> RcAstroStep {
        RcAstroStep {
            provider: tool.into(),
            parameters: BTreeMap::new(),
        }
    }

    fn schema(tool: &str, cli_version: &str, ml_version: i64) -> ExternalToolSchema {
        serde_json::from_value(serde_json::json!({
            "schema_version": 6,
            "cli_version": cli_version,
            "key": tool,
            "name": format!("RC-Astro {tool}"),
            "ml_version": ml_version,
            "licensed": true,
            "license_message": null,
            "parameters": [],
        }))
        .unwrap()
    }

    #[test]
    fn a_star_removal_is_made_to_keep_its_stars_linear() {
        let flagged = |name: &str, label: &str| {
            serde_json::from_value(serde_json::json!({
                "name": name, "flag": format!("--{name}"), "label": label,
                "description": "", "kind": {"type": "bool", "default": false},
            }))
            .unwrap()
        };
        let mut sxt = schema("sxt", "2.6.6", 11);
        sxt.parameters = vec![
            flagged("stars", "Generate Star Image"),
            flagged("unscreen", "Unscreen Stars"),
        ];
        // A Studio input's star tool, chosen with its defaults or with the
        // stars screened.
        let mut chosen = step("sxt");
        keep_linear_stars(&mut chosen, &sxt).unwrap();
        assert_eq!(
            chosen.parameters,
            BTreeMap::from([("stars".to_string(), ExternalParameterValue::Bool(true))])
        );
        let mut screened = step("sxt");
        screened
            .parameters
            .insert("unscreen".into(), ExternalParameterValue::Bool(true));
        screened
            .parameters
            .insert("stars".into(), ExternalParameterValue::Bool(false));
        keep_linear_stars(&mut screened, &sxt).unwrap();
        assert_eq!(screened.parameters, chosen.parameters);
        // A tool with no stars output is refused.
        assert!(keep_linear_stars(&mut step("sxt"), &schema("sxt", "2.6.6", 11)).is_err());
    }

    /// Workers whose own worker runs stand-ins for Seiza's models.
    fn workers_with_noise_model(
        engine: std::sync::Arc<psf_guard_workers::remote_work::noise_model::testing::FixedEngine>,
    ) -> psf_guard_workers::workers::Workers {
        let workers = psf_guard_workers::workers::Workers::default();
        workers.set_tool_source(std::sync::Arc::new(move || {
            psf_guard_workers::remote_work::LocalTools {
                seiza_models: Some(engine.clone()),
                this_server: true,
                slots: 1,
                ..Default::default()
            }
        }));
        workers
    }

    fn noise_step(grain: f64) -> RcAstroStep {
        RcAstroStep {
            provider: psf_guard_workers::remote_work::noise_model::TOOL.into(),
            parameters: BTreeMap::from([(
                psf_guard_workers::remote_work::noise_model::GRAIN.to_string(),
                ExternalParameterValue::Float(grain),
            )]),
        }
    }

    fn sharpen_step(stars: Option<f64>) -> RcAstroStep {
        RcAstroStep {
            provider: psf_guard_workers::remote_work::noise_model::SHARPEN_TOOL.into(),
            parameters: stars
                .map(|stars| ("stars".to_string(), ExternalParameterValue::Float(stars)))
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn the_sharpen_model_runs_as_the_sharpening_step_and_caches_by_model_and_settings() {
        use psf_guard_workers::remote_work::noise_model::testing::{identity, FixedEngine};
        use std::sync::atomic::Ordering;

        let cache = tempfile::tempdir().unwrap();
        let engine = FixedEngine::with(&["noise-v1", "sharpen-v1"]);
        let workers = workers_with_noise_model(engine.clone());
        let runner = psf_guard_workers::workers::rc_astro::RcAstroRunner {
            workers: &workers,
            person: true,
        };
        // Both models are providers, each in its own category.
        let listed: Vec<(steps::Category, String)> = workers
            .providers()
            .into_iter()
            .filter(|provider| provider.schema.is_some())
            .map(|provider| (provider.category, provider.provider))
            .collect();
        assert_eq!(
            listed,
            [
                (steps::Category::Sharpen, "sharpen-model".to_string()),
                (steps::Category::Denoise, "noise-model".to_string()),
            ]
        );
        // Stored in any order, the chain sharpens first and then reduces
        // noise.
        let config = RcAstroProcessing {
            steps: vec![noise_step(0.5), sharpen_step(None)],
        };
        config.validate().unwrap();
        let schemas = schemas_for(&workers, &config).unwrap();
        let config = normalize_against_schemas(&config, &schemas).unwrap();
        let ordered: Vec<&str> = config
            .ordered()
            .iter()
            .map(|step| step.provider.as_str())
            .collect();
        assert_eq!(ordered, ["sharpen-model", "noise-model"]);
        // A step that leaves its settings out stores none: the run takes
        // the card's, and the card's hash is in every id.
        assert!(config.ordered()[0].parameters.is_empty());
        let ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &config,
            &schemas,
            None,
        )
        .unwrap();
        let image = LinearImage::new(2, 2, 1, vec![8.0, f32::NAN, 2.0, 4.0]).unwrap();
        let apply = |config: &RcAstroProcessing, ids: &[String]| {
            apply_rc_astro(
                runner,
                ChainSteps {
                    stack_root: cache.path(),
                    chain_ids: ids,
                    config,
                    schemas: &schemas,
                },
                &image,
                &[],
                &mut |_, _| {},
                None,
                &mut || Ok(()),
            )
            .unwrap()
        };
        // The stand-ins: the sharpen model multiplies by the stars' share,
        // 0.5, and the noise model by one less the grain, 0.5.
        let first = apply(&config, &ids);
        assert_eq!(first.image.data[0], 2.0);
        assert!(first.image.data[1].is_nan());
        assert_eq!(engine.runs.load(Ordering::SeqCst), 2);
        let names: Vec<&str> = first
            .result
            .steps
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        assert_eq!(names, ["Seiza sharpen model", "Seiza noise model"]);
        assert_eq!(
            first.result.steps[0].version.as_deref(),
            Some("sharpen-v1 cpu f32, seiza-model 0.1.0, ONNX Runtime 1.31.1")
        );
        // The same request reads the cache, and the file says which
        // models made it.
        apply(&config, &ids);
        assert_eq!(engine.runs.load(Ordering::SeqCst), 2);
        let header = seiza_image_io::read_header(&rc_astro_fits_path(cache.path(), &ids[1]))
            .unwrap()
            .cards;
        let card = |key: &str| {
            header.iter().find_map(|(found, value)| match value {
                seiza_fits::HeaderValue::String(text) if found == key => {
                    Some(text.trim().to_string())
                }
                _ => None,
            })
        };
        assert_eq!(card("SEIZAMDL").as_deref(), Some("sharpen-v1"));
        assert_eq!(card("SEIZAMD2").as_deref(), Some("noise-v1"));

        // Another share is another result, and only the steps from the
        // sharpening on run again.
        let sharper = normalize_against_schemas(
            &RcAstroProcessing {
                steps: vec![sharpen_step(Some(0.25)), noise_step(0.5)],
            },
            &schemas,
        )
        .unwrap();
        let sharper_ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &sharper,
            &schemas,
            None,
        )
        .unwrap();
        assert_ne!(sharper_ids[0], ids[0]);
        assert_eq!(apply(&sharper, &sharper_ids).image.data[0], 1.0);
        assert_eq!(engine.runs.load(Ordering::SeqCst), 4);

        // Another sharpen model is another result: the model's identity
        // is the schema's version, which every id is made from.
        let other = vec![
            (
                "sharpen-model".to_string(),
                psf_guard_workers::remote_work::noise_model::Identity {
                    card_sha256: "d".repeat(64),
                    ..identity("sharpen-v1")
                }
                .schema(),
            ),
            schemas[1].clone(),
        ];
        let other_ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &config,
            &other,
            None,
        )
        .unwrap();
        assert_ne!(other_ids[0], ids[0]);
        assert_ne!(other_ids[1], ids[1]);

        // Sharpening runs BlurXTerminator or the sharpen model, never
        // both, and a share sharper than the model was trained for is
        // refused before anything runs.
        let both = RcAstroProcessing {
            steps: vec![step("bxt"), sharpen_step(None)],
        }
        .validate()
        .unwrap_err();
        assert!(both.contains("Sharpening runs one provider"), "{both}");
        let refused = normalize_against_schemas(
            &RcAstroProcessing {
                steps: vec![sharpen_step(Some(0.1))],
            },
            &schemas,
        )
        .unwrap_err();
        assert!(refused.contains("stars"), "{refused}");
    }

    #[test]
    fn a_missing_sharpen_model_fails_with_what_to_click() {
        use psf_guard_workers::remote_work::noise_model::testing::FixedEngine;

        // The noise model alone is installed.
        let workers = workers_with_noise_model(FixedEngine::new("noise-v1"));
        let config = RcAstroProcessing {
            steps: vec![sharpen_step(None)],
        };
        let refused = schemas_for(&workers, &config).unwrap_err();
        assert!(
            refused
                .message
                .contains("The sharpen model is not installed"),
            "{refused}"
        );
        assert!(refused.message.contains("Processing tools"), "{refused}");
        let sharpen = workers
            .providers()
            .into_iter()
            .find(|provider| provider.provider == "sharpen-model")
            .unwrap();
        assert_eq!(sharpen.name, "Seiza sharpen model");
        assert_eq!(sharpen.remedy, Some(steps::Remedy::DownloadSharpenModel));
        assert_eq!(
            serde_json::to_value(sharpen.remedy).unwrap(),
            serde_json::json!("download_sharpen_model")
        );
    }

    #[test]
    fn a_noise_model_on_this_server_under_workers_only_says_why_it_does_not_run() {
        use psf_guard_core::db_registry::{RemoteWorkerSettings, WorkPlacement};
        use psf_guard_workers::remote_work::noise_model::testing::FixedEngine;
        use psf_guard_workers::workers::rc_astro::ProviderReadiness;

        let exchange = tempfile::tempdir().unwrap();
        let workers = workers_with_noise_model(FixedEngine::new("noise-v1"));
        let place = |rc_astro| {
            workers.configure(
                RemoteWorkerSettings {
                    rc_astro,
                    ..Default::default()
                },
                exchange.path().to_path_buf(),
            )
        };
        let noise_model = || {
            workers
                .providers()
                .into_iter()
                .find(|provider| {
                    provider.provider == psf_guard_workers::remote_work::noise_model::TOOL
                })
                .unwrap()
        };

        place(WorkPlacement::WorkersOnly);
        let excluded = noise_model();
        assert_eq!(excluded.state, ProviderReadiness::Excluded);
        assert_eq!(excluded.remedy, Some(steps::Remedy::ChangePlacement));
        let reason = excluded.reason.unwrap();
        assert!(reason.contains("installed on this server"), "{reason}");
        assert!(reason.contains("Workers only"), "{reason}");
        // A step that asks for it fails with the same reason, not a call to
        // download what is already there.
        let config = RcAstroProcessing {
            steps: vec![noise_step(0.5)],
        };
        let refused = schemas_for(&workers, &config).unwrap_err();
        assert!(refused.message.contains("Workers only"), "{refused}");

        place(WorkPlacement::WorkersFirst);
        assert_eq!(noise_model().state, ProviderReadiness::Ready);
    }

    #[test]
    fn the_noise_model_runs_as_a_step_with_no_rc_astro_and_caches_its_result() {
        use psf_guard_workers::remote_work::noise_model::testing::FixedEngine;
        use std::sync::atomic::Ordering;

        let cache = tempfile::tempdir().unwrap();
        let engine = FixedEngine::new("noise-v1");
        let workers = workers_with_noise_model(engine.clone());
        let runner = psf_guard_workers::workers::rc_astro::RcAstroRunner {
            workers: &workers,
            person: true,
        };
        let config = RcAstroProcessing {
            steps: vec![noise_step(0.5)],
        };
        config.validate().unwrap();
        let schemas = schemas_for(&workers, &config).unwrap();
        let config = normalize_against_schemas(&config, &schemas).unwrap();
        let ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &config,
            &schemas,
            None,
        )
        .unwrap();
        let image = LinearImage::new(2, 2, 1, vec![8.0, f32::NAN, 2.0, 4.0]).unwrap();
        let apply = |config: &RcAstroProcessing, ids: &[String]| {
            apply_rc_astro(
                runner,
                ChainSteps {
                    stack_root: cache.path(),
                    chain_ids: ids,
                    config,
                    schemas: &schemas,
                },
                &image,
                &[],
                &mut |_, _| {},
                None,
                &mut || Ok(()),
            )
            .unwrap()
        };
        let first = apply(&config, &ids);
        assert_eq!(first.image.data[0], 4.0);
        assert_eq!(first.image.data[3], 2.0);
        // A pixel with no coverage stays one.
        assert!(first.image.data[1].is_nan());
        assert!(first.stars.is_none());
        // No RC-Astro tool ran, so the result gives no rc-astro version.
        assert_eq!(first.result.cli_version, "");
        let step = &first.result.steps[0];
        assert_eq!(step.name, "Seiza noise model");
        assert_eq!(
            step.version.as_deref(),
            Some("noise-v1 cpu f32, seiza-model 0.1.0, band scale 5, ONNX Runtime 1.31.1")
        );
        assert_eq!(step.device.as_deref(), Some("cpu"));

        // No job held workers for that run, so the model had this
        // machine's cores. A job that leased three applies the step inside
        // its pool, or records them, and the model runs on three.
        assert_eq!(
            engine.threads.load(Ordering::SeqCst),
            psf_stacking::concurrency::logical_cores()
        );
        for (inside_pool, grain) in [(true, 0.25), (false, 0.3)] {
            let held = normalize_against_schemas(
                &RcAstroProcessing {
                    steps: vec![noise_step(grain)],
                },
                &schemas,
            )
            .unwrap();
            let held_ids = rc_astro_chain_ids(
                &DatabaseId::from("db"),
                "mono:1",
                "revision",
                &held,
                &schemas,
                None,
            )
            .unwrap();
            if inside_pool {
                let pool = psf_stacking::concurrency::ComputePool::take("test-held", 3).unwrap();
                pool.install(|| apply(&held, &held_ids));
            } else {
                let _held = steps::hold_threads(3);
                apply(&held, &held_ids);
            }
            assert_eq!(engine.threads.load(Ordering::SeqCst), 3, "{inside_pool}");
        }
        assert_eq!(engine.runs.load(Ordering::SeqCst), 3);

        // The same request is a cache hit: the model does not run again.
        let second = apply(&config, &ids);
        assert_eq!(second.image.data[0], 4.0);
        assert_eq!(engine.runs.load(Ordering::SeqCst), 3);
        assert!(rc_astro_chain_cached(cache.path(), &ids, &config));
        // The result says which model made it, and not RC-Astro.
        let header = seiza_image_io::read_header(&rc_astro_fits_path(cache.path(), &ids[0]))
            .unwrap()
            .cards;
        assert!(header.iter().any(|(key, value)| key == "SEIZAMDL"
            && matches!(value, seiza_fits::HeaderValue::String(model) if model.trim() == "noise-v1")));
        assert!(!header.iter().any(|(key, _)| key == "SEIZARCA"));

        // Another amount is another result.
        let stronger = normalize_against_schemas(
            &RcAstroProcessing {
                steps: vec![noise_step(0.75)],
            },
            &schemas,
        )
        .unwrap();
        let stronger_ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &stronger,
            &schemas,
            None,
        )
        .unwrap();
        assert_ne!(stronger_ids, ids);
        assert_eq!(apply(&stronger, &stronger_ids).image.data[0], 2.0);
        assert_eq!(engine.runs.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn the_noise_model_s_cache_identity_follows_the_model_that_runs() {
        use psf_guard_workers::remote_work::noise_model::testing::identity;

        let config = RcAstroProcessing {
            steps: vec![noise_step(0.5)],
        };
        let ids = |identity: &psf_guard_workers::remote_work::noise_model::Identity| {
            let schemas = vec![(
                psf_guard_workers::remote_work::noise_model::TOOL.to_string(),
                identity.schema(),
            )];
            rc_astro_chain_ids(
                &DatabaseId::from("db"),
                "mono:1",
                "revision",
                &config,
                &schemas,
                None,
            )
            .unwrap()
        };
        let base = identity("noise-v1");
        for changed in [
            psf_guard_workers::remote_work::noise_model::Identity {
                card_sha256: "d".repeat(64),
                ..base.clone()
            },
            psf_guard_workers::remote_work::noise_model::Identity {
                output_version: "0.2.0".into(),
                ..base.clone()
            },
            psf_guard_workers::remote_work::noise_model::Identity {
                backend: "coreml-gpu".into(),
                ..base.clone()
            },
            psf_guard_workers::remote_work::noise_model::Identity {
                precision: "f16".into(),
                ..base.clone()
            },
        ] {
            assert_ne!(ids(&changed), ids(&base), "{changed:?}");
        }
        assert_eq!(ids(&base), ids(&base.clone()));
    }

    #[test]
    fn a_missing_noise_model_fails_with_what_to_click() {
        use psf_guard_workers::remote_work::noise_model::testing::FixedEngine;

        let workers =
            workers_with_noise_model(FixedEngine::missing("ONNX Runtime is not installed"));
        let config = RcAstroProcessing {
            steps: vec![noise_step(0.5)],
        };
        let refused = schemas_for(&workers, &config).unwrap_err();
        assert!(refused.message.contains("Processing tools"), "{refused}");
        assert!(refused.message.contains("Download"), "{refused}");
    }

    #[test]
    fn a_chain_runs_one_provider_in_each_category_in_category_order() {
        let config = RcAstroProcessing {
            steps: vec![step("sxt"), noise_step(0.5), step("bxt")],
        };
        config.validate().unwrap();
        let ordered: Vec<&str> = config
            .ordered()
            .iter()
            .map(|step| step.provider.as_str())
            .collect();
        assert_eq!(ordered, ["bxt", "noise-model", "sxt"]);
        // Noise reduction runs NoiseXTerminator or Seiza's model, never both.
        let both = RcAstroProcessing {
            steps: vec![step("nxt"), noise_step(0.5)],
        }
        .validate()
        .unwrap_err();
        assert!(both.contains("Noise reduction runs one provider"), "{both}");
        // An amount outside 0 to 1 is refused before anything runs.
        let schemas = vec![(
            psf_guard_workers::remote_work::noise_model::TOOL.to_string(),
            psf_guard_workers::remote_work::noise_model::testing::identity("noise-v1").schema(),
        )];
        let refused = normalize_against_schemas(
            &RcAstroProcessing {
                steps: vec![noise_step(1.5)],
            },
            &schemas,
        )
        .unwrap_err();
        assert!(refused.contains("outside"), "{refused}");
    }

    #[test]
    fn a_step_stored_before_providers_reads_as_the_same_step() {
        // What setups, stack records, journals and cache manifests hold.
        let old: RcAstroProcessing = serde_json::from_value(serde_json::json!({
            "steps": [{"tool": "bxt", "parameters": {"ss": 0.4}}, {"tool": "sxt"}]
        }))
        .unwrap();
        assert_eq!(old.steps[0].provider, "bxt");
        assert_eq!(old.steps[0].category(), Some(Category::Sharpen));
        assert_eq!(old.steps[1].category(), Some(Category::StarRemoval));
        // It is written with its category and provider, and with `tool` for
        // a release older than providers.
        let written = serde_json::to_value(&old).unwrap();
        assert_eq!(
            written["steps"][0],
            serde_json::json!({
                "category": "sharpen", "provider": "bxt", "tool": "bxt",
                "parameters": {"ss": 0.4}
            })
        );
        // Both spellings are one step, so a cached manifest still matches.
        let new: RcAstroProcessing = serde_json::from_value(written).unwrap();
        assert_eq!(new, old);
        let by_provider: RcAstroProcessing = serde_json::from_value(serde_json::json!({
            "steps": [
                {"category": "sharpen", "provider": "bxt", "parameters": {"ss": 0.4}},
                {"category": "star_removal", "provider": "sxt"}
            ]
        }))
        .unwrap();
        assert_eq!(by_provider, old);
        // A category that is not the provider's is refused.
        let wrong = serde_json::from_value::<RcAstroProcessing>(serde_json::json!({
            "steps": [{"category": "denoise", "provider": "bxt"}]
        }))
        .unwrap_err()
        .to_string();
        assert!(wrong.contains("sharpening provider"), "{wrong}");
    }

    #[test]
    fn rc_astro_results_cached_before_providers_keep_their_identities() {
        // These ids were what the release before providers gave this chain:
        // SHA-256 over the same bytes, worked out from that release's
        // source. A change here would orphan every processed stack. They
        // were recorded again when the ids took in Seiza's exchange
        // version (4, from Seiza 0.57), because that version changes what
        // a tool returns, so processed stacks are made again once.
        let config: RcAstroProcessing = serde_json::from_value(serde_json::json!({
            "steps": [{"tool": "sxt"}, {"tool": "bxt", "parameters": {"ss": 0.4}}]
        }))
        .unwrap();
        let schemas = vec![
            ("bxt".to_string(), schema("bxt", "2.6.6", 5)),
            ("sxt".to_string(), schema("sxt", "2.6.6", 11)),
        ];
        let ids = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:1",
            "revision",
            &config,
            &schemas,
            None,
        )
        .unwrap();
        assert_eq!(
            ids,
            [
                "5509624f2e336fbfd00374eb8d7cb3be8dbd027611a31857667d80189e6fdb94",
                "bae48928d647da7d932fbf61409a6af85051430146aadae757999a756509f7c2",
            ]
        );
    }

    #[test]
    fn a_manifest_written_before_providers_still_serves_its_result() {
        let cache = tempfile::tempdir().unwrap();
        let config = RcAstroProcessing {
            steps: vec![step("nxt")],
        };
        let image = LinearImage::new(2, 2, 1, vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        let result = StackRcAstroResult {
            cli_version: "2.6.6".into(),
            steps: Vec::new(),
            has_stars: false,
        };
        let id = "c".repeat(64);
        persist_prefix(cache.path(), &id, &config, &image, None, &result, &[]).unwrap();
        // Rewrite the manifest's steps as the earlier release wrote them.
        let path = rc_astro_manifest_path(cache.path(), &id);
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["config"] = serde_json::json!({"steps": [{"tool": "nxt", "parameters": {}}]});
        std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(rc_astro_chain_cached(cache.path(), &[id], &config));
    }

    #[test]
    fn validation_refuses_unknown_and_duplicate_tools_and_empty_chains() {
        assert!(RcAstroProcessing { steps: vec![] }.validate().is_err());
        assert!(RcAstroProcessing {
            steps: vec![step("gxt")]
        }
        .validate()
        .is_err());
        assert!(RcAstroProcessing {
            steps: vec![step("sxt"), step("sxt")]
        }
        .validate()
        .is_err());
        assert!(RcAstroProcessing {
            steps: vec![step("bxt"), step("sxt")]
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn the_cache_identity_ignores_request_order_but_tracks_versions_and_deconvolution() {
        let schemas = vec![
            ("bxt".to_string(), schema("bxt", "2.6.6", 4)),
            ("sxt".to_string(), schema("sxt", "2.6.6", 11)),
        ];
        let config = RcAstroProcessing {
            steps: vec![step("bxt"), step("sxt")],
        };
        let forward = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &config,
            &schemas,
            None,
        )
        .unwrap();
        let reversed = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &RcAstroProcessing {
                steps: vec![step("sxt"), step("bxt")],
            },
            &schemas,
            None,
        )
        .unwrap();
        assert_eq!(forward, reversed);
        assert_eq!(forward.len(), 2);

        let upgraded = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &config,
            &[
                ("bxt".to_string(), schema("bxt", "2.7.0", 5)),
                ("sxt".to_string(), schema("sxt", "2.6.6", 11)),
            ],
            None,
        )
        .unwrap();
        assert_ne!(forward, upgraded);

        // The chain processes the deconvolved image, so the deconvolution
        // identity is part of this identity: without it, "BXT after 3px
        // deconvolution" and "BXT alone" would serve each other's pixels.
        let deconvolved = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &config,
            &schemas,
            Some("abc123"),
        )
        .unwrap();
        assert_ne!(forward, deconvolved);
    }

    #[test]
    fn a_later_step_change_leaves_earlier_prefix_identities_alone() {
        let schemas = vec![
            ("bxt".to_string(), schema("bxt", "2.6.6", 4)),
            ("nxt".to_string(), schema("nxt", "2.6.6", 3)),
            ("sxt".to_string(), schema("sxt", "2.6.6", 11)),
        ];
        let bxt_only = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &RcAstroProcessing {
                steps: vec![step("bxt")],
            },
            &schemas,
            None,
        )
        .unwrap();
        let with_nxt = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &RcAstroProcessing {
                steps: vec![step("bxt"), step("nxt")],
            },
            &schemas,
            None,
        )
        .unwrap();
        // Turning NoiseX on keeps the BlurX prefix identity, so the cached
        // BlurX artifact serves the longer chain.
        assert_eq!(bxt_only[0], with_nxt[0]);
        assert_ne!(with_nxt[0], with_nxt[1]);

        // Changing a NoiseX parameter changes only the NoiseX identity.
        let with_tuned_nxt = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &RcAstroProcessing {
                steps: vec![
                    step("bxt"),
                    RcAstroStep {
                        provider: "nxt".into(),
                        parameters: BTreeMap::from([(
                            "denoise".to_string(),
                            ExternalParameterValue::Float(0.7),
                        )]),
                    },
                ],
            },
            &schemas,
            None,
        )
        .unwrap();
        assert_eq!(with_nxt[0], with_tuned_nxt[0]);
        assert_ne!(with_nxt[1], with_tuned_nxt[1]);

        // An sxt-only chain shares nothing with a bxt-led one: its first
        // step is a different tool, so its first identity differs.
        let sxt_only = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "mono:job:0",
            "rev",
            &RcAstroProcessing {
                steps: vec![step("sxt")],
            },
            &schemas,
            None,
        )
        .unwrap();
        assert_ne!(sxt_only[0], bxt_only[0]);
    }

    #[test]
    fn normalization_coerces_whole_number_floats_and_refuses_bad_parameters() {
        let mut sxt = schema("sxt", "2.6.6", 11);
        sxt.parameters = vec![
            serde_json::from_value(serde_json::json!({
                "name": "overlap", "flag": "--overlap", "label": "Overlap",
                "description": "", "kind": {"type": "float", "default": 0.2, "min": 0.0, "max": 2.0},
            }))
            .unwrap(),
            serde_json::from_value(serde_json::json!({
                "name": "csep", "flag": null, "label": "Color Separation",
                "description": "", "kind": {"type": "bool", "default": false},
            }))
            .unwrap(),
        ];
        let schemas = vec![("sxt".to_string(), sxt)];

        // JSON delivers 1.0 as 1; the same request must hash identically.
        let with_int = RcAstroProcessing {
            steps: vec![RcAstroStep {
                provider: "sxt".into(),
                parameters: BTreeMap::from([(
                    "overlap".to_string(),
                    ExternalParameterValue::Int(1),
                )]),
            }],
        };
        let with_float = RcAstroProcessing {
            steps: vec![RcAstroStep {
                provider: "sxt".into(),
                parameters: BTreeMap::from([(
                    "overlap".to_string(),
                    ExternalParameterValue::Float(1.0),
                )]),
            }],
        };
        let normalized_int = normalize_against_schemas(&with_int, &schemas).unwrap();
        let normalized_float = normalize_against_schemas(&with_float, &schemas).unwrap();
        assert_eq!(normalized_int, normalized_float);
        let id_int = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "s",
            "r",
            &normalized_int,
            &schemas,
            None,
        )
        .unwrap();
        let id_float = rc_astro_chain_ids(
            &DatabaseId::from("db"),
            "s",
            "r",
            &normalized_float,
            &schemas,
            None,
        )
        .unwrap();
        assert_eq!(id_int, id_float);

        // Unknown, GUI-only, and out-of-range parameters fail before any
        // tool runs, not minutes into the chain.
        for parameters in [
            BTreeMap::from([("nope".to_string(), ExternalParameterValue::Bool(true))]),
            BTreeMap::from([("csep".to_string(), ExternalParameterValue::Bool(true))]),
            BTreeMap::from([("overlap".to_string(), ExternalParameterValue::Float(9.0))]),
        ] {
            let config = RcAstroProcessing {
                steps: vec![RcAstroStep {
                    provider: "sxt".into(),
                    parameters,
                }],
            };
            assert!(normalize_against_schemas(&config, &schemas).is_err());
        }
    }

    #[test]
    fn steps_run_in_canonical_order() {
        let config = RcAstroProcessing {
            steps: vec![step("sxt"), step("bxt"), step("nxt")],
        };
        let ordered: Vec<&str> = config
            .ordered()
            .iter()
            .map(|step| step.provider.as_str())
            .collect();
        assert_eq!(ordered, vec!["bxt", "nxt", "sxt"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_chain_runs_once_and_the_cache_serves_the_second_apply() {
        let cache = tempfile::tempdir().unwrap();
        // Points the module at the stand-in for this test. Env mutation is
        // process-wide, so keep the whole flow inside one test.
        let tool = super::test_tool::install(false);

        let config = RcAstroProcessing {
            steps: vec![RcAstroStep {
                provider: "sxt".into(),
                parameters: BTreeMap::from([(
                    "stars".to_string(),
                    ExternalParameterValue::Bool(true),
                )]),
            }],
        };
        // The tools run on this server's own worker, through the board, at
        // the versions it offers.
        let workers = psf_guard_workers::workers::Workers::default();
        let runner = psf_guard_workers::workers::rc_astro::RcAstroRunner {
            workers: &workers,
            person: true,
        };
        let schemas = schemas_for(&workers, &config).unwrap();
        let image = LinearImage::new(3, 2, 1, vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0]).unwrap();

        let mut reported: Vec<(String, f32)> = Vec::new();
        let first = apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &["a".repeat(64)],
                config: &config,
                schemas: &schemas,
            },
            &image,
            &[],
            &mut |stage, fraction| reported.push((stage.to_string(), fraction)),
            None,
            &mut || Ok(()),
        )
        .unwrap();
        assert!(first.result.has_stars);
        assert!(first.stars.is_some());
        for (processed, original) in first.image.data.iter().zip(&image.data) {
            assert!((processed - original).abs() < 1e-2);
        }
        // A one-step chain reports the step start at 0 and the tool's own
        // fractions unscaled.
        assert_eq!(
            reported.first().map(|(stage, _)| stage.as_str()),
            Some("RC-Astro StarXTerminator")
        );
        assert_eq!(reported.first().map(|(_, fraction)| *fraction), Some(0.0));
        assert!(reported.iter().any(|(_, fraction)| *fraction >= 1.0));

        let second = apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &["a".repeat(64)],
                config: &config,
                schemas: &schemas,
            },
            &image,
            &[],
            &mut |_, _| {},
            None,
            &mut || Ok(()),
        )
        .unwrap();
        assert!(second.result.has_stars);

        let invocations = tool.invocations_log();
        assert_eq!(
            invocations.lines().count(),
            1,
            "second apply must be a cache hit"
        );

        // The regression this cache layout exists for: run BlurX alone, then
        // add NoiseX. The longer chain must resume from the cached BlurX
        // artifact instead of running BlurX again. (Same test because the
        // env-var override is process-wide.)
        let bxt = RcAstroProcessing {
            steps: vec![step("bxt")],
        };
        let bxt_nxt = RcAstroProcessing {
            steps: vec![step("bxt"), step("nxt")],
        };
        let chain_schemas = schemas_for(&workers, &bxt_nxt).unwrap();
        let bxt_ids = vec!["b".repeat(64)];
        let both_ids = vec!["b".repeat(64), "c".repeat(64)];
        apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &bxt_ids,
                config: &bxt,
                schemas: &chain_schemas,
            },
            &image,
            &[],
            &mut |_, _| {},
            None,
            &mut || Ok(()),
        )
        .unwrap();
        let mut reported: Vec<(String, f32)> = Vec::new();
        let extended = apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &both_ids,
                config: &bxt_nxt,
                schemas: &chain_schemas,
            },
            &image,
            &[],
            &mut |stage, fraction| reported.push((stage.to_string(), fraction)),
            None,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(extended.result.steps.len(), 2);
        // The resumed chain reports only the step it actually runs, at its
        // place in the whole chain: NoiseX starts at fraction 1/2.
        assert_eq!(
            reported.first().map(|(stage, _)| stage.as_str()),
            Some("RC-Astro NoiseXTerminator")
        );
        assert_eq!(reported.first().map(|(_, fraction)| *fraction), Some(0.5));
        let invocations = tool.invocations_log();
        assert_eq!(
            invocations.lines().count(),
            3,
            "adding NoiseX must reuse the cached BlurX artifact: expected \
             one sxt run, one bxt run, and one nxt run"
        );

        // The other half of the claim: a longer chain persists its
        // intermediate prefixes as it runs. Run [bxt, nxt] under fresh
        // identities, then ask for [bxt] alone with the prefix id — a full
        // cache hit with no tool spawned.
        let fresh_ids = vec!["e".repeat(64), "f".repeat(64)];
        apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &fresh_ids,
                config: &bxt_nxt,
                schemas: &chain_schemas,
            },
            &image,
            &[],
            &mut |_, _| {},
            None,
            &mut || Ok(()),
        )
        .unwrap();
        let bxt_alone = apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &fresh_ids[..1],
                config: &bxt,
                schemas: &chain_schemas,
            },
            &image,
            &[],
            &mut |_, _| {},
            None,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(bxt_alone.result.steps.len(), 1);

        // A full-chain hit must keep the prefixes under it alive: age the
        // BlurX prefix manifest past the sweep, serve the chain from cache,
        // and the prefix manifest must come back fresh.
        let bxt_manifest = rc_astro_manifest_path(cache.path(), &fresh_ids[0]);
        let a_month_ago =
            std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 3600);
        std::fs::File::options()
            .append(true)
            .open(&bxt_manifest)
            .unwrap()
            .set_modified(a_month_ago)
            .unwrap();
        apply_rc_astro(
            runner,
            ChainSteps {
                stack_root: cache.path(),
                chain_ids: &fresh_ids,
                config: &bxt_nxt,
                schemas: &chain_schemas,
            },
            &image,
            &[],
            &mut |_, _| {},
            None,
            &mut || Ok(()),
        )
        .unwrap();
        let prefix_age = std::fs::metadata(&bxt_manifest)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap_or_default();
        assert!(
            prefix_age < std::time::Duration::from_secs(3600),
            "a full-chain cache hit must refresh the intermediate prefix \
             manifests, or the sweep strands the chain's resume points"
        );

        let invocations = tool.invocations_log();
        assert_eq!(
            invocations.lines().count(),
            5,
            "the fresh [bxt, nxt] run adds two invocations; the [bxt] \
             replay and the full-chain replay must both be cache hits"
        );
    }
}

/// A stand-in `rc-astro` for tests. The executable is named by a
/// process-wide environment variable, so one test at a time holds it.
#[cfg(all(any(test, feature = "test-support"), unix))]
pub mod test_tool {
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    /// The installed stand-in. Dropping it takes the variable away again.
    pub struct FakeTool {
        dir: tempfile::TempDir,
        _lock: MutexGuard<'static, ()>,
    }

    impl FakeTool {
        pub fn fail_star_removal(&self) {
            std::fs::write(self.dir.path().join("fail-sxt"), b"").unwrap();
        }

        /// Let the held run in hand finish; the next run holds again.
        pub fn release(&self) {
            std::fs::write(self.dir.path().join("release"), b"").unwrap();
        }

        /// Have the next license check fail as an offline computer's does.
        pub fn go_offline(&self) {
            std::fs::write(self.dir.path().join("offline"), b"").unwrap();
        }

        /// Have a license check wait, once it is logged, until
        /// [`FakeTool::release_license`], so a test can act while it runs.
        pub fn hold_license(&self) {
            std::fs::write(self.dir.path().join("hold-license"), b"").unwrap();
        }

        /// Let the held license check, and later ones, answer.
        pub fn release_license(&self) {
            let _ = std::fs::remove_file(self.dir.path().join("hold-license"));
        }

        /// One line per license check the tool was asked for.
        pub fn license_calls(&self) -> usize {
            std::fs::read_to_string(self.dir.path().join("license-calls"))
                .unwrap_or_default()
                .lines()
                .count()
        }

        /// One line per run the tool started, naming the tool.
        pub fn invocations_log(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("invocations")).unwrap_or_default()
        }

        pub fn invocations(&self) -> usize {
            self.invocations_log().lines().count()
        }

        /// The process of the run in hand, once it has started.
        pub fn pid(&self) -> Option<u32> {
            std::fs::read_to_string(self.dir.path().join("pid"))
                .ok()?
                .trim()
                .parse()
                .ok()
        }

        /// The exchange folder the run in hand reads its input from.
        pub fn workdir(&self) -> Option<PathBuf> {
            let text = std::fs::read_to_string(self.dir.path().join("workdir")).ok()?;
            Some(PathBuf::from(text.trim()))
        }
    }

    impl Drop for FakeTool {
        fn drop(&mut self) {
            // A failed test must not leave a held run waiting out the
            // silence timeout before the runtime can shut down.
            let _ = std::fs::write(self.dir.path().join("release"), b"");
            self.release_license();
            // SAFETY: the lock this guard holds keeps every test that reads
            // or writes the variable out while it changes.
            unsafe { std::env::remove_var("PSF_GUARD_RC_ASTRO") };
        }
    }

    /// Install a stand-in that answers `rc-astro <tool> --json` with a
    /// licensed schema and, on a run, copies its input to its output, writes
    /// a stars sidecar when asked, and logs each run. A `hold`ing tool
    /// reports half done, then waits for [`FakeTool::release`] before it
    /// writes anything, so a test can watch a run in progress or stop it;
    /// each release lets one run through.
    pub fn install(hold: bool) -> FakeTool {
        use std::os::unix::fs::PermissionsExt;
        let lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rc-astro");
        let state = dir.path().display();
        let hold = if hold {
            format!(
                r#"echo '{{"event":"progress","done":50.0}}'
while [ ! -f "{state}/release" ] && [ -d "{state}" ]; do sleep 0.05; done
rm -f "{state}/release"
"#
            )
        } else {
            String::new()
        };
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "license" ]; then
  echo "$@" >> "{state}/license-calls"
  while [ -f "{state}/hold-license" ]; do sleep 0.05; done
  echo '{{"event":"info","topic":"version","cliVersion":"9.9.9-test","schemaVersion":6}}'
  if [ -f "{state}/offline" ]; then echo '{{"event":"error","message":"Could not reach the RC-Astro license server"}}'; exit 77; fi
  echo '{{"event":"info","topic":"licenseReport","operation":"check","computer":"ann@stand-in","account":{{"email":"user@example.com"}},"activationUrl":"https://www.rc-astro.com/account","licenseStatus":[{{"product":"nxt","name":"NoiseXTerminator","status":"permanent","message":"Permanent license through ML4","mlVersion":4}}]}}'
  exit 0
fi
if [ "$2" = "--json" ]; then
  case "$1" in
    bxt) name="BlurXTerminator" ;;
    nxt) name="NoiseXTerminator" ;;
    sxt) name="StarXTerminator" ;;
    *) name="$1" ;;
  esac
  parameters='[]'
  if [ "$1" = "sxt" ]; then parameters='[{{"label":"Generate Star Image","name":"stars","flag":"--stars","type":"bool","default":false}},{{"label":"Unscreen Stars","name":"unscreen","flag":"--unscreen","type":"bool","default":false}},{{"label":"Tile Overlap","name":"overlap","flag":"--overlap","type":"float","default":0.2,"min":0,"max":0.5}}]'; fi
  echo '{{"schemaVersion":6,"cliVersion":"9.9.9-test","key":"'"$1"'","name":"RC-Astro '"$name"'","mlVersion":4,"parameters":'"$parameters"'}}'
  exit 0
fi
echo "$1" >> "{state}/invocations"
if [ "$1" = "sxt" ] && [ -f "{state}/fail-sxt" ]; then echo 'Synthetic star separation failure' >&2; exit 1; fi
out=""
input=""
stars=0
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    --stars) stars=1; shift ;;
    --host|--depth|--device) shift 2 ;;
    --*|sxt|bxt|nxt) shift ;;
    *) input="$1"; shift ;;
  esac
done
# Renamed into place, so a reader never sees a half-written file.
echo $$ > "{state}/pid.tmp" && mv "{state}/pid.tmp" "{state}/pid"
dirname "$input" > "{state}/workdir.tmp" && mv "{state}/workdir.tmp" "{state}/workdir"
{hold}cp "$input" "$out"
echo '{{"event":"progress","done":100.0}}'
echo '{{"event":"status","phase":"complete","output":"'"$out"'"}}'
if [ "$stars" = 1 ]; then
  sidecar="${{out%.fits}}-stars.fits"
  cp "$input" "$sidecar"
  echo '{{"event":"status","phase":"complete","output":"'"$sidecar"'"}}'
fi
"#
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: as in `Drop`, the lock serializes every test that touches
        // the variable.
        unsafe { std::env::set_var("PSF_GUARD_RC_ASTRO", &path) };
        FakeTool { dir, _lock: lock }
    }

    #[test]
    fn a_chain_with_star_removal_reports_a_starless_result() {
        use crate::rc_astro::{RcAstroStepResult, StackRcAstroResult};
        let result = |tools: &[&str], has_stars: bool| StackRcAstroResult {
            cli_version: "test".into(),
            steps: tools
                .iter()
                .map(|tool| RcAstroStepResult {
                    tool: (*tool).into(),
                    name: (*tool).into(),
                    ml_version: None,
                    version: None,
                    device: None,
                    warnings: Vec::new(),
                })
                .collect(),
            has_stars,
        };
        assert!(result(&["bxt", "sxt"], true).removed_stars());
        assert!(result(&["sxt"], false).removed_stars());
        assert!(!result(&["bxt", "nxt"], false).removed_stars());
    }
}
