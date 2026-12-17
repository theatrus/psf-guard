//! Deconvolution of one channel with Seiza, and the cache its results are
//! kept in: the step PSF Guard's channel cards and color previews, and PSF
//! Studio's inputs, run before the processing tools.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use seiza_deconvolution::{
    deconvolve_masked, ChannelDiagnostics, DeconvolutionConfig, ALGORITHM_VERSION,
};
use seiza_fits::{HeaderValue, WriteHeaderCard};
use seiza_stacking::{write_processed_image_fits_f32, FitsFrame, LinearImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The version of the cache's layout and of what an identity hashes.
pub const DECONVOLUTION_CACHE_VERSION: u32 = 1;

/// What a deconvolution did: its settings, and Seiza's diagnostics for
/// each channel.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackDeconvolutionResult {
    #[cfg_attr(
        feature = "ts",
        ts(type = "import('../../api/types/common').StackDeconvolutionConfig")
    )]
    pub config: DeconvolutionConfig,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "Array<import('../../api/types/stackPreviews').StackDeconvolutionChannelDiagnostics>"
        )
    )]
    pub channels: Vec<ChannelDiagnostics>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct CachedDeconvolution {
    schema_version: u32,
    deconvolution_id: String,
    algorithm_version: u32,
    config: DeconvolutionConfig,
    channels: Vec<ChannelDiagnostics>,
}

/// The identity a deconvolution's result is kept under: the image it runs
/// on (`database_id`, `source_key`, `source_revision`) and its settings.
pub fn deconvolution_cache_id(
    database_id: &str,
    source_key: &str,
    source_revision: &str,
    config: &DeconvolutionConfig,
) -> Result<String, String> {
    let encoded = super::steps::identity_json(config)
        .map_err(|error| format!("Failed to encode deconvolution request: {error}"))?;
    let mut hasher = Sha256::new();
    hasher.update(database_id.as_bytes());
    hasher.update(source_key.as_bytes());
    hasher.update(source_revision.as_bytes());
    hasher.update(DECONVOLUTION_CACHE_VERSION.to_le_bytes());
    hasher.update(ALGORITHM_VERSION.to_le_bytes());
    hasher.update(encoded);
    let mut id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(id)
}

/// The folder that keeps one deconvolution, under the cache at
/// `stack_root`.
pub fn deconvolution_dir(stack_root: &Path, deconvolution_id: &str) -> PathBuf {
    super::cache_folder(stack_root, super::DECONVOLUTION_FOLDER).join(deconvolution_id)
}

/// The record of what a kept deconvolution did.
pub fn deconvolution_manifest_path(stack_root: &Path, deconvolution_id: &str) -> PathBuf {
    deconvolution_dir(stack_root, deconvolution_id).join("manifest.json")
}

/// The restored image of a kept deconvolution.
pub fn deconvolution_fits_path(stack_root: &Path, deconvolution_id: &str) -> PathBuf {
    deconvolution_dir(stack_root, deconvolution_id).join("deconvolved.fits")
}

/// Mark a cached result folder as just used. Best effort: a folder that
/// cannot be opened (Windows opens no folders this way) keeps its old time.
fn touch_dir(path: &Path) {
    if let Ok(folder) = std::fs::File::open(path) {
        let _ = folder.set_modified(std::time::SystemTime::now());
    }
}

/// A stack's deconvolution from the cache a channel card and a color build
/// share, when it is there: the restored image and what deconvolution did.
/// Marks the entry as used now: PSF Guard's janitor keeps a deconvolution a
/// week past its last use, and the result that will name it may not be
/// written yet.
pub fn cached_deconvolution(
    stack_root: &Path,
    deconvolution_id: &str,
    request: DeconvolutionConfig,
) -> Result<Option<(FitsFrame, StackDeconvolutionResult)>, String> {
    touch_dir(&deconvolution_dir(stack_root, deconvolution_id));
    let fits = deconvolution_fits_path(stack_root, deconvolution_id);
    let Some(result) =
        deconvolution_result(stack_root, deconvolution_id, request).filter(|_| fits.is_file())
    else {
        return Ok(None);
    };
    let frame = crate::image_io::open_linear_frame(&fits).map_err(|error| error.to_string())?;
    Ok(Some((frame, result)))
}

/// What a cached deconvolution did, read from its manifest alone. The
/// restored FITS may be gone.
pub fn deconvolution_result(
    stack_root: &Path,
    deconvolution_id: &str,
    request: DeconvolutionConfig,
) -> Option<StackDeconvolutionResult> {
    std::fs::read(deconvolution_manifest_path(stack_root, deconvolution_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CachedDeconvolution>(&bytes).ok())
        .filter(|cached| {
            cached.schema_version == DECONVOLUTION_CACHE_VERSION
                && cached.algorithm_version == ALGORITHM_VERSION
                && cached.deconvolution_id == deconvolution_id
                && cached.config == request
        })
        .map(|cached| StackDeconvolutionResult {
            config: cached.config,
            channels: cached.channels,
        })
}

/// Whether a stack's deconvolution is in the shared cache, without reading
/// its pixels.
pub fn deconvolution_cached(
    stack_root: &Path,
    deconvolution_id: &str,
    request: DeconvolutionConfig,
) -> bool {
    deconvolution_fits_path(stack_root, deconvolution_id).is_file()
        && deconvolution_result(stack_root, deconvolution_id, request).is_some()
}

/// File a stack's deconvolution in the cache a channel card and a color
/// build share, so the next one that asks for it reads it.
pub fn store_deconvolution(
    stack_root: &Path,
    deconvolution_id: &str,
    restored: &LinearImage,
    source_headers: &[(String, HeaderValue)],
    result: &StackDeconvolutionResult,
) -> Result<(), String> {
    let fits = deconvolution_fits_path(stack_root, deconvolution_id);
    let parent = fits
        .parent()
        .ok_or_else(|| "Processed stack FITS path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = fits.with_extension(format!("{}.tmp.fits", super::temporary_tag()));
    write_processed_image_fits_f32(
        &temporary,
        restored,
        source_headers,
        &deconvolution_cards(result.config),
    )
    .map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, &fits).map_err(|error| error.to_string())?;
    super::write_json_atomic(
        &deconvolution_manifest_path(stack_root, deconvolution_id),
        &CachedDeconvolution {
            schema_version: DECONVOLUTION_CACHE_VERSION,
            deconvolution_id: deconvolution_id.into(),
            algorithm_version: ALGORITHM_VERSION,
            config: result.config,
            channels: result.channels.clone(),
        },
    )
}

/// Deconvolves `image` with Seiza, leaving its uncovered pixels uncovered.
pub fn apply_deconvolution(
    image: &LinearImage,
    request: DeconvolutionConfig,
) -> Result<(LinearImage, StackDeconvolutionResult), String> {
    let result = deconvolve_masked(
        &image.data,
        image.width,
        image.height,
        image.channels,
        &request,
    )
    .map_err(|error| error.to_string())?;
    let diagnostics = result.channels;
    let restored = LinearImage::new(image.width, image.height, image.channels, result.data)
        .map_err(|error| error.to_string())?;
    Ok((
        restored,
        StackDeconvolutionResult {
            config: request,
            channels: diagnostics,
        },
    ))
}

fn deconvolution_cards(request: DeconvolutionConfig) -> Vec<WriteHeaderCard> {
    vec![
        WriteHeaderCard::new("SEIZADC", HeaderValue::String("RL-GAUSS".into()))
            .with_comment("Seiza deconvolution method"),
        WriteHeaderCard::new("SEIZATRF", HeaderValue::String("LINEAR".into()))
            .with_comment("linear sample transfer"),
        WriteHeaderCard::new(
            "DCFWHM",
            HeaderValue::Float(f64::from(request.psf_fwhm_pixels)),
        )
        .with_comment("Gaussian PSF FWHM in pixels"),
        WriteHeaderCard::new(
            "DCITER",
            HeaderValue::Integer(i64::try_from(request.iterations).unwrap_or(i64::MAX)),
        )
        .with_comment("Richardson-Lucy iterations"),
        WriteHeaderCard::new("DCAMT", HeaderValue::Float(f64::from(request.amount)))
            .with_comment("restored estimate blend"),
        WriteHeaderCard::new(
            "DCNOISE",
            HeaderValue::Float(f64::from(request.noise_fraction)),
        )
        .with_comment("channel-relative damping floor"),
        WriteHeaderCard::new(
            "DCMAXCOR",
            HeaderValue::Float(f64::from(request.max_correction)),
        )
        .with_comment("per-iteration correction limit"),
    ]
}

/// One channel's deconvolution, with the identity its result is kept
/// under: the channel's stack and the settings.
pub struct ChannelDeconvolution {
    pub config: DeconvolutionConfig,
    pub id: String,
}

impl ChannelDeconvolution {
    /// The deconvolution of the stack `source` at `revision`, kept under
    /// `scope`, as a tool chain is keyed.
    pub fn resolve(
        config: DeconvolutionConfig,
        scope: &str,
        source: &str,
        revision: &str,
    ) -> Result<Self, String> {
        let id = deconvolution_cache_id(scope, source, revision, &config)?;
        Ok(Self { config, id })
    }

    /// Deconvolves `frame`, or reads the result kept under `cache` from an
    /// earlier run with the same stack and settings. Returns the result and
    /// whether it was read rather than computed.
    pub fn apply(&self, cache: &Path, frame: &FitsFrame) -> Result<(LinearImage, bool), String> {
        if let Some((kept, _)) = cached_deconvolution(cache, &self.id, self.config)? {
            return Ok((kept.image, true));
        }
        let (restored, result) = apply_deconvolution(&frame.image, self.config)?;
        store_deconvolution(cache, &self.id, &restored, &frame.headers, &result)?;
        Ok((restored, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deconvolution_s_identity_follows_its_settings_and_its_stack() {
        let config = DeconvolutionConfig::conservative(3.1);
        let first = deconvolution_cache_id("db", "mono:job:0", "revision", &config).unwrap();
        assert_eq!(
            first,
            deconvolution_cache_id("db", "mono:job:0", "revision", &config).unwrap()
        );
        let changed = DeconvolutionConfig {
            amount: 0.5,
            ..config
        };
        assert_ne!(
            first,
            deconvolution_cache_id("db", "mono:job:0", "revision", &changed).unwrap()
        );
        assert_ne!(
            first,
            deconvolution_cache_id("db", "mono:job:0", "later", &config).unwrap()
        );
    }

    #[test]
    fn a_kept_deconvolution_is_read_and_not_run_again() {
        let folder = tempfile::tempdir().unwrap();
        let size = 31;
        let mut pixels = vec![0.1_f32; size * size];
        pixels[size / 2 * size + size / 2] = 5.0;
        let stack = folder.path().join("stack.fits");
        seiza_fits::write_f32_image(
            &stack,
            size,
            size,
            seiza_fits::F32ImageData::Mono(&pixels),
            &[],
        )
        .unwrap();
        let frame = crate::image_io::open_linear_frame(&stack).unwrap();
        let step = ChannelDeconvolution::resolve(
            DeconvolutionConfig::conservative(3.1),
            "studio",
            "mono:job:0",
            "r1",
        )
        .unwrap();
        let (first, read) = step.apply(folder.path(), &frame).unwrap();
        assert!(!read);
        assert!(deconvolution_cached(folder.path(), &step.id, step.config));
        let (second, read) = step.apply(folder.path(), &frame).unwrap();
        assert!(read);
        assert_eq!(first.data.len(), second.data.len());
        for (a, b) in first.data.iter().zip(&second.data) {
            assert!((a - b).abs() < 1e-6);
        }
    }
}
