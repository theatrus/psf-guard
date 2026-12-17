//! How a stack preview integrates its frames: one server-wide choice, edited
//! on the Stacking settings page and recorded with every job and checkpoint.
//!
//! The defaults follow the Seiza stacking command line, which beat WBPP on
//! sharpness and signal-to-noise in Seiza's own comparison: local background
//! normalization, inverse-noise weights, a quadratic registration fit,
//! Lanczos-3 resampling, an automatically chosen reference, and the final
//! leave-one-out pass. [`StackMethod::classic`] is what PSF Guard did before
//! these options existed.

use serde::{Deserialize, Serialize};
use std::sync::{PoisonError, RwLock};

/// Tile edge for both local normalization modes, in reference pixels. The
/// Seiza command line's default.
pub const LOCAL_TILE_SIZE: usize = 256;

/// How frame backgrounds are matched to the reference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackNormalization {
    /// One gain per channel and a smoothed grid of background offsets, so
    /// frames whose sky gradients differ leave no seam at their edges.
    #[default]
    LocalBackground,
    /// One gain and one offset per channel for the whole frame.
    Global,
    /// A gain and an offset per tile. Removes seams too, but a tile of cloud
    /// or nebula can push a frame's gains far enough to reject it.
    Local,
}

/// How much each admitted frame counts toward the mean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackWeighting {
    /// Seiza's inverse-noise-variance weights: each frame's noise is
    /// measured after normalization, the reference weighs 1, and weights are
    /// clamped to 0.05..=20.
    #[default]
    Noise,
    /// Every admitted frame counts the same.
    Equal,
}

/// The transform registration fits from reference to frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackRegistration {
    /// A quadratic polynomial, which follows lens distortion across a
    /// meridian flip.
    #[default]
    Quadratic,
    /// A general linear map: shear and unequal scale as well.
    Affine,
    /// Shift, rotation and uniform scale only.
    Similarity,
}

/// How registration resamples each frame onto the reference grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackInterpolation {
    /// Lanczos-3, clamped against ringing: sharper stars, slower.
    #[default]
    Lanczos3,
    Bilinear,
}

/// Which frame sets the stack's grid and, under local background
/// normalization, the background every frame is matched to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackReference {
    /// Seiza's score from the frame's own stars and sky noise, preferring
    /// the flattest sky among frames close to the best.
    #[default]
    Auto,
    /// The frame with the best quality grade.
    BestGraded,
}

/// What follows the live pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackFinalPass {
    /// Read every admitted frame three more times and integrate them with
    /// leave-one-out rejection, so transients in the reference and the
    /// first few frames are rejected too.
    #[default]
    Reintegrate,
    /// Publish the live stack as it stands. Faster, but a satellite trail in
    /// one of the first frames can survive.
    Draft,
}

/// Degrees a frame must sit inside Seiza's rotation limit to count toward
/// an orientation group when the reference is chosen automatically. A plate
/// solve and registration measure rotation separately, so a frame just inside
/// the limit by one can be just outside it by the other.
pub const DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES: f64 = 1.0;

/// The largest margin the settings accept, half of Seiza's 10° limit.
pub const MAX_REFERENCE_ROTATION_MARGIN_DEGREES: f64 = 5.0;

/// The largest drizzle scale Seiza accepts.
pub const MAX_DRIZZLE_SCALE: u32 = seiza_stacking::MAX_DRIZZLE_SCALE;

/// A drizzle in the final pass: after rejection, each admitted frame's
/// calibrated pixels, shrunk to drops, are carried through its registration
/// onto a grid `scale` times finer than the reference, so nothing is
/// interpolated. It pays when frames are dithered by several pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default)]
pub struct StackDrizzle {
    /// Output pixels per reference pixel along each axis, 1 to
    /// [`MAX_DRIZZLE_SCALE`].
    pub scale: u32,
    /// Each drop's side in source pixels, above 0 and at most 1. `None`
    /// uses WBPP's: [`seiza_stacking::MONOCHROME_DROP_SHRINK`] for a
    /// monochrome frame, [`seiza_stacking::BAYER_DROP_SHRINK`] for a Bayer
    /// frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub drop_shrink: Option<f32>,
}

impl Default for StackDrizzle {
    /// Seiza's: the reference grid, with drops sized by frame type.
    fn default() -> Self {
        let options = seiza_stacking::DrizzleOptions::default();
        Self {
            scale: options.scale,
            drop_shrink: options.drop_shrink,
        }
    }
}

impl StackDrizzle {
    pub fn options(&self) -> seiza_stacking::DrizzleOptions {
        seiza_stacking::DrizzleOptions {
            scale: self.scale,
            drop_shrink: self.drop_shrink,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default)]
pub struct StackMethod {
    pub normalization: StackNormalization,
    pub weighting: StackWeighting,
    pub registration: StackRegistration,
    pub interpolation: StackInterpolation,
    /// Integrate a Bayer frame's photosites rather than its demosaiced
    /// pixels. Pays only when frames are dithered by several pixels.
    pub bayer_drizzle: bool,
    pub reference: StackReference,
    pub final_pass: StackFinalPass,
    /// With an automatic reference, how far inside Seiza's rotation limit a
    /// frame must sit to count toward the reference's orientation group.
    pub reference_rotation_margin_degrees: f64,
    /// A drizzle in the final pass; `None` publishes the integration.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub drizzle: Option<StackDrizzle>,
}

impl Default for StackMethod {
    fn default() -> Self {
        Self {
            normalization: StackNormalization::default(),
            weighting: StackWeighting::default(),
            registration: StackRegistration::default(),
            interpolation: StackInterpolation::default(),
            bayer_drizzle: false,
            reference: StackReference::default(),
            final_pass: StackFinalPass::default(),
            reference_rotation_margin_degrees: DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES,
            drizzle: None,
        }
    }
}

/// [`StackMethod::validate`] keeps the margin and the drop size finite, so
/// equality is total.
impl Eq for StackMethod {}

impl StackMethod {
    /// Refuse a margin the reference choice cannot use.
    pub fn validate(&self) -> Result<(), String> {
        let margin = self.reference_rotation_margin_degrees;
        if !margin.is_finite() || !(0.0..=MAX_REFERENCE_ROTATION_MARGIN_DEGREES).contains(&margin) {
            return Err(format!(
                "the reference rotation margin must be between 0° and {MAX_REFERENCE_ROTATION_MARGIN_DEGREES}°"
            ));
        }
        if let Some(drizzle) = self.drizzle {
            if !(1..=MAX_DRIZZLE_SCALE).contains(&drizzle.scale) {
                return Err(format!(
                    "the drizzle scale must be 1 to {MAX_DRIZZLE_SCALE}"
                ));
            }
            if let Some(shrink) = drizzle.drop_shrink
                && !(shrink.is_finite() && shrink > 0.0 && shrink <= 1.0)
            {
                return Err("the drizzle drop size must be above 0 and at most 1".into());
            }
        }
        Ok(())
    }

    /// What PSF Guard did before the method could be chosen. Records written
    /// before it existed read as this, apart from their weighting.
    pub fn classic() -> Self {
        Self {
            normalization: StackNormalization::Global,
            weighting: StackWeighting::Equal,
            registration: StackRegistration::Similarity,
            interpolation: StackInterpolation::Bilinear,
            bayer_drizzle: false,
            reference: StackReference::BestGraded,
            final_pass: StackFinalPass::Reintegrate,
            reference_rotation_margin_degrees: DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES,
            drizzle: None,
        }
    }

    /// Whether the live pass accumulates the same way under both methods,
    /// so a checkpoint from one can be extended by the other. Only the final
    /// pass runs after the accumulator is complete.
    pub fn same_accumulator(&self, other: &Self) -> bool {
        self.stack_relevant() == other.stack_relevant()
    }

    /// This method with the choices that cannot change the live pass set to
    /// their defaults: the final pass and its drizzle, and the rotation
    /// margin when the reference is not chosen automatically.
    fn stack_relevant(&self) -> Self {
        Self {
            final_pass: StackFinalPass::default(),
            drizzle: None,
            reference_rotation_margin_degrees: if self.reference == StackReference::Auto {
                self.reference_rotation_margin_degrees
            } else {
                DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES
            },
            ..*self
        }
    }

    /// The Seiza options for this method's live pass, around the caller's
    /// impulse filter, with the passes `gpu` allows on the GPU.
    pub fn stack_options(
        &self,
        cosmetic: Option<seiza_stacking::ImpulseFilterOptions>,
        gpu: super::StackGpu,
    ) -> seiza_stacking::StackOptions {
        let mut options = seiza_stacking::StackOptions {
            normalization: match self.normalization {
                StackNormalization::LocalBackground => {
                    seiza_stacking::NormalizationMode::LocalBackground {
                        tile_size: LOCAL_TILE_SIZE,
                    }
                }
                StackNormalization::Global => seiza_stacking::NormalizationMode::Global,
                StackNormalization::Local => seiza_stacking::NormalizationMode::Local {
                    tile_size: LOCAL_TILE_SIZE,
                },
            },
            cosmetic,
            weighting: self.weighting.frame_weighting(),
            interpolation: self.seiza_interpolation(),
            cfa_integration: if self.bayer_drizzle {
                seiza_stacking::CfaIntegration::BayerDrizzle
            } else {
                seiza_stacking::CfaIntegration::Demosaic
            },
            gpu: gpu.options(),
            ..seiza_stacking::StackOptions::default()
        };
        options.registration.model = match self.registration {
            StackRegistration::Quadratic => seiza_stacking::RegistrationModel::Quadratic,
            StackRegistration::Affine => seiza_stacking::RegistrationModel::Affine,
            StackRegistration::Similarity => seiza_stacking::RegistrationModel::Similarity,
        };
        options
    }

    pub fn seiza_interpolation(&self) -> seiza_stacking::Interpolation {
        match self.interpolation {
            StackInterpolation::Lanczos3 => seiza_stacking::Interpolation::Lanczos3,
            StackInterpolation::Bilinear => seiza_stacking::Interpolation::Bilinear,
        }
    }

    /// Stable bytes for job ids.
    ///
    /// The margin appears only when it can change the stack: with an
    /// automatic reference and a margin other than the default. The drizzle
    /// appears only when there is one. Every other method keeps the bytes it
    /// had before the margin and the drizzle existed, so its stacks still
    /// match.
    pub fn fingerprint(&self) -> String {
        #[derive(Serialize)]
        struct Fingerprint<'a> {
            normalization: &'a StackNormalization,
            weighting: &'a StackWeighting,
            registration: &'a StackRegistration,
            interpolation: &'a StackInterpolation,
            bayer_drizzle: bool,
            reference: &'a StackReference,
            final_pass: &'a StackFinalPass,
            #[serde(skip_serializing_if = "Option::is_none")]
            reference_rotation_margin_degrees: Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            drizzle: Option<StackDrizzle>,
        }
        let margin = self.reference_rotation_margin_degrees;
        serde_json::to_string(&Fingerprint {
            normalization: &self.normalization,
            weighting: &self.weighting,
            registration: &self.registration,
            interpolation: &self.interpolation,
            bayer_drizzle: self.bayer_drizzle,
            reference: &self.reference,
            final_pass: &self.final_pass,
            reference_rotation_margin_degrees: (self.reference == StackReference::Auto
                && margin != DEFAULT_REFERENCE_ROTATION_MARGIN_DEGREES)
                .then_some(margin),
            drizzle: self.drizzle,
        })
        .expect("a stacking method serializes")
    }
}

impl StackWeighting {
    pub fn is_equal(&self) -> bool {
        matches!(self, Self::Equal)
    }

    pub fn frame_weighting(self) -> seiza_stacking::FrameWeighting {
        match self {
            Self::Equal => seiza_stacking::FrameWeighting::Equal,
            Self::Noise => seiza_stacking::FrameWeighting::inverse_noise_variance(),
        }
    }
}

static CURRENT: RwLock<Option<StackMethod>> = RwLock::new(None);

/// Use `method` for every stack this process starts from now on.
pub fn configure(method: StackMethod) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(method);
}

/// The method new stacks use: the configured one, or the default.
pub fn current() -> StackMethod {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_pass_runs_on_the_gpu_as_the_setting_allows() {
        use super::super::StackGpu;
        assert_eq!(
            StackMethod::default()
                .stack_options(None, StackGpu::default())
                .gpu,
            seiza_stacking::GpuOptions::default()
        );
        let off = StackGpu {
            enabled: false,
            ..StackGpu::default()
        };
        assert_eq!(
            StackMethod::default().stack_options(None, off).gpu,
            seiza_stacking::GpuOptions::cpu()
        );
    }

    #[test]
    fn the_default_follows_the_seiza_command_line() {
        let options = StackMethod::default().stack_options(None, super::super::StackGpu::default());
        assert_eq!(
            options.normalization,
            seiza_stacking::NormalizationMode::LocalBackground { tile_size: 256 }
        );
        assert_eq!(
            options.weighting,
            seiza_stacking::FrameWeighting::inverse_noise_variance()
        );
        assert_eq!(
            options.registration.model,
            seiza_stacking::RegistrationModel::Quadratic
        );
        assert_eq!(
            options.interpolation,
            seiza_stacking::Interpolation::Lanczos3
        );
        assert_eq!(
            options.cfa_integration,
            seiza_stacking::CfaIntegration::Demosaic
        );
        assert_eq!(StackMethod::default().reference, StackReference::Auto);
        assert_eq!(
            StackMethod::default().final_pass,
            StackFinalPass::Reintegrate
        );
    }

    #[test]
    fn the_rotation_margin_changes_job_ids_only_when_it_can_change_the_stack() {
        // The bytes every stack before the margin was recorded with.
        assert_eq!(
            StackMethod::default().fingerprint(),
            r#"{"normalization":"local_background","weighting":"noise","registration":"quadratic","interpolation":"lanczos3","bayer_drizzle":false,"reference":"auto","final_pass":"reintegrate"}"#
        );
        let wider = StackMethod {
            reference_rotation_margin_degrees: 2.5,
            ..StackMethod::default()
        };
        assert!(wider
            .fingerprint()
            .ends_with(r#""reference_rotation_margin_degrees":2.5}"#));
        assert!(!wider.same_accumulator(&StackMethod::default()));

        // A best-graded reference ignores the margin.
        let classic = StackMethod::classic();
        let classic_wider = StackMethod {
            reference_rotation_margin_degrees: 2.5,
            ..classic
        };
        assert_eq!(classic_wider.fingerprint(), classic.fingerprint());
        assert!(classic_wider.same_accumulator(&classic));

        // A method saved before the margin existed reads with the default.
        let saved: StackMethod = serde_json::from_str(r#"{"reference":"auto"}"#).unwrap();
        assert_eq!(saved, StackMethod::default());
    }

    #[test]
    fn a_drizzle_changes_job_ids_but_keeps_the_live_pass() {
        let drizzled = StackMethod {
            drizzle: Some(StackDrizzle {
                scale: 2,
                drop_shrink: Some(0.7),
            }),
            ..StackMethod::default()
        };
        assert!(drizzled
            .fingerprint()
            .ends_with(r#""drizzle":{"scale":2,"drop_shrink":0.7}}"#));
        assert!(drizzled.same_accumulator(&StackMethod::default()));
        // A method saved before the drizzle existed has none.
        let saved: StackMethod = serde_json::from_str(r#"{"final_pass":"draft"}"#).unwrap();
        assert_eq!(saved.drizzle, None);
        assert!(serde_json::to_value(StackMethod::default())
            .unwrap()
            .get("drizzle")
            .is_none());

        let with = |scale, drop_shrink| StackMethod {
            drizzle: Some(StackDrizzle { scale, drop_shrink }),
            ..StackMethod::default()
        };
        assert!(with(1, None).validate().is_ok());
        assert!(with(MAX_DRIZZLE_SCALE, Some(1.0)).validate().is_ok());
        assert!(with(0, None).validate().is_err());
        assert!(with(MAX_DRIZZLE_SCALE + 1, None).validate().is_err());
        assert!(with(2, Some(0.0)).validate().is_err());
        assert!(with(2, Some(1.1)).validate().is_err());
        assert!(with(2, Some(f32::NAN)).validate().is_err());
    }

    #[test]
    fn a_margin_outside_the_limit_is_refused() {
        let with = |margin| StackMethod {
            reference_rotation_margin_degrees: margin,
            ..StackMethod::default()
        };
        assert!(with(0.0).validate().is_ok());
        assert!(with(MAX_REFERENCE_ROTATION_MARGIN_DEGREES)
            .validate()
            .is_ok());
        assert!(with(-0.1).validate().is_err());
        assert!(with(5.1).validate().is_err());
        assert!(with(f64::NAN).validate().is_err());
    }

    #[test]
    fn classic_is_the_library_default_psf_guard_used_before() {
        let options = StackMethod::classic().stack_options(None, super::super::StackGpu::default());
        let library = seiza_stacking::StackOptions {
            normalization: seiza_stacking::NormalizationMode::Global,
            ..seiza_stacking::StackOptions::default()
        };
        assert_eq!(options.normalization, library.normalization);
        assert_eq!(options.weighting, library.weighting);
        // Seiza 0.51 made the quadratic warp the library default. Classic
        // keeps the similarity it had, so stacks recorded before the method
        // could be chosen are still read the way they were built.
        assert_eq!(
            options.registration.model,
            seiza_stacking::RegistrationModel::Similarity
        );
        assert_eq!(options.interpolation, library.interpolation);
        assert_eq!(options.cfa_integration, library.cfa_integration);
    }

    #[test]
    fn a_partial_record_fills_from_the_default_and_names_are_snake_case() {
        let method: StackMethod =
            serde_json::from_str(r#"{"final_pass":"draft","normalization":"global"}"#).unwrap();
        assert_eq!(method.final_pass, StackFinalPass::Draft);
        assert_eq!(method.normalization, StackNormalization::Global);
        assert_eq!(method.registration, StackRegistration::Quadratic);
        let json = serde_json::to_value(StackMethod::default()).unwrap();
        assert_eq!(json["normalization"], "local_background");
        assert_eq!(json["reference"], "auto");
        assert_eq!(json["interpolation"], "lanczos3");
    }

    #[test]
    fn only_the_final_pass_leaves_the_accumulator_alone() {
        let full = StackMethod::default();
        let draft = StackMethod {
            final_pass: StackFinalPass::Draft,
            ..full
        };
        assert!(full.same_accumulator(&draft));
        assert_ne!(full.fingerprint(), draft.fingerprint());
        let equal = StackMethod {
            weighting: StackWeighting::Equal,
            ..full
        };
        assert!(!full.same_accumulator(&equal));
    }
}
