//! A chain of processing tools over one linear image: sharpening, noise
//! reduction and star removal, each by the provider the chain names.
//!
//! This is a reversible tier of processing: the stack is never touched,
//! results are kept under their own identity, and a chain that is no
//! longer asked for is simply not read. Star removal keeps both halves:
//! the starless image is the processed result and the stars image is kept
//! beside it, so each can be stretched on its own.
//!
//! PSF Guard runs a chain's steps on its workers and PSF Studio runs them
//! on this computer; both go through [`apply_chain`], which keeps each
//! step's result so a chain that grew by one tool runs only that tool.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};

use seiza_stacking::{
    write_processed_image_fits_f32, ExternalParameterValue, ExternalToolRequest,
    ExternalToolSchema, LinearImage,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::steps::{self, Category};
use crate::star_parts::StarParts;

/// The version of the cache's layout and of what a chain's identity
/// hashes.
pub const RC_ASTRO_CACHE_VERSION: u32 = 3;

/// One step of a chain: a provider, which decides the step's category, and
/// its parameter values by schema parameter name.
///
/// A step is stored as `{category, provider, parameters}`. Steps stored
/// before providers were `{tool, parameters}`: the tool's name is the
/// provider's key, so they read as the same step, and `tool` is still
/// written beside `provider` for a release older than providers that reads
/// the same file.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(as = "WrittenStep"))]
pub struct ProcessingStep {
    pub provider: String,
    pub parameters: BTreeMap<String, ExternalParameterValue>,
}

/// A [`ProcessingStep`] as the browser reads and writes it. The server
/// writes the provider's key as both `provider` and `tool`, with the
/// provider's category when it knows it, and reads a step with either key.
#[cfg(feature = "ts")]
#[derive(ts_rs::TS)]
#[ts(rename = "ProcessingStep")]
pub struct WrittenStep {
    /// The provider's key.
    pub tool: String,
    #[ts(optional)]
    pub provider: Option<String>,
    #[ts(optional)]
    pub category: Option<Category>,
    pub parameters: BTreeMap<String, ExternalParameterValue>,
}

/// The name steps had while RC-Astro's tools were the only providers.
pub type RcAstroStep = ProcessingStep;

impl ProcessingStep {
    /// What the step does, when this build knows its provider.
    pub fn category(&self) -> Option<Category> {
        steps::category_of(&self.provider)
    }
}

impl Serialize for ProcessingStep {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Stored<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            category: Option<Category>,
            provider: &'a str,
            tool: &'a str,
            parameters: &'a BTreeMap<String, ExternalParameterValue>,
        }
        // An identity hashes the step as it was written before providers.
        if steps::encoding_identity() {
            #[derive(Serialize)]
            struct Keyed<'a> {
                tool: &'a str,
                parameters: &'a BTreeMap<String, ExternalParameterValue>,
            }
            return Keyed {
                tool: &self.provider,
                parameters: &self.parameters,
            }
            .serialize(serializer);
        }
        Stored {
            category: self.category(),
            provider: &self.provider,
            tool: &self.provider,
            parameters: &self.parameters,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ProcessingStep {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Stored {
            #[serde(default)]
            category: Option<Category>,
            #[serde(default)]
            provider: Option<String>,
            #[serde(default)]
            tool: Option<String>,
            #[serde(default)]
            parameters: BTreeMap<String, ExternalParameterValue>,
        }
        let stored = Stored::deserialize(deserializer)?;
        let provider = stored
            .provider
            .or(stored.tool)
            .ok_or_else(|| serde::de::Error::missing_field("provider"))?;
        // A category that is not the provider's is a mistake, not a choice.
        if let (Some(given), Some(known)) = (stored.category, steps::category_of(&provider))
            && given != known
        {
            return Err(serde::de::Error::custom(format!(
                "{provider} is a {} provider, not {}",
                known.label().to_lowercase(),
                given.label().to_lowercase()
            )));
        }
        Ok(Self {
            provider,
            parameters: stored.parameters,
        })
    }
}

/// The requested chain: at most one step in each category.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProcessingChain {
    pub steps: Vec<ProcessingStep>,
}

/// The name chains had while RC-Astro's tools were the only providers.
pub type RcAstroProcessing = ProcessingChain;

impl ProcessingChain {
    /// Refuse a request the run loop would fail on anyway, with a clearer
    /// message and before anything is hashed or cached.
    pub fn validate(&self) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err("The processing lists no steps".into());
        }
        let mut seen: Vec<(Category, &str)> = Vec::new();
        for step in &self.steps {
            let Some(category) = step.category() else {
                return Err(format!("unknown processing step {:?}", step.provider));
            };
            if let Some((_, other)) = seen.iter().find(|(found, _)| *found == category) {
                return Err(if *other == step.provider {
                    format!("processing step {:?} is listed twice", step.provider)
                } else {
                    format!(
                        "{} runs one provider, not both {other:?} and {:?}",
                        category.label(),
                        step.provider
                    )
                });
            }
            seen.push((category, &step.provider));
        }
        Ok(())
    }

    /// Whether a step of the chain removes the stars, whichever provider
    /// does it.
    pub fn removes_stars(&self) -> bool {
        self.steps
            .iter()
            .any(|step| step.category() == Some(Category::StarRemoval))
    }

    /// Steps in canonical run order, regardless of request order: sharpen
    /// the linear data, reduce its noise, then separate the stars.
    pub fn ordered(&self) -> Vec<&ProcessingStep> {
        let mut steps: Vec<&ProcessingStep> = self.steps.iter().collect();
        steps.sort_by_key(|step| {
            steps::PROVIDERS
                .iter()
                .position(|provider| provider.key == step.provider)
                .unwrap_or(usize::MAX)
        });
        steps
    }
}

/// One executed step, reported back to the client.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RcAstroStepResult {
    pub tool: String,
    pub name: String,
    pub ml_version: Option<i64>,
    /// What ran the step, when it is not an RC-Astro tool: the noise
    /// model's name, backend and Seiza version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub version: Option<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// The whole chain's outcome, reported back to the client.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackRcAstroResult {
    /// The rc-astro CLI's version; empty when no RC-Astro tool ran.
    pub cli_version: String,
    pub steps: Vec<RcAstroStepResult>,
    /// Whether a stars image was produced and stored beside the result.
    pub has_stars: bool,
}

impl StackRcAstroResult {
    /// Whether StarXTerminator ran, so the result is starless, whether or
    /// not it kept the stars as an image of their own.
    pub fn removed_stars(&self) -> bool {
        self.steps
            .iter()
            .any(|step| steps::category_of(&step.tool) == Some(Category::StarRemoval))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CachedRcAstro {
    pub schema_version: u32,
    pub rc_astro_id: String,
    pub config: RcAstroProcessing,
    pub result: StackRcAstroResult,
    /// Written after PSF Guard told rc-astro the rows are top-down, so they
    /// are in the order they were stored. See `exchange_headers`.
    #[serde(default)]
    pub rows_as_stored: bool,
    /// The parts a star removal kept apart from the stars, each stored
    /// beside the result under its word: `halos` is in `halos.fits`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

impl CachedRcAstro {
    /// The parts the manifest lists, by their kinds. A word that is no
    /// part's is left out, so a manifest that lists one is incomplete.
    fn part_kinds(&self) -> Vec<crate::studio::Made> {
        self.parts
            .iter()
            .filter_map(|word| {
                crate::studio::Made::PARTS
                    .into_iter()
                    .find(|made| made.word() == word)
            })
            .collect()
    }
}

/// Has a star removal step save the stars as an image of their own, with
/// Unscreen Stars off, so they are linear and can be added back. Refuses a
/// tool that cannot save its stars.
pub fn keep_linear_stars(
    step: &mut ProcessingStep,
    schema: &ExternalToolSchema,
) -> Result<(), String> {
    let star_parameter = schema
        .parameters
        .iter()
        .find(|p| matches!(p.name.as_str(), "stars" | "difference") && p.flag.is_some())
        .ok_or_else(|| format!("{} cannot save the stars it removes", step.provider))?;
    step.parameters
        .retain(|name, _| name != "stars" && name != "difference");
    step.parameters.insert(
        star_parameter.name.clone(),
        ExternalParameterValue::Bool(true),
    );
    if let Some(unscreen) = schema
        .parameters
        .iter()
        .find(|p| p.name == "unscreen" && p.flag.is_some())
    {
        match unscreen.kind {
            seiza_stacking::ExternalParameterKind::Bool { default: false } => {
                step.parameters.remove("unscreen");
            }
            _ => {
                step.parameters
                    .insert("unscreen".into(), ExternalParameterValue::Bool(false));
            }
        }
    }
    Ok(())
}

/// Canonicalize a request against the live schemas: refuse unknown,
/// GUI-only, and out-of-range parameters with a clear message before
/// anything runs, and coerce a whole-number float (which JSON delivers as
/// an integer) to its float form. Coercion must happen before hashing:
/// `1` and `1.0` are the same request and must share one cache identity.
pub fn normalize_against_schemas(
    config: &RcAstroProcessing,
    schemas: &[(String, ExternalToolSchema)],
) -> Result<RcAstroProcessing, String> {
    let mut steps = Vec::new();
    for step in config.ordered() {
        let (_, schema) = schemas
            .iter()
            .find(|(tool, _)| tool == &step.provider)
            .ok_or_else(|| format!("no schema for processing step {:?}", step.provider))?;
        let mut parameters = BTreeMap::new();
        for (name, value) in &step.parameters {
            let parameter = schema
                .parameters
                .iter()
                .find(|parameter| &parameter.name == name)
                .ok_or_else(|| format!("{}: unknown parameter {name:?}", schema.name))?;
            if parameter.flag.is_none() {
                return Err(format!(
                    "{}: parameter {name:?} cannot be set from the CLI",
                    schema.name
                ));
            }
            let value = match (&parameter.kind, value) {
                (
                    seiza_stacking::ExternalParameterKind::Float { min, max, .. },
                    ExternalParameterValue::Int(raw),
                ) => {
                    let coerced = *raw as f64;
                    if coerced < *min || coerced > *max {
                        return Err(format!(
                            "{}: {name} = {coerced} is outside [{min}, {max}]",
                            schema.name
                        ));
                    }
                    ExternalParameterValue::Float(coerced)
                }
                (
                    seiza_stacking::ExternalParameterKind::Float { min, max, .. },
                    ExternalParameterValue::Float(v),
                ) => {
                    if !v.is_finite() || v < min || v > max {
                        return Err(format!(
                            "{}: {name} = {v} is outside [{min}, {max}]",
                            schema.name
                        ));
                    }
                    ExternalParameterValue::Float(*v)
                }
                (
                    seiza_stacking::ExternalParameterKind::Int { min, max, .. },
                    ExternalParameterValue::Int(v),
                ) => {
                    if v < min || v > max {
                        return Err(format!(
                            "{}: {name} = {v} is outside [{min}, {max}]",
                            schema.name
                        ));
                    }
                    ExternalParameterValue::Int(*v)
                }
                // The mirror coercion: the schema hands int bounds back as
                // JSON numbers, so a UI clamping to them sends 2.0 for 2.
                (
                    seiza_stacking::ExternalParameterKind::Int { min, max, .. },
                    ExternalParameterValue::Float(real),
                ) => {
                    if !real.is_finite() || real.fract() != 0.0 {
                        return Err(format!(
                            "{}: {name} = {real} is not a whole number",
                            schema.name
                        ));
                    }
                    let v = *real as i64;
                    if v < *min || v > *max {
                        return Err(format!(
                            "{}: {name} = {v} is outside [{min}, {max}]",
                            schema.name
                        ));
                    }
                    ExternalParameterValue::Int(v)
                }
                (
                    seiza_stacking::ExternalParameterKind::Bool { .. },
                    ExternalParameterValue::Bool(v),
                ) => ExternalParameterValue::Bool(*v),
                (expected, provided) => {
                    return Err(format!(
                        "{}: parameter {name:?} expects {expected:?}, got {provided:?}",
                        schema.name
                    ));
                }
            };
            parameters.insert(name.clone(), value);
        }
        steps.push(ProcessingStep {
            provider: step.provider.clone(),
            parameters,
        });
    }
    Ok(RcAstroProcessing { steps })
}

/// Why a chain has no identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainIdError {
    /// A step could not be encoded.
    Encode(String),
    /// No schema was given for this provider.
    NoSchema(String),
}

impl std::fmt::Display for ChainIdError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Encode(error) => write!(
                formatter,
                "the processing step could not be encoded: {error}"
            ),
            Self::NoSchema(provider) => {
                write!(formatter, "no schema for processing step {provider:?}")
            }
        }
    }
}

impl std::error::Error for ChainIdError {}

/// The cache identities of one processing chain over one source: one id per
/// canonical-order prefix, ending with the whole chain's id.
///
/// Each step's id folds the previous id together with only that step's
/// configuration and tool versions, so a change to a later step leaves every
/// earlier id — and its cached artifact — untouched. Turning NoiseX on after
/// a BlurX run reuses the BlurX output instead of recomputing it. The base
/// includes the deconvolution identity because the chain processes the
/// deconvolved image, not the raw stack, and each step's CLI and model
/// versions because an upgrade changes the output for identical inputs. It
/// also includes Seiza's exchange version, which defines how an image is
/// written for a tool and read back: version 4 writes the few samples of a
/// 0-to-1 stack that lie above 1 at 1, so a tool's output changes.
pub fn rc_astro_chain_ids(
    database_id: &str,
    source_key: &str,
    source_revision: &str,
    config: &RcAstroProcessing,
    schemas: &[(String, ExternalToolSchema)],
    deconvolution_id: Option<&str>,
) -> Result<Vec<String>, ChainIdError> {
    let mut hasher = Sha256::new();
    hasher.update(database_id.as_bytes());
    hasher.update(source_key.as_bytes());
    hasher.update(source_revision.as_bytes());
    hasher.update(RC_ASTRO_CACHE_VERSION.to_le_bytes());
    hasher.update(b"exchange");
    hasher.update(seiza_stacking::EXTERNAL_EXCHANGE_VERSION.to_le_bytes());
    hasher.update(b"deconvolution");
    hasher.update(deconvolution_id.unwrap_or("none").as_bytes());
    let mut previous = hasher.finalize();

    let mut ids = Vec::new();
    // The canonical order is the identity: two requests that run the same
    // steps the same way cache as one.
    for step in config.ordered() {
        let encoded =
            steps::identity_json(step).map_err(|error| ChainIdError::Encode(error.to_string()))?;
        let (_, schema) = schemas
            .iter()
            .find(|(tool, _)| tool == &step.provider)
            .ok_or_else(|| ChainIdError::NoSchema(step.provider.clone()))?;
        let mut hasher = Sha256::new();
        hasher.update(previous);
        hasher.update(&encoded);
        hasher.update(step.provider.as_bytes());
        hasher.update(schema.cli_version.as_bytes());
        hasher.update(schema.ml_version.unwrap_or(0).to_le_bytes());
        previous = hasher.finalize();
        let mut id = String::with_capacity(64);
        for byte in previous {
            write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
        }
        ids.push(id);
    }
    Ok(ids)
}

/// The folder that keeps one prefix of a chain, under the cache at
/// `stack_root`.
pub fn rc_astro_dir(stack_root: &FsPath, rc_astro_id: &str) -> PathBuf {
    super::cache_folder(stack_root, super::RC_ASTRO_FOLDER).join(rc_astro_id)
}

pub fn rc_astro_manifest_path(stack_root: &FsPath, rc_astro_id: &str) -> PathBuf {
    rc_astro_dir(stack_root, rc_astro_id).join("manifest.json")
}

pub fn rc_astro_fits_path(stack_root: &FsPath, rc_astro_id: &str) -> PathBuf {
    rc_astro_dir(stack_root, rc_astro_id).join("processed.fits")
}

pub fn rc_astro_stars_path(stack_root: &FsPath, rc_astro_id: &str) -> PathBuf {
    rc_astro_dir(stack_root, rc_astro_id).join("stars.fits")
}

/// Where a part a star removal kept apart from the stars is stored beside
/// a step's result, such as `halos.fits`.
pub fn star_part_path(
    stack_root: &FsPath,
    rc_astro_id: &str,
    made: crate::studio::Made,
) -> PathBuf {
    rc_astro_dir(stack_root, rc_astro_id).join(crate::star_parts::part_file_name(made))
}

pub struct RcAstroOutcome {
    /// The processed linear image — the starless one when stars were
    /// removed.
    pub image: LinearImage,
    /// The stars image, when star removal kept one.
    pub stars: Option<LinearImage>,
    /// The parts star removal kept apart from the stars.
    pub parts: StarParts,
    pub result: StackRcAstroResult,
}

/// What one step made of an image: what a tool returns through Seiza's
/// type, and the parts a star removal kept apart from the stars.
pub struct StepImages {
    pub processed: seiza_stacking::ProcessedStackImage,
    pub parts: StarParts,
}

impl From<seiza_stacking::ProcessedStackImage> for StepImages {
    /// A step that kept no part apart.
    fn from(processed: seiza_stacking::ProcessedStackImage) -> Self {
        Self {
            processed,
            parts: StarParts::default(),
        }
    }
}

/// Mark a cache entry as recently useful, so age-based pruning keeps live
/// variants and drops abandoned ones.
fn refresh_manifest_mtime(manifest_path: &FsPath) {
    if let Ok(file) = std::fs::File::options().append(true).open(manifest_path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// One prefix's manifest, when the prefix is complete in the cache: the
/// manifest matches the id and the steps, and the processed FITS (and the
/// stars FITS and each part's, when it has them) are written.
/// `persist_prefix` writes the manifest last, so a prefix still being
/// written does not count.
pub fn cached_prefix_manifest(
    stack_root: &FsPath,
    rc_astro_id: &str,
    prefix: &RcAstroProcessing,
) -> Option<CachedRcAstro> {
    let bytes = std::fs::read(rc_astro_manifest_path(stack_root, rc_astro_id)).ok()?;
    let cached = serde_json::from_slice::<CachedRcAstro>(&bytes).ok()?;
    (cached.schema_version == RC_ASTRO_CACHE_VERSION
        && cached.rc_astro_id == rc_astro_id
        && &cached.config == prefix
        && rc_astro_fits_path(stack_root, rc_astro_id).is_file()
        && (!cached.result.has_stars || rc_astro_stars_path(stack_root, rc_astro_id).is_file())
        && cached.part_kinds().len() == cached.parts.len()
        && cached
            .part_kinds()
            .into_iter()
            .all(|made| star_part_path(stack_root, rc_astro_id, made).is_file())
        && (cached.rows_as_stored || stored_top_down(&rc_astro_fits_path(stack_root, rc_astro_id))))
    .then_some(cached)
}

/// Whether a result written before `rows_as_stored` has its rows in order:
/// only when its stack said `ROWORDER = 'TOP-DOWN'`, which the result kept.
/// rc-astro reversed the rows of every other stack, so that result runs
/// again.
fn stored_top_down(fits: &FsPath) -> bool {
    seiza_image_io::read_header(fits)
        .map(|header| header.cards)
        .is_ok_and(|headers| {
            headers.iter().any(|(key, value)| {
                key == "ROWORDER"
                    && matches!(value, seiza_fits::HeaderValue::String(order)
                    if order.trim().eq_ignore_ascii_case("TOP-DOWN"))
            })
        })
}

/// Whether a whole chain's result is in the cache, without reading its
/// pixels: the test `apply_rc_astro` uses before it runs a tool.
pub fn rc_astro_chain_cached(
    stack_root: &FsPath,
    chain_ids: &[String],
    config: &RcAstroProcessing,
) -> bool {
    let ordered = config.ordered();
    let whole = RcAstroProcessing {
        steps: ordered.iter().map(|step| (*step).clone()).collect(),
    };
    chain_ids.len() == ordered.len()
        && chain_ids
            .last()
            .is_some_and(|id| cached_prefix_manifest(stack_root, id, &whole).is_some())
}

/// Load one cached prefix, or say why it does not serve. A hit refreshes
/// the manifest mtime.
fn load_cached_prefix(
    stack_root: &FsPath,
    rc_astro_id: &str,
    prefix: &RcAstroProcessing,
) -> Option<(
    LinearImage,
    Option<LinearImage>,
    StarParts,
    StackRcAstroResult,
)> {
    let fits = rc_astro_fits_path(stack_root, rc_astro_id);
    let stars_fits = rc_astro_stars_path(stack_root, rc_astro_id);
    let cached = cached_prefix_manifest(stack_root, rc_astro_id, prefix)?;
    refresh_manifest_mtime(&rc_astro_manifest_path(stack_root, rc_astro_id));
    let processed = crate::image_io::open_linear_frame(&fits).ok()?.image;
    let stars = if cached.result.has_stars {
        Some(crate::image_io::open_linear_frame(&stars_fits).ok()?.image)
    } else {
        None
    };
    let mut parts = StarParts::default();
    for made in cached.part_kinds() {
        let part = star_part_path(stack_root, rc_astro_id, made);
        parts
            .set(made, crate::image_io::open_linear_frame(&part).ok()?.image)
            .ok()?;
    }
    Some((processed, stars, parts, cached.result))
}

/// A chain to run and the folder its results are kept in: one id per step,
/// from [`rc_astro_chain_ids`], the steps in their order, and the schema
/// each step runs with.
#[derive(Clone, Copy)]
pub struct ChainSteps<'a> {
    pub stack_root: &'a FsPath,
    pub chain_ids: &'a [String],
    pub config: &'a RcAstroProcessing,
    pub schemas: &'a [(String, ExternalToolSchema)],
}

/// Write one prefix's artifacts: the processed FITS, the stars FITS when one
/// exists, and the manifest naming what produced them.
pub fn persist_prefix(
    stack_root: &FsPath,
    rc_astro_id: &str,
    prefix: &RcAstroProcessing,
    image: &LinearImage,
    stars: Option<&LinearImage>,
    result: &StackRcAstroResult,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
) -> Result<(), String> {
    persist_prefix_with_parts(
        stack_root,
        rc_astro_id,
        prefix,
        PrefixImages {
            image,
            stars,
            parts: &StarParts::default(),
        },
        result,
        reference_headers,
    )
}

/// What a prefix of a chain made: the processed image, the stars when star
/// removal kept them, and the parts it kept apart from the stars.
#[derive(Clone, Copy)]
pub struct PrefixImages<'a> {
    pub image: &'a LinearImage,
    pub stars: Option<&'a LinearImage>,
    pub parts: &'a StarParts,
}

/// [`persist_prefix`] for a star removal that kept parts apart from the
/// stars: each part's FITS is written beside the stars'.
pub fn persist_prefix_with_parts(
    stack_root: &FsPath,
    rc_astro_id: &str,
    prefix: &RcAstroProcessing,
    images: PrefixImages<'_>,
    result: &StackRcAstroResult,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
) -> Result<(), String> {
    let PrefixImages {
        image,
        stars,
        parts,
    } = images;
    let fits = rc_astro_fits_path(stack_root, rc_astro_id);
    let stars_fits = rc_astro_stars_path(stack_root, rc_astro_id);
    let parent = fits
        .parent()
        .ok_or_else(|| "RC-Astro FITS path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    // Two writers within one process must never interleave into one temp
    // file.
    let unique = super::temporary_tag();
    let temporary = fits.with_extension(format!("{unique}.tmp.fits"));
    let mut cards = rc_astro_cards(result);
    cards.extend(
        reference_headers
            .iter()
            .filter(|(key, _)| matches!(key.as_str(), "STACKCNT" | "STACKREJ" | "NCOMBINE"))
            .map(|(key, value)| seiza_fits::WriteHeaderCard::new(key, value.clone())),
    );
    write_processed_image_fits_f32(&temporary, image, reference_headers, &cards)
        .map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, &fits).map_err(|error| error.to_string())?;
    if let Some(stars_image) = stars {
        let temporary = stars_fits.with_extension(format!("{unique}.tmp.fits"));
        write_processed_image_fits_f32(&temporary, stars_image, reference_headers, &cards)
            .map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &stars_fits).map_err(|error| error.to_string())?;
    }
    for (made, part) in parts.iter() {
        let part_fits = star_part_path(stack_root, rc_astro_id, made);
        let temporary = part_fits.with_extension(format!("{unique}.tmp.fits"));
        write_processed_image_fits_f32(&temporary, part, reference_headers, &cards)
            .map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &part_fits).map_err(|error| error.to_string())?;
    }
    super::write_json_atomic(
        &rc_astro_manifest_path(stack_root, rc_astro_id),
        &CachedRcAstro {
            schema_version: RC_ASTRO_CACHE_VERSION,
            rc_astro_id: rc_astro_id.into(),
            config: prefix.clone(),
            result: result.clone(),
            rows_as_stored: true,
            parts: parts
                .kinds()
                .into_iter()
                .map(|made| made.word().to_string())
                .collect(),
        },
    )
}

/// What runs one step of a chain: PSF Guard's workers, or the tools on this
/// computer.
pub trait StepRun {
    /// Whether the provider reads an image with its uncovered pixels left
    /// as they are. Otherwise the chain fills them before the run.
    fn reads_holes(&self, provider: &str) -> bool;

    /// What ran a step that is not an RC-Astro tool, for the step's
    /// report: a model's name, backend and version, from `schema`.
    fn version(&self, provider: &str, schema: &ExternalToolSchema) -> String;

    /// Runs the step over `image`. `progress` is told how much of the step
    /// is done and, when another machine runs it, which.
    fn run(
        &mut self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<seiza_stacking::ProcessedStackImage, String>;

    /// [`Self::run`], with the parts a star removal kept apart from the
    /// stars. A host whose tools keep none need not write it.
    fn run_with_parts(
        &mut self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<StepImages, String> {
        self.run(schema, request, image, headers, progress)
            .map(StepImages::from)
    }
}

/// Run (or reuse) the chain over one linear image. Every canonical prefix
/// is kept under its own identity from [`rc_astro_chain_ids`], so this
/// resumes from the deepest prefix already on disk: changing or adding a
/// later step reruns only from that step.
///
/// `before_step` is read before each tool starts; an error ends the chain
/// there, keeping the steps already kept. `host` runs each step.
pub fn apply_chain(
    chain: ChainSteps<'_>,
    image: &LinearImage,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
    on_progress: &mut dyn FnMut(&str, f32),
    before_step: &mut dyn FnMut() -> Result<(), String>,
    host: &mut dyn StepRun,
) -> Result<RcAstroOutcome, String> {
    let ChainSteps {
        stack_root,
        chain_ids,
        config,
        schemas,
    } = chain;
    let ordered = config.ordered();
    if chain_ids.len() != ordered.len() {
        return Err(format!(
            "RC-Astro chain lists {} ids for {} steps",
            chain_ids.len(),
            ordered.len()
        ));
    }
    let prefix_config = |end: usize| RcAstroProcessing {
        steps: ordered[..end].iter().map(|step| (*step).clone()).collect(),
    };

    // Resume from the deepest cached prefix — the whole chain when nothing
    // changed, an earlier step's output when only later steps did.
    let mut current = image.clone();
    let mut stars: Option<LinearImage> = None;
    let mut parts = StarParts::default();
    let mut steps = Vec::new();
    let mut cli_version = String::new();
    let mut resume_at = 0;
    for end in (1..=ordered.len()).rev() {
        if let Some((cached_image, cached_stars, cached_parts, cached_result)) =
            load_cached_prefix(stack_root, &chain_ids[end - 1], &prefix_config(end))
        {
            // The served prefix refreshed its own mtime; refresh the ones
            // under it too. A chain the user keeps re-applying must keep
            // its intermediate artifacts alive through the age sweep, or
            // the first later-step retune after two weeks reruns the whole
            // chain — the recompute this cache layout exists to avoid.
            for id in &chain_ids[..end - 1] {
                refresh_manifest_mtime(&rc_astro_manifest_path(stack_root, id));
            }
            if end == ordered.len() {
                return Ok(RcAstroOutcome {
                    image: cached_image,
                    stars: cached_stars,
                    parts: cached_parts,
                    result: cached_result,
                });
            }
            current = cached_image;
            stars = cached_stars;
            parts = cached_parts;
            cli_version = cached_result.cli_version.clone();
            steps = cached_result.steps;
            resume_at = end;
            break;
        }
    }

    let exchange_headers = exchange_headers(reference_headers);
    let total_steps = ordered.len().max(1);
    for (index, step) in ordered.iter().enumerate().skip(resume_at) {
        // Each finished step is already persisted below, so stopping here
        // keeps it for the next apply.
        before_step()?;
        let (_, schema) = schemas
            .iter()
            .find(|(tool, _)| tool == &step.provider)
            .ok_or_else(|| format!("no schema for processing step {:?}", step.provider))?;
        if steps::provider(&step.provider).is_none() {
            return Err(format!("unknown processing step {:?}", step.provider));
        }
        let reads_holes = host.reads_holes(&step.provider);
        // The chain's version line is rc-astro's; a model gives its own on
        // its step.
        let rc_astro = steps::is_rc_astro(&step.provider);
        if rc_astro {
            cli_version = schema.cli_version.clone();
        }
        let request = ExternalToolRequest {
            tool: step.provider.clone(),
            parameters: tool_settings_sent(&step.provider, &step.parameters, current.channels)
                .into_iter()
                .collect(),
            device: None,
        };
        on_progress(&schema.name, index as f32 / total_steps as f32);
        // The chain's overall fraction: completed steps plus this step's
        // own fraction, over the step count. A step on another machine
        // says which.
        let mut step_progress = |fraction: f32, worker: Option<&str>| {
            let stage = match worker {
                Some(worker) => format!("{} on {worker}", schema.name),
                None => schema.name.clone(),
            };
            on_progress(&stage, (index as f32 + fraction) / total_steps as f32)
        };
        // Neural tools require finite inputs. Padding must never become sky
        // coverage when a registered border comes back from the external tool.
        let mut padded = current.clone();
        if current.data.iter().any(|sample| !sample.is_finite()) {
            let statistics =
                seiza_stretch::StretchAnalysis::analyze(&current.data, current.channels, 200_000)
                    .map_err(|error| error.to_string())?
                    .channel_statistics();
            for (index, sample) in padded.data.iter_mut().enumerate() {
                if !sample.is_finite() {
                    *sample = statistics[index % current.channels]
                        .ok_or_else(|| "RC-Astro channel has no finite input pixels".to_string())?
                        .median as f32;
                }
            }
        }
        let StepImages {
            mut processed,
            parts: mut step_parts,
        } = host.run_with_parts(
            schema,
            &request,
            if reads_holes { &current } else { &padded },
            &exchange_headers,
            &mut step_progress,
        )?;
        restore_coverage(&current, &mut processed.image)?;
        if let Some(stars) = &mut processed.stars {
            restore_coverage(&current, stars)?;
        }
        for (_, part) in step_parts.iter_mut() {
            restore_coverage(&current, part)?;
        }
        // A star removal's stars and parts take the place of an earlier
        // removal's: they are what left the image this step was given.
        if let Some(step_stars) = processed.stars {
            stars = Some(step_stars);
            parts = step_parts;
        }
        steps.push(RcAstroStepResult {
            tool: step.provider.clone(),
            name: schema.name.clone(),
            ml_version: schema.ml_version,
            version: (!rc_astro).then(|| host.version(&step.provider, schema)),
            device: processed.device.clone(),
            warnings: processed.warnings.clone(),
        });
        current = processed.image;

        // Persist this prefix under its own identity: a later request that
        // shares it — the same steps with a new step added, or a later step
        // changed — resumes from here instead of rerunning the tools.
        let so_far = StackRcAstroResult {
            cli_version: cli_version.clone(),
            steps: steps.clone(),
            has_stars: stars.is_some(),
        };
        persist_prefix_with_parts(
            stack_root,
            &chain_ids[index],
            &prefix_config(index + 1),
            PrefixImages {
                image: &current,
                stars: stars.as_ref(),
                parts: &parts,
            },
            &so_far,
            reference_headers,
        )?;
    }

    let result = StackRcAstroResult {
        cli_version,
        steps,
        has_stars: stars.is_some(),
    };

    Ok(RcAstroOutcome {
        image: current,
        stars,
        parts,
        result,
    })
}

/// The headers for the file rc-astro reads. rc-astro reads a FITS without
/// `ROWORDER`, or one that says `BOTTOM-UP`, as bottom-up and writes its
/// result top-down, which reverses the rows in the file. PSF Guard reads
/// rows in the order they are stored, so the exchange file always says
/// `TOP-DOWN`, and the result comes back with its rows where they were.
/// A WBPP master carries no `ROWORDER`; N.I.N.A. frames say `TOP-DOWN`.
fn exchange_headers(
    reference_headers: &[(String, seiza_fits::HeaderValue)],
) -> Vec<(String, seiza_fits::HeaderValue)> {
    reference_headers
        .iter()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("ROWORDER"))
        .cloned()
        .chain(std::iter::once((
            "ROWORDER".to_string(),
            seiza_fits::HeaderValue::String("TOP-DOWN".into()),
        )))
        .collect()
}

pub fn restore_coverage(input: &LinearImage, output: &mut LinearImage) -> Result<(), String> {
    if (input.width, input.height, input.channels) != (output.width, output.height, output.channels)
    {
        return Err("RC-Astro output geometry does not match the input".into());
    }
    for (source, sample) in input.data.iter().zip(&mut output.data) {
        if !source.is_finite() {
            *sample = f32::NAN;
        } else if !sample.is_finite() {
            return Err("RC-Astro returned a non-finite pixel inside valid input coverage".into());
        }
    }
    Ok(())
}

/// The cards that say what processed a result: RC-Astro's tools, Seiza's
/// models, or both. The first model a chain ran is in `SEIZAMDL` and a
/// second in `SEIZAMD2`. A GraXpert step's version and background model are in
/// `SEIZAGXP`.
fn rc_astro_cards(result: &StackRcAstroResult) -> Vec<seiza_fits::WriteHeaderCard> {
    let text = |key: &str, value: &str, comment: &str| {
        seiza_fits::WriteHeaderCard::new(key, seiza_fits::HeaderValue::String(value.into()))
            .with_comment(comment)
    };
    let mut cards = Vec::new();
    if result.steps.iter().any(|step| step.version.is_none()) {
        cards.push(text(
            "SEIZARCA",
            "RC-ASTRO",
            "processed by RC-Astro standalone tools",
        ));
    }
    let graxpert = |step: &&RcAstroStepResult| step.tool == super::graxpert::KEY;
    if let Some(version) = result
        .steps
        .iter()
        .find(graxpert)
        .and_then(|step| step.version.as_deref())
    {
        cards.push(text("SEIZAGXP", version, "GraXpert and background model"));
    }
    let models = result
        .steps
        .iter()
        .filter(|step| !graxpert(step))
        .filter_map(|step| step.version.as_deref());
    for (key, version) in ["SEIZAMDL", "SEIZAMD2"].into_iter().zip(models) {
        let model = version.split(' ').next().unwrap_or(version);
        cards.push(text(key, model, "Seiza learned model"));
    }
    cards.push(text("SEIZATRF", "LINEAR", "linear sample transfer"));
    cards
}
/// Whether the tool `provider`'s setting `name` applies to an image of
/// `channels` channels. NoiseXTerminator's intensity and color settings
/// (`denoise-intensity`, `denoise-color` and their high- and low-frequency
/// forms) split its Denoise between brightness and color, which an image of
/// one channel does not have: there they are the Denoise setting again, and
/// the tool refuses both at once. They are not sent for one channel.
pub fn tool_setting_applies(provider: &str, name: &str, channels: usize) -> bool {
    !(provider == "nxt"
        && channels == 1
        && (name.starts_with("denoise-intensity") || name.starts_with("denoise-color")))
}

/// The settings of the tool `provider` that are sent to it for an image
/// of `channels` channels: the ones that apply
/// ([`tool_setting_applies`]), and for NoiseXTerminator a set of Denoise
/// settings that no two of cover the same band.
///
/// NoiseXTerminator denoises four bands: brightness and color, each at
/// high and low frequency. Denoise covers all four, Denoise Intensity and
/// Denoise Color two each, Denoise HF and Denoise LF two each, and the
/// four remaining settings one each. The tool refuses two settings that
/// cover the same band, on any image. Each band takes the value of the
/// narrowest setting a person set for it: a setting of one band first,
/// then high or low frequency, then intensity or color, then Denoise. A
/// band no setting covers is not sent and keeps the tool's own value.
pub fn tool_settings_sent(
    provider: &str,
    parameters: &BTreeMap<String, ExternalParameterValue>,
    channels: usize,
) -> BTreeMap<String, ExternalParameterValue> {
    let mut sent: BTreeMap<_, _> = parameters
        .iter()
        .filter(|(name, _)| tool_setting_applies(provider, name, channels))
        .map(|(name, value)| (name.clone(), *value))
        .collect();
    if provider != "nxt" {
        return sent;
    }
    let band = |part: &str, frequency: &str| {
        [
            format!("denoise-{part}-{frequency}"),
            format!("denoise-{frequency}"),
            format!("denoise-{part}"),
            "denoise".to_string(),
        ]
        .iter()
        .find_map(|name| sent.get(name).copied())
    };
    let bands = [
        (
            "denoise-intensity-high-freq",
            band("intensity", "high-freq"),
        ),
        ("denoise-intensity-low-freq", band("intensity", "low-freq")),
        ("denoise-color-high-freq", band("color", "high-freq")),
        ("denoise-color-low-freq", band("color", "low-freq")),
    ];
    sent.retain(|name, _| name != "denoise" && !name.starts_with("denoise-"));
    let [high, low, ..] = bands;
    match (channels, high.1, low.1) {
        // One channel has the two bands of its brightness, which Denoise
        // HF and Denoise LF set, or Denoise when they are the same.
        (1, Some(high), Some(low)) if high == low => {
            sent.insert("denoise".to_string(), high);
        }
        (1, high, low) => {
            for (name, value) in [("denoise-high-freq", high), ("denoise-low-freq", low)] {
                if let Some(value) = value {
                    sent.insert(name.to_string(), value);
                }
            }
        }
        _ => {
            for (name, value) in bands {
                if let Some(value) = value {
                    sent.insert(name.to_string(), value);
                }
            }
        }
    }
    sent
}

#[cfg(test)]
mod setting_tests {
    use super::{tool_setting_applies, tool_settings_sent};
    use seiza_stacking::ExternalParameterValue::{Float, Int};
    use std::collections::BTreeMap;

    /// NoiseXTerminator refuses two settings that cover the same band, so
    /// each band is sent once, with the narrowest setting's value.
    #[test]
    fn noisexterminator_is_sent_each_band_once() {
        let sent = |set: &[(&str, f64)], channels| {
            let mut parameters: BTreeMap<_, _> = set
                .iter()
                .map(|(name, value)| (name.to_string(), Float(*value)))
                .collect();
            parameters.insert("iterations".to_string(), Int(3));
            let mut sent = tool_settings_sent("nxt", &parameters, channels);
            assert_eq!(sent.remove("iterations"), Some(Int(3)));
            sent.into_iter()
                .map(|(name, value)| match value {
                    Float(value) => (name, value),
                    other => panic!("{name}: {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let named = |set: &[(&str, f64)]| -> Vec<(String, f64)> {
            set.iter().map(|(n, v)| (n.to_string(), *v)).collect()
        };
        // One channel: Denoise alone, or its two frequencies. The
        // intensity and color settings are not read there.
        assert_eq!(sent(&[("denoise", 0.5)], 1), named(&[("denoise", 0.5)]));
        assert_eq!(
            sent(&[("denoise", 0.5), ("denoise-intensity", 0.2)], 1),
            named(&[("denoise", 0.5)])
        );
        assert_eq!(
            sent(&[("denoise", 0.5), ("denoise-high-freq", 0.3)], 1),
            named(&[("denoise-high-freq", 0.3), ("denoise-low-freq", 0.5)])
        );
        assert_eq!(
            sent(&[("denoise-low-freq", 0.4)], 1),
            named(&[("denoise-low-freq", 0.4)])
        );
        // Color: each band once, the narrowest setting first.
        assert_eq!(
            sent(&[("denoise", 0.5), ("denoise-intensity", 0.2)], 3),
            named(&[
                ("denoise-color-high-freq", 0.5),
                ("denoise-color-low-freq", 0.5),
                ("denoise-intensity-high-freq", 0.2),
                ("denoise-intensity-low-freq", 0.2),
            ])
        );
        assert_eq!(
            sent(
                &[
                    ("denoise-intensity", 0.2),
                    ("denoise-high-freq", 0.7),
                    ("denoise-color-high-freq", 0.1),
                ],
                3
            ),
            named(&[
                ("denoise-color-high-freq", 0.1),
                ("denoise-intensity-high-freq", 0.7),
                ("denoise-intensity-low-freq", 0.2),
            ])
        );
        assert!(sent(&[], 3).is_empty());
        // Another tool's settings are sent as they are.
        let other = BTreeMap::from([("denoise".to_string(), Float(0.5))]);
        assert_eq!(tool_settings_sent("bxt", &other, 3), other);
    }

    /// On one channel NoiseXTerminator gets its Denoise and the frequency
    /// split of it, not the intensity and color settings, which it reads
    /// there as Denoise again; on color it gets them all.
    #[test]
    fn noisexterminator_gets_no_intensity_or_color_settings_on_one_channel() {
        for name in [
            "denoise",
            "denoise-high-freq",
            "denoise-low-freq",
            "iterations",
        ] {
            assert!(tool_setting_applies("nxt", name, 1), "{name}");
        }
        for name in [
            "denoise-intensity",
            "denoise-color",
            "denoise-intensity-high-freq",
            "denoise-color-low-freq",
        ] {
            assert!(!tool_setting_applies("nxt", name, 1), "{name}");
            assert!(tool_setting_applies("nxt", name, 3), "{name}");
        }
        assert!(tool_setting_applies("bxt", "denoise-intensity", 1));
    }
}
