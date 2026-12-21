//! Color calibration of red, green and blue against Gaia, and the plate
//! solve it rests on.
//!
//! Seiza does the work: `seiza_compose::calibrate_color_image` fits the
//! colors of the stars it measures against their Gaia BP-RP colors, and
//! `seiza::image_solve::solve_image` solves a stack file. This module is
//! what PSF Guard and PSF Studio share around them:
//!
//! - the settings of a calibration and what it reports;
//! - [`calibrate_channels`], which calibrates three registered channels in
//!   place, and [`measure_color_gains`], which gives the gains alone for a
//!   caller that holds several states of each channel;
//! - the plate solve a picture's sources folder keeps for its first stack
//!   ([`write_solve`], [`read_solve`]), and [`solve_stack_file`], which
//!   makes one for a stack a person has as a file;
//! - [`calibrate_colors`], the Color calibration step of a picture being
//!   prepared, in the shape [`crate::prepare::Prepare::calibrate`] takes;
//! - where the catalogs are ([`GaiaSource`], [`catalog_files`]).
//!
//! The catalogs are files on this computer. Neither function downloads
//! anything.

use crate::channels::RegisteredChannels;
use crate::color::{interleave, StackColorRole};
pub use crate::gaia_photometry::{GaiaFiles, GaiaPhotometry, GaiaRelease, GAIA_PHOTOMETRY_FILE};
use crate::prepare::{write_atomically, Calibration, IntoSpace, LineCalibration, SOURCES_FILE};
use crate::studio::{flow_operations, Document, StageKind, StepKind};
use seiza_compose::space::WorkingSpace;
use seiza_compose::{ColorCalibrationOptions, SOLAR_BP_RP};
use seiza_stacking::{AffineTransform, LinearImage, ReferenceRegion};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a color request asks of calibration. RGB and LRGB requests without
/// this get the defaults: calibrated, sky neutral, white like the Sun.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackColorCalibration {
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// Offset each channel so the sky is the same gray in all three.
    #[serde(default = "enabled")]
    pub neutralize_background: bool,
    #[serde(default)]
    pub white_reference: StackColorWhiteReference,
    /// The LRGB filters the channels were taken through. With a set chosen,
    /// the calibration predicts each star's colors through the filters and
    /// the sensor; with none, it fits the stars' colors with no curves.
    #[serde(default, skip_serializing_if = "CalibrationFilters::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub filters: CalibrationFilters,
    /// The narrowband filters H-alpha, OIII and SII were taken through,
    /// which may be another maker's than the LRGB filters. Chosen, the
    /// lines are calibrated through them ([`Self::calibrates_lines`]);
    /// `none`, they are not. Unset, [`Self::narrowband`] decides, through
    /// the narrowband filters of the LRGB filters' maker, as before the two
    /// were chosen apart ([`Self::line_filters`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub narrowband_filters: Option<NarrowbandFilters>,
    /// The camera's sensor, for the filters' calibration.
    #[serde(default, skip_serializing_if = "CalibrationSensor::is_default")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub sensor: CalibrationSensor,
    /// Calibrate H-alpha, OIII and SII too, so that lines of equal flux
    /// come out equal: the setting from before narrowband filters were
    /// chosen apart, read when [`Self::narrowband_filters`] is unset. Off by
    /// default: narrowband palettes are false color, and a field needs many
    /// bright stars to measure them through 3 nm filters.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub narrowband: bool,
}

const fn enabled() -> bool {
    true
}

impl Default for StackColorCalibration {
    fn default() -> Self {
        Self {
            enabled: true,
            neutralize_background: true,
            white_reference: StackColorWhiteReference::Solar,
            filters: CalibrationFilters::None,
            narrowband_filters: None,
            sensor: CalibrationSensor::Auto,
            narrowband: false,
        }
    }
}

/// The narrowband filters a calibration predicts the lines through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum NarrowbandFilters {
    /// The lines are not calibrated.
    #[serde(rename = "none")]
    NotCalibrated,
    /// Chroma's 3 nm filters: 27001 H-alpha, 27006 OIII and 27009 SII.
    #[serde(rename = "chroma_3nm")]
    Chroma3Nm,
    /// Chroma's 5 nm filters: 27002 H-alpha, 27007 OIII and 27010 SII.
    #[serde(rename = "chroma_5nm")]
    Chroma5Nm,
    /// Chroma's 8 nm filters: 27003 H-alpha, 27008 OIII and 27011 SII.
    #[serde(rename = "chroma_8nm")]
    Chroma8Nm,
    /// Antlia's 3 nm Pro filters.
    #[serde(rename = "antlia_3nm_pro")]
    Antlia3NmPro,
    /// Antlia's 4.5 nm Edge filters.
    #[serde(rename = "antlia_4_5nm_edge")]
    Antlia4_5NmEdge,
    /// Astronomik's MaxFR 6 nm filters.
    #[serde(rename = "astronomik_maxfr_6nm")]
    AstronomikMaxFr6Nm,
    /// Astronomik's MaxFR 12 nm filters.
    #[serde(rename = "astronomik_maxfr_12nm")]
    AstronomikMaxFr12Nm,
    /// Baader's Ultra-Narrowband filters: 3.5 nm H-alpha and SII, 4 nm
    /// OIII.
    #[serde(rename = "baader_ultra_3_5nm")]
    BaaderUltra3_5Nm,
    /// Baader's CMOS-optimized 6.5 nm filters.
    #[serde(rename = "baader_cmos_6_5nm")]
    BaaderCmos6_5Nm,
}

impl NarrowbandFilters {
    /// The name of Seiza's curve for `role`'s filter, when the set has one.
    fn curve(self, role: StackColorRole) -> Option<&'static str> {
        use StackColorRole::{Ha, Oiii, Sii};
        Some(match (self, role) {
            (Self::Chroma3Nm, Ha) => "chroma-27001-ha-3nm",
            (Self::Chroma3Nm, Oiii) => "chroma-27006-oiii-3nm",
            (Self::Chroma3Nm, Sii) => "chroma-27009-sii-3nm",
            (Self::Chroma5Nm, Ha) => "chroma-27002-ha-5nm",
            (Self::Chroma5Nm, Oiii) => "chroma-27007-oiii-5nm",
            (Self::Chroma5Nm, Sii) => "chroma-27010-sii-5nm",
            (Self::Chroma8Nm, Ha) => "chroma-27003-ha-8nm",
            (Self::Chroma8Nm, Oiii) => "chroma-27008-oiii-8nm",
            (Self::Chroma8Nm, Sii) => "chroma-27011-sii-8nm",
            (Self::Antlia4_5NmEdge, Ha) => "antlia-4.5nm-edge-ha",
            (Self::Antlia4_5NmEdge, Oiii) => "antlia-4.5nm-edge-oiii",
            (Self::Antlia4_5NmEdge, Sii) => "antlia-4.5nm-edge-sii",
            (Self::AstronomikMaxFr12Nm, Ha) => "astronomik-maxfr-12nm-ha",
            (Self::AstronomikMaxFr12Nm, Oiii) => "astronomik-maxfr-12nm-oiii",
            (Self::AstronomikMaxFr12Nm, Sii) => "astronomik-maxfr-12nm-sii",
            (Self::BaaderCmos6_5Nm, Ha) => "baader-cmos-6.5nm-ha",
            (Self::BaaderCmos6_5Nm, Oiii) => "baader-cmos-6.5nm-oiii",
            (Self::BaaderCmos6_5Nm, Sii) => "baader-cmos-6.5nm-sii",
            (Self::Antlia3NmPro, Ha) => "antlia-3nm-pro-ha",
            (Self::Antlia3NmPro, Oiii) => "antlia-3nm-pro-oiii",
            (Self::Antlia3NmPro, Sii) => "antlia-3nm-pro-sii",
            (Self::AstronomikMaxFr6Nm, Ha) => "astronomik-maxfr-6nm-ha",
            (Self::AstronomikMaxFr6Nm, Oiii) => "astronomik-maxfr-6nm-oiii",
            (Self::AstronomikMaxFr6Nm, Sii) => "astronomik-maxfr-6nm-sii",
            (Self::BaaderUltra3_5Nm, Ha) => "baader-ultra-3.5nm-ha",
            (Self::BaaderUltra3_5Nm, Oiii) => "baader-ultra-3.5nm-oiii",
            (Self::BaaderUltra3_5Nm, Sii) => "baader-ultra-3.5nm-sii",
            _ => return None,
        })
    }
}

/// The filters a calibration predicts star colors through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CalibrationFilters {
    /// No curves: the stars' colors are fitted against Gaia BP-RP.
    #[default]
    None,
    /// Chroma's LRGB filters: 27041 red, 27042 green, 27043 blue.
    Chroma,
    /// Antlia's LRGB-V Pro filters.
    Antlia,
    /// Astronomik's Deep-Sky RGB filters.
    Astronomik,
    /// Baader's CMOS-optimized LRGB filters.
    Baader,
    /// Chroma's Sloan filters as color: i' as red, r' as green and g' as
    /// blue.
    ChromaSloan,
}

impl CalibrationFilters {
    fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// The name of Seiza's curve for `role`'s filter, when the set has one:
    /// luminance, red, green and blue only.
    fn curve(self, role: StackColorRole) -> Option<&'static str> {
        use StackColorRole::{Blue, Green, Luminance, Red};
        Some(match (self, role) {
            (Self::None, _) => return None,
            (Self::Chroma, Red) => "chroma-27041-red",
            (Self::Chroma, Green) => "chroma-27042-green",
            (Self::Chroma, Blue) => "chroma-27043-blue",
            (Self::Antlia, Luminance) => "antlia-lrgb-v-pro-lum",
            (Self::Antlia, Red) => "antlia-lrgb-v-pro-red",
            (Self::Antlia, Green) => "antlia-lrgb-v-pro-green",
            (Self::Antlia, Blue) => "antlia-lrgb-v-pro-blue",
            (Self::Astronomik, Red) => "astronomik-deep-sky-red",
            (Self::Astronomik, Green) => "astronomik-deep-sky-green",
            (Self::Astronomik, Blue) => "astronomik-deep-sky-blue",
            (Self::Baader, Red) => "baader-lrgb-cmos-red",
            (Self::Baader, Green) => "baader-lrgb-cmos-green",
            (Self::Baader, Blue) => "baader-lrgb-cmos-blue",
            (Self::ChromaSloan, Red) => "chroma-27058-sloan-i",
            (Self::ChromaSloan, Green) => "chroma-27057-sloan-r",
            (Self::ChromaSloan, Blue) => "chroma-27056-sloan-g",
            _ => return None,
        })
    }
}

/// The sensor a calibration predicts star colors through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CalibrationSensor {
    /// The sensor of the camera the reference frame names, when PSF Guard
    /// knows the camera: [`sensor_of_camera`].
    #[default]
    Auto,
    /// Sony IMX571, the APS-C sensor of the ASI2600MM and QHY268M.
    SonyImx571,
    /// Sony IMX455, the full-frame sensor of the ASI6200MM and QHY600M.
    SonyImx455,
    /// Sony IMX585, the sensor of the ASI585MM and Player One Uranus-M.
    SonyImx585,
    /// Sony IMX533, the square sensor of the ASI533MM. Its pixels are the
    /// IMX571's, so it takes the IMX571 curve.
    SonyImx533,
    /// The color IMX571 of the ASI2600MC and QHY268C.
    SonyImx571Color,
    /// The color IMX455 of the ASI6200MC and QHY600C.
    SonyImx455Color,
    /// The color IMX585 of the ASI585MC and Player One Uranus-C.
    SonyImx585Color,
    /// The color IMX533 of the ASI533MC and Player One Saturn-C.
    SonyImx533Color,
    /// The color IMX294 of the ASI294MC and Player One Artemis-C.
    SonyImx294Color,
}

impl CalibrationSensor {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Seiza's curve for a monochrome sensor; `None` for a color sensor
    /// and for an [`Self::Auto`] not resolved to a camera's sensor.
    fn curve(self) -> Option<&'static str> {
        match self {
            Self::SonyImx571 | Self::SonyImx533 => Some("sony-imx571"),
            Self::SonyImx455 => Some("sony-imx455"),
            Self::SonyImx585 => Some("sony-imx585"),
            _ => None,
        }
    }

    /// The model of a color sensor, as Seiza's curves name it.
    fn color_model(self) -> Option<&'static str> {
        match self {
            Self::SonyImx571Color => Some("imx571c"),
            Self::SonyImx455Color => Some("imx455c"),
            Self::SonyImx585Color => Some("imx585c"),
            Self::SonyImx533Color => Some("imx533c"),
            Self::SonyImx294Color => Some("imx294c"),
            _ => None,
        }
    }

    /// Whether the sensor has a Bayer filter of its own.
    pub fn is_color(self) -> bool {
        self.color_model().is_some()
    }

    /// The passband of a color sensor's `role` pixels: their response
    /// behind a UV/IR-cut filter, which a one-shot-color camera images
    /// through.
    fn color_passband(self, role: StackColorRole) -> Option<seiza_compose::spectral::Passband> {
        use seiza_compose::spectral::{Curve, Passband};
        let channel = match role {
            StackColorRole::Red => "red",
            StackColorRole::Green => "green",
            StackColorRole::Blue => "blue",
            _ => return None,
        };
        Some(Passband {
            filter: Curve::named("uv-ir-cut")?,
            sensor: Curve::named(&format!("sony-{}-{channel}", self.color_model()?))?,
            line_nm: None,
        })
    }
}

/// Cameras by the name their FITS files give the camera (`INSTRUME`), and
/// their sensors. A name matches when it holds the model, ignoring case,
/// spaces, hyphens and underscores. Color models come first, so that a
/// color camera named after its mono model, as "Apx26 Color", is not taken
/// for the mono one.
const CAMERA_SENSORS: [(&str, CalibrationSensor); 40] = [
    ("ASI2600MC", CalibrationSensor::SonyImx571Color),
    ("QHY268C", CalibrationSensor::SonyImx571Color),
    ("POSEIDONC", CalibrationSensor::SonyImx571Color),
    ("ATR2600C", CalibrationSensor::SonyImx571Color),
    ("ATR3CMOS26000KPA", CalibrationSensor::SonyImx571Color),
    ("ASI6200MC", CalibrationSensor::SonyImx455Color),
    ("QHY600C", CalibrationSensor::SonyImx455Color),
    ("ZEUS455C", CalibrationSensor::SonyImx455Color),
    ("ZEUSC", CalibrationSensor::SonyImx455Color),
    ("ASI585MC", CalibrationSensor::SonyImx585Color),
    ("QHY585C", CalibrationSensor::SonyImx585Color),
    ("URANUSC", CalibrationSensor::SonyImx585Color),
    ("ATR585C", CalibrationSensor::SonyImx585Color),
    ("ASI533MC", CalibrationSensor::SonyImx533Color),
    ("QHY533C", CalibrationSensor::SonyImx533Color),
    ("SATURNC", CalibrationSensor::SonyImx533Color),
    ("ASI294MC", CalibrationSensor::SonyImx294Color),
    ("QHY294C", CalibrationSensor::SonyImx294Color),
    ("ARTEMISC", CalibrationSensor::SonyImx294Color),
    ("ASI2600MM", CalibrationSensor::SonyImx571),
    ("QHY268M", CalibrationSensor::SonyImx571),
    ("POSEIDONM", CalibrationSensor::SonyImx571),
    ("APX26", CalibrationSensor::SonyImx571),
    ("ATR2600M", CalibrationSensor::SonyImx571),
    ("ATR3CMOS26000KMA", CalibrationSensor::SonyImx571),
    ("HYPERCAM26M", CalibrationSensor::SonyImx571),
    ("ASI6200MM", CalibrationSensor::SonyImx455),
    ("QHY600M", CalibrationSensor::SonyImx455),
    ("QHY600PHM", CalibrationSensor::SonyImx455),
    ("ZEUSM", CalibrationSensor::SonyImx455),
    ("ZEUS455M", CalibrationSensor::SonyImx455),
    ("APX60", CalibrationSensor::SonyImx455),
    ("ATR6200M", CalibrationSensor::SonyImx455),
    ("ATR3CMOS61000KMA", CalibrationSensor::SonyImx455),
    ("ASI585MM", CalibrationSensor::SonyImx585),
    ("QHY585M", CalibrationSensor::SonyImx585),
    ("URANUSM", CalibrationSensor::SonyImx585),
    ("ATR585M", CalibrationSensor::SonyImx585),
    ("ASI533MM", CalibrationSensor::SonyImx533),
    ("SATURNM", CalibrationSensor::SonyImx533),
];

/// The sensor of a camera, by the name its FITS files give it, such as
/// `ZWO ASI2600MM Pro`. `None` for a camera PSF Guard does not know, and
/// for a color camera named only after its mono model, as "Apx26 Color".
pub fn sensor_of_camera(camera: &str) -> Option<CalibrationSensor> {
    let squeezed: String = camera
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .flat_map(char::to_uppercase)
        .collect();
    let sensor = CAMERA_SENSORS
        .iter()
        .find(|(model, _)| squeezed.contains(model))
        .map(|(_, sensor)| *sensor)?;
    let says_color = squeezed.contains("COLOR") || squeezed.contains("COLOUR");
    (sensor.is_color() || !says_color).then_some(sensor)
}

/// The wavelength in nanometres of the emission line a narrowband role's
/// filter is for.
fn line_nm(role: StackColorRole) -> Option<f64> {
    match role {
        StackColorRole::Ha => Some(656.28),
        StackColorRole::Oiii => Some(500.7),
        StackColorRole::Sii => Some(671.6),
        _ => None,
    }
}

/// The narrowband roles a calibration measures, in the order Seiza takes
/// them, with H-alpha in the middle as the reference whose gain is 1. A
/// picture without SII measures OIII twice.
pub fn narrowband_roles(has: impl Fn(StackColorRole) -> bool) -> Option<[StackColorRole; 3]> {
    use StackColorRole::{Ha, Oiii, Sii};
    match (has(Sii), has(Ha), has(Oiii)) {
        (true, true, true) => Some([Sii, Ha, Oiii]),
        (false, true, true) => Some([Oiii, Ha, Oiii]),
        (true, true, false) => Some([Sii, Ha, Sii]),
        _ => None,
    }
}

impl StackColorCalibration {
    pub fn validate(&self) -> Result<(), String> {
        let bp_rp = self.white_reference.bp_rp();
        if !bp_rp.is_finite() || !(-0.5..=4.0).contains(&bp_rp) {
            return Err("The white reference's Gaia BP-RP color must be between -0.5 and 4".into());
        }
        if self.calibrates_lines() && self.line_filters().is_none() {
            return Err(
                "Narrowband calibration needs the narrowband filters the lines were taken through"
                    .into(),
            );
        }
        Ok(())
    }

    /// The narrowband filters the lines are predicted through: the ones
    /// chosen, or else the narrowband filters of the LRGB filters' maker
    /// (none for Chroma's Sloan filters).
    pub fn line_filters(&self) -> Option<NarrowbandFilters> {
        if self.narrowband_filters == Some(NarrowbandFilters::NotCalibrated) {
            return None;
        }
        self.narrowband_filters.or(match self.filters {
            CalibrationFilters::Chroma => Some(NarrowbandFilters::Chroma3Nm),
            CalibrationFilters::Antlia => Some(NarrowbandFilters::Antlia3NmPro),
            CalibrationFilters::Astronomik => Some(NarrowbandFilters::AstronomikMaxFr6Nm),
            CalibrationFilters::Baader => Some(NarrowbandFilters::BaaderUltra3_5Nm),
            CalibrationFilters::None | CalibrationFilters::ChromaSloan => None,
        })
    }

    /// Whether H-alpha, OIII and SII are calibrated: narrowband filters are
    /// chosen for them, or, with none chosen, [`Self::narrowband`] asks.
    pub fn calibrates_lines(&self) -> bool {
        match self.narrowband_filters {
            Some(NarrowbandFilters::NotCalibrated) => false,
            Some(_) => true,
            None => self.narrowband,
        }
    }

    /// The name of Seiza's curve for `role`'s filter: an LRGB filter, or a
    /// narrowband one for H-alpha, OIII and SII.
    fn filter_curve(&self, role: StackColorRole) -> Option<&'static str> {
        if line_nm(role).is_some() {
            self.line_filters()?.curve(role)
        } else {
            self.filters.curve(role)
        }
    }

    /// The settings for frames taken with `camera`, the name their FITS
    /// files give it: an [`CalibrationSensor::Auto`] sensor becomes the
    /// camera's, when PSF Guard knows it, and stays `Auto` otherwise.
    pub fn for_camera(self, camera: Option<&str>) -> Self {
        match (self.sensor, camera.and_then(sensor_of_camera)) {
            (CalibrationSensor::Auto, Some(sensor)) => Self { sensor, ..self },
            _ => self,
        }
    }

    /// Whether the calibration predicts the stars' colors through curves:
    /// a filter set and a known sensor, or a known color sensor.
    pub fn uses_curves(&self) -> bool {
        self.options().spectral.is_some()
    }

    /// Why the settings' curves cannot be used, when a filter set is chosen
    /// and the sensor is not known: the calibration then fits the stars'
    /// colors without curves.
    pub fn curves_unavailable(&self) -> Option<&'static str> {
        ((self.filters != CalibrationFilters::None || self.narrowband_filters.is_some())
            && self.sensor.curve().is_none()
            && !self.sensor.is_color())
        .then_some("the camera's sensor is not known; choose it under Sensor")
    }

    /// Why red, green and blue are calibrated without curves, and so stay
    /// in the camera's colors rather than being converted into the
    /// picture's space: no filter set is chosen, or the sensor is not
    /// known. `None` when the curves are used.
    pub fn rgb_curves_missing(&self) -> Option<&'static str> {
        if self.uses_curves() {
            return None;
        }
        if self.filters == CalibrationFilters::None {
            return Some(if self.sensor.curve().is_some() {
                "no LRGB filters are chosen; choose them under LRGB filters"
            } else {
                "no LRGB filters are chosen and the camera's sensor is not known; \
                 choose the LRGB filters, or a color camera's sensor, under Color calibration"
            });
        }
        self.curves_unavailable()
    }

    /// The settings as Seiza takes them, for red, green and blue.
    pub fn options(&self) -> ColorCalibrationOptions {
        self.options_for([
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ])
    }

    /// [`Self::options_for`] for a `width` × `height` image solved by
    /// `wcs`: with the Gaia XP spectra of its field from the spectra
    /// catalog under `spectra`, when the calibration predicts through
    /// curves, and carrying the image into `space` ([`in_space`]).
    pub fn options_for_image(
        &self,
        roles: [StackColorRole; 3],
        wcs: &seiza::Wcs,
        (width, height): (usize, usize),
        spectra: &GaiaSource,
        space: WorkingSpace,
    ) -> ColorCalibrationOptions {
        let mut options = self.options_for(roles);
        if options.spectral.is_some() {
            options.star_spectra = crate::gaia_spectra::spectra_for(spectra, wcs, width, height);
        }
        in_space(&mut options, space);
        options
    }

    /// [`Self::options_for_image`] for red, green and blue.
    pub fn options_for_rgb(
        &self,
        wcs: &seiza::Wcs,
        size: (usize, usize),
        spectra: &GaiaSource,
        space: WorkingSpace,
    ) -> ColorCalibrationOptions {
        self.options_for_image(
            [
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
            wcs,
            size,
            spectra,
            space,
        )
    }

    /// The settings as Seiza takes them, for channels of `roles` in that
    /// order: with the filters' curves when the set has one for each role,
    /// and for narrowband roles rendering lines of equal flux equal. A
    /// color sensor's red, green and blue pixels are their own passbands,
    /// with no filter set.
    pub fn options_for(&self, roles: [StackColorRole; 3]) -> ColorCalibrationOptions {
        use seiza_compose::spectral::{Curve, Passband, SpectralModel, SpectralWhite};
        let narrowband = roles.iter().all(|role| line_nm(*role).is_some());
        let passband = |role: StackColorRole| {
            if self.sensor.is_color() {
                return self.sensor.color_passband(role);
            }
            Some(Passband {
                filter: Curve::named(self.filter_curve(role)?)?,
                sensor: Curve::named(self.sensor.curve()?)?,
                line_nm: line_nm(role),
            })
        };
        let spectral = match roles.map(passband) {
            [Some(first), Some(middle), Some(last)] => Some(SpectralModel {
                passbands: [first, middle, last],
                white: if narrowband {
                    SpectralWhite::EqualLineFlux
                } else {
                    SpectralWhite::Star
                },
                stars: Default::default(),
                space: None,
            }),
            _ => None,
        };
        ColorCalibrationOptions {
            white_bp_rp: self.white_reference.bp_rp(),
            neutralize_background: self.neutralize_background,
            spectral,
            ..ColorCalibrationOptions::default()
        }
    }
}

/// Makes a calibration through red, green and blue filters' curves carry
/// the image from the camera's channels into `space`, the primaries the
/// calibrated channels are shown in: Seiza fits a matrix from the camera's
/// curves to the standard observer and applies it after the gains. A
/// calibration without curves has no matrix and leaves the channels as the
/// camera saw them, as does one of narrowband lines, which are false color.
pub fn in_space(options: &mut ColorCalibrationOptions, space: WorkingSpace) {
    if let Some(model) = &mut options.spectral
        && model.white == seiza_compose::spectral::SpectralWhite::Star
    {
        model.space = Some(space);
    }
}

/// The star color rendered white.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackColorWhiteReference {
    /// A G2V star like the Sun.
    #[default]
    Solar,
    /// A Gaia BP-RP color.
    #[cfg_attr(feature = "ts", ts(rename = "bp_rp"))]
    BpRp(f32),
}

impl StackColorWhiteReference {
    /// The Gaia BP-RP color of the reference.
    pub fn bp_rp(self) -> f32 {
        match self {
            Self::Solar => SOLAR_BP_RP,
            Self::BpRp(value) => value,
        }
    }
}

/// Why a picture was not color calibrated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackColorCalibrationSkipReason {
    /// The reference frame has no fresh pixel solve.
    NoPlateSolve,
    /// The generated mosaic canvas has no usable pixel solve.
    NoMosaicSolve,
    /// No Gaia photometry catalog is installed.
    NoGaiaCatalog,
    /// Too few Gaia stars measured cleanly for the fits.
    TooFewStars,
    /// Anything else; `detail` says what.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackColorCalibrationSkip {
    pub reason: StackColorCalibrationSkipReason,
    pub detail: String,
    /// The Gaia DR4 sky cells the picture touches
    /// ([`StackColorCalibrationOutcome::touching`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub gaia_dr4_cells: Vec<u16>,
}

impl StackColorCalibrationSkip {
    pub fn new(reason: StackColorCalibrationSkipReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            gaia_dr4_cells: Vec::new(),
        }
    }
}

/// A straight-line fit of an instrumental color against Gaia BP-RP.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackColorFit {
    /// Instrumental color, in magnitudes, at BP-RP = 0.
    pub intercept: f64,
    /// Magnitudes of instrumental color per magnitude of BP-RP.
    pub slope: f64,
    /// Robust scatter of the stars about the line, in magnitudes.
    pub scatter: f64,
    pub stars: usize,
}

impl From<seiza_compose::ColorFit> for StackColorFit {
    fn from(fit: seiza_compose::ColorFit) -> Self {
        Self {
            intercept: fit.intercept,
            slope: fit.slope,
            scatter: fit.scatter,
            stars: fit.stars,
        }
    }
}

/// The gains and offsets a calibration applied, and the evidence for them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackColorCalibrationReport {
    /// Multipliers for R, G, B on the normalized channels; green's is 1.
    pub gains: [f32; 3],
    /// Offsets added after the gains to neutralize the sky; zero without it.
    pub offsets: [f32; 3],
    /// Each channel's sky median before calibration.
    pub background: [f32; 3],
    pub white_bp_rp: f32,
    /// How the gains were found: by fits against BP-RP, or through the
    /// filters' and sensor's curves, whose fits hold only an offset.
    #[serde(default, skip_serializing_if = "is_photometric")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub model: seiza_compose::ColorCalibrationModel,
    /// `-2.5 log10(R / G)` against BP-RP.
    pub red_fit: StackColorFit,
    /// `-2.5 log10(B / G)` against BP-RP.
    pub blue_fit: StackColorFit,
    pub aperture_radius: f64,
    /// Gaia stars on the image, and those measured cleanly in all channels.
    pub stars_offered: usize,
    pub stars_measured: usize,
    /// Stars behind the weaker of the two fits.
    pub stars_used: usize,
    /// The channels had stretches of their own and were stretched one by
    /// one after calibration, which pulls each toward its own median and
    /// undoes most of the balance.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub stretched_separately: bool,
    /// The gains were measured on the stacks as loaded, with their stars,
    /// because a star removal ran on the channels before calibration.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub measured_before_star_removal: bool,
    /// Why the filters' and sensor's curves were not used: no filter set
    /// was chosen, or the sensor is not known. The stars' colors were then
    /// fitted without them, and red, green and blue stay in the camera's
    /// colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub without_curves: Option<String>,
    /// Measured stars whose colors their fetched Gaia XP spectra predicted,
    /// rather than black bodies.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub stars_with_spectra: usize,
    /// The Gaia release whose catalog the stars were measured against. A
    /// report written before DR4 catalogs could be installed has none, and
    /// reads as DR3.
    #[serde(default, skip_serializing_if = "GaiaRelease::is_dr3")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub gaia_release: GaiaRelease,
    /// The Gaia DR4 sky cells the picture touches
    /// ([`StackColorCalibrationOutcome::touching`]). A calibration against
    /// DR4 records none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub gaia_dr4_cells: Vec<u16>,
    /// The space the calibrated channels were carried into from the
    /// camera's, through the filters' and sensor's curves ([`in_space`]).
    /// `None` leaves them as the camera saw them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub space: Option<WorkingSpace>,
    /// What carried them there, by rows, after the gains: from the
    /// camera's channels to linear light in [`Self::space`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub matrix: Option<[[f32; 3]; 3]>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

fn is_photometric(model: &seiza_compose::ColorCalibrationModel) -> bool {
    *model == seiza_compose::ColorCalibrationModel::Photometric
}

/// What color calibration did for one picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StackColorCalibrationOutcome {
    Calibrated(StackColorCalibrationReport),
    Skipped(StackColorCalibrationSkip),
}

impl From<seiza_compose::ColorCalibrationOutcome> for StackColorCalibrationOutcome {
    fn from(outcome: seiza_compose::ColorCalibrationOutcome) -> Self {
        use seiza_compose::ColorCalibrationSkipReason as Seiza;
        match outcome {
            seiza_compose::ColorCalibrationOutcome::Calibrated(calibration) => {
                Self::Calibrated(StackColorCalibrationReport {
                    gains: calibration.gains,
                    offsets: calibration.offsets,
                    background: calibration.background,
                    white_bp_rp: calibration.white_bp_rp,
                    model: calibration.model,
                    red_fit: calibration.red_fit.into(),
                    blue_fit: calibration.blue_fit.into(),
                    aperture_radius: calibration.aperture_radius,
                    stars_offered: calibration.stars_offered,
                    stars_measured: calibration.stars_measured,
                    stars_used: calibration.red_fit.stars.min(calibration.blue_fit.stars),
                    stretched_separately: false,
                    measured_before_star_removal: false,
                    without_curves: None,
                    stars_with_spectra: calibration.stars_with_spectra,
                    gaia_release: GaiaRelease::Dr3,
                    gaia_dr4_cells: Vec::new(),
                    space: calibration.space,
                    matrix: calibration.matrix,
                })
            }
            seiza_compose::ColorCalibrationOutcome::Skipped(skip) => {
                let reason = match skip.reason {
                    Seiza::NoSolution => StackColorCalibrationSkipReason::NoPlateSolve,
                    Seiza::NoCatalog => StackColorCalibrationSkipReason::NoGaiaCatalog,
                    Seiza::NoStars | Seiza::TooFewStars => {
                        StackColorCalibrationSkipReason::TooFewStars
                    }
                    Seiza::NotRgb | Seiza::InvalidOptions | Seiza::FitFailed => {
                        StackColorCalibrationSkipReason::Failed
                    }
                };
                Self::Skipped(StackColorCalibrationSkip::new(reason, skip.detail))
            }
        }
    }
}

impl StackColorCalibrationOutcome {
    /// This outcome with `release` as the Gaia release the stars were
    /// measured against. An outcome made from Seiza's records DR3 until
    /// this says otherwise.
    pub fn against(mut self, release: GaiaRelease) -> Self {
        if let Self::Calibrated(report) = &mut self {
            report.gaia_release = release;
        }
        self
    }

    /// This outcome with `cells`, the Gaia DR4 sky cells the picture
    /// touches ([`crate::gaia_photometry::dr4_cells`]), unless it was
    /// measured against DR4. A preview card offers the picture's sky cell
    /// from them, so that a picture measured on few stars, or on too few
    /// to calibrate, can be measured against DR4.
    pub fn touching(mut self, cells: Vec<u16>) -> Self {
        match &mut self {
            Self::Calibrated(report) if report.gaia_release.is_dr3() => {
                report.gaia_dr4_cells = cells;
            }
            Self::Calibrated(_) => {}
            Self::Skipped(skip) => skip.gaia_dr4_cells = cells,
        }
        self
    }

    /// A skip for something found before Seiza ran.
    pub fn skipped(reason: StackColorCalibrationSkipReason, detail: impl Into<String>) -> Self {
        Self::Skipped(StackColorCalibrationSkip::new(reason, detail))
    }

    pub fn is_calibrated(&self) -> bool {
        matches!(self, Self::Calibrated(_))
    }
}

/// Give the pixels of calibrated RGB `image` that `clipped` marks the color
/// of the unclipped light around them, when there is a map: a star's
/// clipped core takes the color of the star's own halo, where it was
/// rendered neutral before and every bright star was white in the middle.
/// A clipped pixel with nothing unclipped in reach is still neutral. A map
/// that does not fit the image, as a stack whose map was written for
/// another grid, is logged and left out: the image stays calibrated, only
/// its clipped cores keep the gains' tint.
pub fn recolor_clipped(image: &mut LinearImage, clipped: Option<&LinearImage>) {
    if let Some(clipped) = clipped
        && let Err(error) = seiza_compose::recolor_clipped(image, clipped)
    {
        tracing::warn!("Not coloring clipped pixels from their surroundings: {error}");
    }
}

/// What a calibration measures stars against: the installed Gaia catalogs,
/// open, and where the Gaia spectra catalog is, which a calibration through
/// curves reads the stars' own spectra from when it is installed there.
/// Also the year the catalogs' stars are read at.
#[derive(Clone, Copy)]
pub struct GaiaCatalogs<'a> {
    pub photometry: &'a GaiaPhotometry,
    pub spectra: &'a GaiaSource,
    /// The Julian year the picture was taken
    /// ([`crate::gaia_photometry::observation_epoch`]), when it is known.
    /// A Gaia DR4 star is moved to that year by its proper motion; with
    /// `None` it is read where it was at J2017.5. The DR3 catalog has no
    /// proper motions and is read as written either way.
    pub observation_epoch: Option<f64>,
}

/// Calibrate the registered red, green and blue channels in place against
/// `catalogs`, through `wcs`, the solution of their shared grid. A
/// calibration through filters' curves also carries them into `space`, the
/// primaries the picture they make is in ([`in_space`]). Seiza leaves the
/// channels as they were when it cannot calibrate.
pub fn calibrate_channels(
    channels: [&mut LinearImage; 3],
    wcs: &seiza::Wcs,
    catalogs: GaiaCatalogs<'_>,
    settings: &StackColorCalibration,
    clipped: Option<&LinearImage>,
    space: WorkingSpace,
) -> StackColorCalibrationOutcome {
    calibrate_roles(
        channels,
        [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
        wcs,
        catalogs,
        settings,
        clipped,
        space,
    )
}

/// [`calibrate_channels`] for three registered channels of `roles`, such
/// as SII, H-alpha and OIII, the middle one keeping its scale. Narrowband
/// lines are false color and are never carried into `space`.
pub fn calibrate_roles(
    channels: [&mut LinearImage; 3],
    roles: [StackColorRole; 3],
    wcs: &seiza::Wcs,
    catalogs: GaiaCatalogs<'_>,
    settings: &StackColorCalibration,
    clipped: Option<&LinearImage>,
    space: WorkingSpace,
) -> StackColorCalibrationOutcome {
    let [red, green, blue] = channels;
    let mut rgb = match interleave(red, green, blue) {
        Ok(rgb) => rgb,
        Err(error) => {
            return StackColorCalibrationOutcome::skipped(
                StackColorCalibrationSkipReason::Failed,
                error,
            );
        }
    };
    let epoch = catalogs.observation_epoch;
    let options = seiza_compose::ColorCalibrationOptions {
        observation_epoch: epoch,
        ..settings.options_for_image(roles, wcs, (rgb.width, rgb.height), catalogs.spectra, space)
    };
    // A DR4 catalog's own spectra come first, and the spectra in `options`
    // fill in for the stars it has none for.
    let (release, colors) = catalogs
        .photometry
        .for_image(wcs, rgb.width, rgb.height, epoch);
    let outcome = seiza_compose::calibrate_color_image(&mut rgb, Some(wcs), colors, &options);
    let mut outcome = StackColorCalibrationOutcome::from(outcome)
        .against(release)
        .touching(crate::gaia_photometry::dr4_cells(
            wcs, rgb.width, rgb.height, epoch,
        ));
    if let StackColorCalibrationOutcome::Calibrated(report) = &mut outcome {
        let narrowband = roles.iter().all(|role| line_nm(*role).is_some());
        report.without_curves = if narrowband {
            settings.curves_unavailable()
        } else {
            settings.rgb_curves_missing()
        }
        .map(str::to_string);
    }
    if outcome.is_calibrated() {
        recolor_clipped(&mut rgb, clipped);
        for (channel, image) in [red, green, blue].into_iter().enumerate() {
            for (sample, pixel) in image.data.iter_mut().zip(rgb.data.as_chunks::<3>().0) {
                *sample = pixel[channel];
            }
        }
    }
    outcome
}

/// A TAN solution as PSF Guard's API and a kept solve write it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WcsResponse {
    pub crval: [f64; 2],
    pub crpix: [f64; 2],
    pub cd: [[f64; 2]; 2],
    pub ctype: [String; 2],
    pub cunit: [String; 2],
    pub radesys: String,
    pub equinox: f64,
}

impl WcsResponse {
    /// A TAN solution in ICRS degrees, as a solve of pixels gives it.
    pub fn tan(wcs: &seiza::Wcs) -> Self {
        Self {
            crval: [wcs.crval.0, wcs.crval.1],
            crpix: [wcs.crpix.0, wcs.crpix.1],
            cd: wcs.cd,
            ctype: ["RA---TAN".into(), "DEC--TAN".into()],
            cunit: ["deg".into(), "deg".into()],
            radesys: "ICRS".into(),
            equinox: 2000.0,
        }
    }
}

/// The solution Seiza computes with, from one a response or a kept solve
/// holds.
pub fn wcs_from_response(response: &WcsResponse) -> seiza::Wcs {
    seiza::Wcs {
        crval: (response.crval[0], response.crval[1]),
        crpix: (response.crpix[0], response.crpix[1]),
        cd: response.cd,
        sip: None,
    }
}

/// The solution of the grid every channel is registered to, or of the part
/// of it a composition kept: the reference frame's solve carried through
/// the stack's layout, `source_to_output`, and the crop.
pub fn carry_wcs(
    wcs: &seiza::Wcs,
    source_to_output: AffineTransform,
    crop: Option<ReferenceRegion>,
) -> Result<seiza::Wcs, String> {
    let mut source_to_image = source_to_output;
    if let Some(region) = crop {
        source_to_image = source_to_image.then(AffineTransform {
            translation_x: -(region.x as f64),
            translation_y: -(region.y as f64),
            ..AffineTransform::IDENTITY
        });
    }
    seiza_compose::transform_wcs(wcs, source_to_image)
        .map_err(|error| format!("The reference solve does not carry to the stack: {error}"))
}

/// What a stack's sky layout says its integration is: `source` of a
/// generated mosaic canvas.
pub const MOSAIC_CANVAS: &str = "mosaic canvas";

/// Whether a stack's sky layout, by its `source`, is a mosaic's: its grid
/// is the generated canvas, which its reference frame's solve does not
/// cover.
pub fn is_mosaic_source(source: &str) -> bool {
    source == MOSAIC_CANVAS
}

/// How a stack lies on the sky relative to its reference frame: what a
/// stack's record keeps as `sky_orientation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyLayout {
    /// What decided the layout; [`MOSAIC_CANVAS`] for a mosaic.
    pub source: String,
    pub output_width: usize,
    pub output_height: usize,
    /// From the reference frame's pixels to the stack's.
    pub source_to_output: AffineTransform,
}

/// What [`measure_color_gains`] found.
pub struct ColorGains {
    /// What the calibration did, with its evidence, or why it did not run.
    pub outcome: StackColorCalibrationOutcome,
    /// The multipliers of red, green and blue that calibrate them, when
    /// the calibration ran. Green's is 1. A calibration that carries the
    /// channels into a space applies its matrix after them: the outcome's
    /// [`StackColorCalibrationReport::matrix`].
    pub gains: Option<[f32; 3]>,
}

/// Measures the gains that calibrate registered red, green and blue
/// channels against Gaia: the step PSF Guard's color previews run, without
/// its sky offsets.
///
/// `reference` is the plate solve of the reference frame of the stack whose
/// grid the channels are on, and `layout` that stack's sky layout. The
/// channels are measured as given and not changed, so a caller applies the
/// gains to every state of a channel it holds: as stacked, after its
/// tools, its stars, and with its background corrected. The channels
/// measured must still have their stars. A calibration through filters'
/// curves also gives the matrix that carries the channels into `space`.
pub fn measure_color_gains(
    channels: [&LinearImage; 3],
    reference: &seiza::Wcs,
    layout: &SkyLayout,
    catalogs: GaiaCatalogs<'_>,
    settings: &StackColorCalibration,
    space: WorkingSpace,
) -> ColorGains {
    measure_role_gains(
        channels,
        [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
        reference,
        layout,
        catalogs,
        settings,
        space,
    )
}

/// [`measure_color_gains`] for channels of `roles`, such as SII, H-alpha
/// and OIII: the middle channel's gain is 1.
pub fn measure_role_gains(
    channels: [&LinearImage; 3],
    roles: [StackColorRole; 3],
    reference: &seiza::Wcs,
    layout: &SkyLayout,
    catalogs: GaiaCatalogs<'_>,
    settings: &StackColorCalibration,
    space: WorkingSpace,
) -> ColorGains {
    let skipped = |detail: String| ColorGains {
        outcome: StackColorCalibrationOutcome::skipped(
            StackColorCalibrationSkipReason::Failed,
            detail,
        ),
        gains: None,
    };
    if (channels[0].width, channels[0].height) != (layout.output_width, layout.output_height) {
        return skipped("the stack's sky layout does not match its pixels".into());
    }
    let wcs = match carry_wcs(reference, layout.source_to_output, None) {
        Ok(wcs) => wcs,
        Err(error) => return skipped(error),
    };
    // Gains alone: a sky offset belongs to one state of a channel, and the
    // background step already levels the sky of the corrected state.
    let settings = StackColorCalibration {
        neutralize_background: false,
        ..*settings
    };
    let [mut red, mut green, mut blue] = channels.map(Clone::clone);
    let outcome = calibrate_roles(
        [&mut red, &mut green, &mut blue],
        roles,
        &wcs,
        catalogs,
        &settings,
        None,
        space,
    );
    // The gains Seiza applied, with no sky offsets; green is the anchor,
    // whatever common scale Seiza gave them.
    let gains = match &outcome {
        StackColorCalibrationOutcome::Calibrated(report) => {
            let green = if report.gains[1].abs() > f32::EPSILON {
                report.gains[1]
            } else {
                1.0
            };
            Some(report.gains.map(|gain| gain / green))
        }
        StackColorCalibrationOutcome::Skipped(_) => None,
    };
    ColorGains { outcome, gains }
}

// ---- the plate solve a sources folder keeps ---------------------------

/// The file in a sources folder that holds the plate solve of the first
/// stack's reference frame, with the stack it solves.
pub const SOLVE_FILE: &str = "reference-solve.json";

/// The identity of a stack as a kept solve records it: a solve is used
/// only for the build of the stack it was made for.
pub fn stack_identity(job: &str, group: u64, revision: &str) -> String {
    format!("{job}:{group}:{revision}")
}

/// Keeps `solution`, the plate solve of the stack `identity` names, in the
/// sources folder. `solution` is written whole, so a solve PSF Guard's
/// server answered keeps everything the server said.
pub fn write_solve(folder: &Path, identity: &str, solution: &impl Serialize) -> anyhow::Result<()> {
    let record = serde_json::json!({ "stack": identity, "solution": solution });
    write_atomically(&folder.join(SOLVE_FILE), serde_json::to_string(&record)?)?;
    // The stack is solved now, so an earlier try's reason no longer holds.
    let _ = std::fs::remove_file(folder.join(SOLVE_FAILURE_FILE));
    Ok(())
}

/// The file in a sources folder that records why the first stack could not
/// be plate solved.
pub const SOLVE_FAILURE_FILE: &str = "reference-solve-failed.json";

/// Records that the stack `identity` names could not be plate solved, and
/// `why`, so color calibration can give the reason it was skipped.
pub fn write_solve_failure(folder: &Path, identity: &str, why: &str) -> anyhow::Result<()> {
    let record = serde_json::json!({ "stack": identity, "why": why });
    write_atomically(
        &folder.join(SOLVE_FAILURE_FILE),
        serde_json::to_string(&record)?,
    )
}

/// Why the stack `identity` names could not be plate solved, when the last
/// try to solve this build of it failed.
pub fn read_solve_failure(folder: &Path, identity: &str) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(SOLVE_FAILURE_FILE)).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;
    if record["stack"].as_str() != Some(identity) {
        return None;
    }
    record["why"].as_str().map(str::to_string)
}

/// The plate solve the sources folder keeps for the stack `identity`
/// names. `None` when there is none, or the one kept was made for another
/// stack or another build of this one.
pub fn read_solve<T: DeserializeOwned>(folder: &Path, identity: &str) -> Option<T> {
    let text = std::fs::read_to_string(folder.join(SOLVE_FILE)).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;
    if record["stack"].as_str() != Some(identity) {
        return None;
    }
    serde_json::from_value(record["solution"].clone()).ok()
}

/// What calibration reads of a kept solve. PSF Guard's server writes more,
/// which is kept in the file and not read here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptSolve {
    pub wcs: WcsResponse,
    #[serde(default)]
    pub image_width: u32,
    #[serde(default)]
    pub image_height: u32,
    #[serde(default)]
    pub matched_stars: usize,
    #[serde(default)]
    pub rms_arcsec: f64,
    #[serde(default)]
    pub pixel_scale_arcsec_per_pixel: f64,
    /// Whether the solve is of the stack's own pixels: one PSF Studio made
    /// from the stack file. Otherwise it is of the stack's reference
    /// frame, and the stack's layout carries it to the stack.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub of_stack: bool,
    /// The camera the reference frame's FITS file names (`INSTRUME`), when
    /// the server said, or the solved stack file's own header names: what
    /// an automatic sensor is found from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// When the solved frame was taken, as its header records it: the
    /// server's solve of the reference frame says, and a solve of a stack
    /// file reads the stack's own header. `None` when neither has a date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_time: Option<String>,
}

impl KeptSolve {
    /// The Julian year the picture was taken, which Gaia DR4 positions are
    /// moved to ([`crate::gaia_photometry::observation_epoch`]). `None`
    /// when the solve records no usable date.
    pub fn observation_epoch(&self) -> Option<f64> {
        self.capture_time
            .as_deref()
            .and_then(crate::gaia_photometry::observation_epoch)
    }

    /// The solution of the stack's own pixels: this solve as it is when it
    /// was made from the stack, or carried from the reference frame
    /// through `layout`. A mosaic's stack is its canvas, which the
    /// reference frame's solve does not cover, so a mosaic needs a solve
    /// of the stack.
    pub fn on_stack(&self, layout: &SkyLayout) -> Result<seiza::Wcs, String> {
        let wcs = wcs_from_response(&self.wcs);
        if self.of_stack {
            return Ok(wcs);
        }
        if is_mosaic_source(&layout.source) {
            return Err(
                "the mosaic's stack has no plate solve of its own; run the tools to solve it"
                    .into(),
            );
        }
        carry_wcs(&wcs, layout.source_to_output, None)
    }
}

/// The plate solution of a picture's grid, the first stack's pixels, from
/// the solve kept in `sources_folder`: what a tool that reads the sky is
/// given ([`crate::channels::LinearProgram::sky`]). `None` when the stack
/// records no sky layout, when no solve of it is kept, and for a mosaic
/// without a solve of its own.
pub fn grid_solution(sources_folder: &Path, first: &FirstStack) -> Option<seiza::Wcs> {
    let layout = first.layout.as_ref()?;
    read_solve::<KeptSolve>(sources_folder, &first.identity)?
        .on_stack(layout)
        .ok()
}

/// The first stack of a picture, whose grid every channel is registered
/// to: what a kept solve is checked against, and how the stack lies on the
/// sky.
#[derive(Debug, Clone, PartialEq)]
pub struct FirstStack {
    /// See [`stack_identity`].
    pub identity: String,
    /// `None` for a stack built before layouts were recorded.
    pub layout: Option<SkyLayout>,
}

impl FirstStack {
    /// The first stack as a sources folder lists it, from one record of
    /// its `sources.json`.
    pub fn from_record(record: &serde_json::Value) -> Result<Self, String> {
        let text = |key: &str| {
            record[key]
                .as_str()
                .ok_or_else(|| format!("the first stack's record has no {key}"))
        };
        Ok(Self {
            identity: stack_identity(
                text("job_id")?,
                record["group_index"].as_u64().unwrap_or(0),
                text("artifact_revision")?,
            ),
            layout: serde_json::from_value(record["sky_orientation"].clone()).ok(),
        })
    }

    /// The first stack a sources folder lists.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let listing = folder.join(SOURCES_FILE);
        let text = std::fs::read_to_string(&listing)
            .map_err(|error| format!("{}: {error}", listing.display()))?;
        let records: Vec<serde_json::Value> = serde_json::from_str(&text)
            .map_err(|error| format!("{}: {error}", listing.display()))?;
        Self::from_record(
            records
                .first()
                .ok_or_else(|| format!("{} lists no stacks", listing.display()))?,
        )
    }
}

// ---- catalogs ---------------------------------------------------------

/// Where the catalogs are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GaiaSource {
    /// Seiza's standard places: the catalog's environment variable, beside
    /// the program, then the folders `seiza setup` and PSF Guard's Settings
    /// install into ([`seiza::data_paths::search_dirs`]).
    #[default]
    Standard,
    /// A catalog file, or a folder that holds the catalogs.
    At(PathBuf),
}

impl GaiaSource {
    pub fn given(&self) -> Option<&Path> {
        match self {
            Self::Standard => None,
            Self::At(path) => Some(path),
        }
    }

    /// Where Studio looked, in words, for a reason a person reads.
    fn looked(&self) -> String {
        match self {
            Self::At(path) => path.display().to_string(),
            Self::Standard => seiza::data_paths::search_dirs()
                .iter()
                .map(|folder| folder.display().to_string())
                .collect::<Vec<_>>()
                .join(" and "),
        }
    }

    /// Opens the installed Gaia catalogs ([`Self::gaia_files`]). The error
    /// names the file and where it was looked for.
    pub fn photometry(&self) -> Result<GaiaPhotometry, String> {
        GaiaPhotometry::open(&self.gaia_files()?)
    }

    /// Where the installed Gaia catalogs are: the one Seiza finds, a DR4
    /// science catalog before the DR3 photometry catalog, with what is
    /// installed with it ([`Self::gaia_files_with`]). The error says where
    /// the catalog was looked for.
    pub fn gaia_files(&self) -> Result<GaiaFiles, String> {
        let missing = || {
            format!(
                "the Gaia photometry catalog ({GAIA_PHOTOMETRY_FILE}) is not installed; looked in {}",
                self.looked()
            )
        };
        let path = seiza::data_paths::gaia_photometry(self.given())
            .map_err(|error| format!("{}: {error}", missing()))?
            .ok_or_else(missing)?;
        Ok(self.gaia_files_with(&path))
    }

    /// The catalog at `primary`, the one
    /// [`seiza::data_paths::gaia_photometry`] found, with the DR3
    /// photometry catalog and the DR4 sky cells installed with it: those
    /// in `primary`'s folder and in the folders this source searches. When
    /// this source is one catalog file, that file is the only catalog.
    pub fn gaia_files_with(&self, primary: &Path) -> GaiaFiles {
        let searched = match self {
            Self::At(path) if path.is_dir() => vec![path.clone()],
            Self::At(_) => return GaiaFiles::only(primary),
            Self::Standard => seiza::data_paths::search_dirs(),
        };
        let mut folders: Vec<PathBuf> = primary
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .collect();
        for folder in searched {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        GaiaFiles::in_folders(primary, &folders)
    }
}

/// The folder Seiza's catalogs are installed into on this computer: the
/// one `SEIZA_CATALOG_DIR` gives, or Seiza's own data folder. PSF Guard's
/// Settings and PSF Studio's both install there, and
/// [`GaiaSource::Standard`] reads it.
pub fn standard_catalog_folder() -> PathBuf {
    seiza::data_paths::default_catalog_dir()
}

/// What a star distance file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct StarDistanceFile {
    /// The Gaia release its stars are from, such as `Gaia DR4`.
    pub release: String,
    /// The faintest Gaia G magnitude it holds.
    pub faintest: f32,
    /// How many stars it holds.
    pub stars: u64,
}

impl StarDistanceFile {
    /// Reads what the star distance file at `path` holds. `None` for a
    /// file that is not a star distance file.
    pub fn read(path: &Path) -> Option<Self> {
        let catalog = seiza::catalog::StarDistanceCatalog::open(path).ok()?;
        Some(Self::of(
            catalog.attribution(),
            catalog.max_mag(),
            catalog.star_count(),
        ))
    }

    /// What the star distance file `source` reads holds, when one is
    /// installed there.
    pub fn installed(source: &GaiaSource) -> Option<Self> {
        let path = seiza::data_paths::star_distances(source.given()).ok()??;
        Self::read(&path)
    }

    /// The faintest Gaia magnitude to match a picture's stars to, given
    /// the magnitude `usual` that Seiza matches to: the installed file's
    /// depth when it reaches fainter, so its faint stars are used too.
    pub fn match_magnitude(source: &GaiaSource, usual: f32) -> f32 {
        Self::installed(source).map_or(usual, |file| file.faintest.max(usual))
    }

    /// The file a catalog with this credit line, depth and star count is.
    fn of(attribution: &str, faintest: f32, stars: u64) -> Self {
        // The credit line starts with the release, then its license in
        // brackets.
        let release = attribution
            .split(['(', ';', ','])
            .next()
            .map(str::trim)
            .filter(|release| !release.is_empty())
            .unwrap_or("Gaia");
        Self {
            release: release.to_string(),
            faintest,
            stars,
        }
    }

    /// The file in a few words, such as `Gaia DR3 stars to magnitude 16`.
    pub fn words(&self) -> String {
        format!("{} stars to magnitude {:.0}", self.release, self.faintest)
    }
}

/// One catalog Studio reads, and whether it is on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogFile {
    /// What the catalog is, as a person reads it.
    pub name: &'static str,
    /// What it is for.
    pub used_for: &'static str,
    /// Whether the work it is for cannot run without it.
    pub required: bool,
    /// The file, when it is installed.
    pub path: Option<PathBuf>,
    /// Its size in bytes, when it is installed.
    pub bytes: Option<u64>,
}

/// The catalogs Studio reads, each with where
/// it is on this computer, if it is: for a page that shows what is
/// installed and what is missing.
pub fn catalog_files(source: &GaiaSource) -> Vec<CatalogFile> {
    let given = source.given();
    let found = |name, used_for, required, path: Option<PathBuf>| CatalogFile {
        name,
        used_for,
        required,
        bytes: path
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|file| file.len()),
        path,
    };
    vec![
        found(
            "Gaia photometry",
            "color calibration",
            true,
            seiza::data_paths::gaia_photometry(given).ok().flatten(),
        ),
        found(
            "Star catalog",
            "plate solving a stack file",
            true,
            seiza::data_paths::star_data(given).ok(),
        ),
        found(
            "Blind index",
            "plate solving a stack file that records no pointing",
            false,
            seiza::data_paths::blind_index(given).ok().flatten(),
        ),
        found(
            "Gaia spectra",
            "predicting stars from their own spectra in color calibration",
            false,
            seiza::data_paths::gaia_spectra(given).ok().flatten(),
        ),
        found(
            "Object catalog",
            "masks and protected regions of galaxies, nebulae and clusters",
            false,
            seiza::data_paths::objects(given).ok(),
        ),
        found(
            "Star distances",
            "finding dust clouds in front of a nebula and behind it",
            false,
            seiza::data_paths::star_distances(given).ok().flatten(),
        ),
        found(
            "Object distances",
            "finding nebulae in front of a picture's main nebula and behind it",
            false,
            seiza::data_paths::object_distances(given).ok().flatten(),
        ),
    ]
}

// ---- the Color calibration step ---------------------------------------

/// Runs a document's Color calibration step on a picture being prepared:
/// measures the gains of red, green and blue against Gaia on the stacks as
/// registered, and applies them to every state of the three channels.
///
/// `first` is the picture's first stack, and `sources_folder` the folder
/// that keeps its plate solve. A picture that cannot be calibrated is left
/// as it is, with the reason: a mosaic, a first stack with no kept solve,
/// or a computer without the Gaia photometry catalog.
///
/// A calibration through red, green and blue filters' curves also gives
/// the matrix that carries the channels into `space`, the primaries the
/// picture's red, green and blue layers are colored in. Preparing applies
/// it once the sky is levelled ([`RegisteredChannels::carry_rgb_into`]).
pub fn calibrate_colors(
    prepared: &mut RegisteredChannels,
    first: &FirstStack,
    sources_folder: &Path,
    document: &Document,
    gaia: &GaiaSource,
    spectra: &GaiaSource,
    space: WorkingSpace,
) -> Calibration {
    const RGB: [StackColorRole; 3] = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];
    let skipped = |why: String| Calibration::Skipped { why };
    let step = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::COLOR_CALIBRATION);
    if step.is_some_and(|step| !step.enabled) {
        return Calibration::NotAsked;
    }
    let settings: StackColorCalibration = match step.map(|step| &step.kind) {
        Some(StepKind::Operation { settings, .. }) if !settings.is_null() => {
            match serde_json::from_value(settings.clone()) {
                Ok(settings) => settings,
                Err(error) => {
                    return skipped(format!("the Color calibration step's settings: {error}"));
                }
            }
        }
        _ => StackColorCalibration::default(),
    };
    if !settings.enabled {
        return Calibration::NotAsked;
    }
    let has_rgb = RGB.iter().all(|role| prepared.stacked(*role).is_some());
    // The lines are calibrated only when a person asks: a narrowband
    // palette is false color, and its look is the palette's.
    let lines = settings
        .calibrates_lines()
        .then(|| narrowband_roles(|role| prepared.stacked(role).is_some()))
        .flatten();
    if !has_rgb && lines.is_none() {
        return Calibration::NotAsked;
    }
    if let Err(why) = settings.validate() {
        return skipped(why);
    }
    let Some(layout) = first.layout.as_ref() else {
        return skipped("the first stack records no sky layout".into());
    };
    let Some(solve) = read_solve::<KeptSolve>(sources_folder, &first.identity) else {
        return skipped(match read_solve_failure(sources_folder, &first.identity) {
            Some(why) => format!("the first stack was not plate solved: {why}"),
            None => "the sources have no plate solve of the first stack".into(),
        });
    };
    // A mosaic's grid is its canvas, which a reference frame's solve does
    // not cover: it is calibrated with a solve of the stack itself.
    let on_stack = match solve.on_stack(layout) {
        Ok(wcs) => wcs,
        Err(why) => return skipped(why),
    };
    let settings = settings.for_camera(solve.camera.as_deref());
    let catalog = match gaia.photometry() {
        Ok(catalog) => catalog,
        Err(error) => return skipped(error),
    };
    let on_grid = SkyLayout {
        source_to_output: AffineTransform::IDENTITY,
        ..layout.clone()
    };
    // The gains are measured on the stacks as registered, with their stars,
    // and applied to every state of each channel: so a star removal before
    // the step, or after it, makes no difference to them.
    let measure = |roles: [StackColorRole; 3]| {
        let [Some(a), Some(b), Some(c)] = roles.map(|role| prepared.stacked(role)) else {
            return Err("a channel is missing".to_string());
        };
        let measured = measure_role_gains(
            [&a, &b, &c],
            roles,
            &on_stack,
            &on_grid,
            GaiaCatalogs {
                photometry: &catalog,
                spectra,
                observation_epoch: solve.observation_epoch(),
            },
            &settings,
            space,
        );
        match (measured.outcome, measured.gains) {
            (StackColorCalibrationOutcome::Calibrated(report), Some(gains)) => {
                let into = report
                    .space
                    .zip(report.matrix)
                    .map(|(space, matrix)| IntoSpace { space, matrix });
                // Without a matrix, the reason the curves were not used.
                let kept = into.is_none().then_some(report.without_curves).flatten();
                Ok((
                    gains,
                    report.stars_used,
                    report.stars_with_spectra,
                    into,
                    kept,
                    report.gaia_release,
                ))
            }
            (StackColorCalibrationOutcome::Skipped(skip), _) => Err(skip.detail),
            (StackColorCalibrationOutcome::Calibrated(_), None) => {
                Err("no gains were measured".to_string())
            }
        }
    };
    let rgb = has_rgb.then(|| measure(RGB));
    // The lines need their filters' curves: lines of equal flux are equal
    // only through them.
    let lines = lines.map(|roles| {
        let measured = match settings.curves_unavailable() {
            Some(why) => Err(why.to_string()),
            None => measure(roles),
        };
        (roles, measured)
    });
    let line_calibration = match &lines {
        Some((roles, Ok((gains, stars, _, _, _, _)))) => {
            let mut applied = Vec::new();
            for (role, gain) in roles.iter().zip(gains) {
                // OIII measured twice is scaled once.
                if !applied.iter().any(|(done, _)| done == role) {
                    prepared.scale_channel(*role, *gain);
                    applied.push((*role, *gain));
                }
            }
            Some(LineCalibration {
                gains: applied,
                stars: *stars,
                rgb_skipped: rgb.as_ref().and_then(|rgb| rgb.as_ref().err().cloned()),
            })
        }
        _ => None,
    };
    match rgb {
        Some(Ok((gains, stars, with_spectra, into, kept, gaia_release))) => {
            for (role, gain) in RGB.into_iter().zip(gains) {
                prepared.scale_channel(role, gain);
            }
            // The matrix mixes the three channels, so every state of one
            // needs the same state of the others.
            let (into, camera_channels) = match into.map(|_| prepared.rgb_states_match()) {
                Some(Err(why)) => (None, Some(why)),
                _ => (into, kept),
            };
            Calibration::Done {
                neutral_sky: settings.neutralize_background,
                gains,
                stars,
                with_spectra,
                gaia_release,
                lines: line_calibration,
                lines_skipped: lines.and_then(|(_, measured)| measured.err()),
                into,
                camera_channels,
            }
        }
        rgb => match (line_calibration, lines) {
            (Some(lines), _) => Calibration::Lines(lines),
            (None, Some((_, Err(why)))) => skipped(format!("narrowband: {why}")),
            _ => match rgb {
                Some(Err(why)) => skipped(why),
                _ => Calibration::NotAsked,
            },
        },
    }
}

/// Whether a document asks for its colors to be calibrated: it has red,
/// green and blue, or lines whose narrowband filters are chosen, and its
/// Color calibration step is on. A step that is off, or whose settings turn
/// it off, asks for nothing.
pub fn wants_calibration(picture: &Document) -> bool {
    let channels = picture.channels();
    let has = |channel: &str| channels.iter().any(|own| own == channel);
    let rgb = ["red", "green", "blue"].into_iter().all(has);
    let step = picture
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::COLOR_CALIBRATION);
    let Some(step) = step else {
        return rgb;
    };
    let StepKind::Operation { settings, .. } = &step.kind else {
        return rgb && step.enabled;
    };
    let on = step.enabled && settings["enabled"].as_bool().unwrap_or(true);
    let lines = || {
        narrowband_roles(|role| has(role.input_name())).is_some()
            && serde_json::from_value::<StackColorCalibration>(settings.clone())
                .is_ok_and(|settings| settings.calibrates_lines())
    };
    on && (rgb || lines())
}

/// Whether a store holds red, green and blue in the camera's colors where
/// preparing `document` now would convert them into the picture's colors:
/// it was calibrated through the filters' and sensor's curves before that
/// conversion existed. Its red, green and blue then look too saturated, as
/// the picture's layers show them in Rec. 2020's primaries.
///
/// `record` is the store's ([`crate::prepare::read_prepared_record`]), and
/// `sources_folder` and `identity` are the folder and the first stack it was
/// prepared from. A store prepared since records the conversion, or why
/// there is none, so it is never one of these.
pub fn prepared_in_camera_colors(
    record: &serde_json::Value,
    document: &Document,
    sources_folder: &Path,
    identity: &str,
) -> bool {
    let done = &record["calibration"];
    if done["status"] != "done" || !done["into"].is_null() || !done["camera_channels"].is_null() {
        return false;
    }
    let settings: StackColorCalibration = match crate::studio::calibration_settings(document) {
        serde_json::Value::Null => StackColorCalibration::default(),
        asked => match serde_json::from_value(asked) {
            Ok(settings) => settings,
            // The step is off, or its settings cannot be read.
            Err(_) => return false,
        },
    };
    let camera = read_solve::<KeptSolve>(sources_folder, identity).and_then(|kept| kept.camera);
    settings.enabled && settings.for_camera(camera.as_deref()).uses_curves()
}

/// Gives the plate solve kept for the first stack the camera the header of
/// `file`, that stack, names, when the solve records none: an automatic
/// sensor is found from it without another solve.
pub fn keep_stack_camera(folder: &Path, identity: &str, file: &Path) -> anyhow::Result<()> {
    if read_solve::<KeptSolve>(folder, identity).is_none_or(|kept| kept.camera.is_some()) {
        return Ok(());
    }
    let Some(camera) = crate::image_io::camera_of(file) else {
        return Ok(());
    };
    // The server's solve records more than [`KeptSolve`] reads.
    let mut whole = read_solve::<serde_json::Value>(folder, identity)
        .ok_or_else(|| anyhow::anyhow!("the kept plate solve could not be read"))?;
    whole["camera"] = camera.into();
    write_solve(folder, identity, &whole)
}

// ---- the catalog's stars on a picture ----------------------------------

/// The Gaia stars on a picture `width` by `height`, each at its pixel, for
/// a star layer's Catalog color: read from the photometry catalog `gaia`
/// through the plate solve `sources_folder` keeps for the picture's first
/// stack. The error says what is missing, in words for a person.
pub fn catalog_stars(
    sources_folder: &Path,
    width: usize,
    height: usize,
    gaia: &GaiaSource,
) -> Result<Vec<seiza_compose::ColorReferenceStar>, String> {
    let first = FirstStack::read(sources_folder)?;
    let layout = first
        .layout
        .as_ref()
        .ok_or("the first stack records no sky layout")?;
    if (layout.output_width, layout.output_height) != (width, height) {
        return Err("the first stack's sky layout does not match the picture's pixels".into());
    }
    let solve = read_solve::<KeptSolve>(sources_folder, &first.identity)
        .ok_or("the sources have no plate solve of the first stack; run the tools to solve it")?;
    let wcs = solve.on_stack(layout)?;
    let catalog = gaia.photometry()?;
    // A listing reads the stars at the catalog's own year.
    let (_, colors) = catalog.for_image(&wcs, width, height, None);
    colors
        .stars_on(&wcs, width, height, seiza_compose::GaiaColorUse::Show)
        .map_err(|error| error.to_string())
}

/// The numbers of the published Gaia DR4 sky cells that the picture
/// prepared in `sources_folder` touches
/// ([`crate::gaia_photometry::dr4_cells`]), through the plate solve the
/// folder keeps for the picture's first stack, and for the date that
/// solve records, as the picture's calibration asks. The error says what
/// is missing, in words for a person.
pub fn picture_dr4_cells(sources_folder: &Path) -> Result<Vec<u16>, String> {
    let first = FirstStack::read(sources_folder)?;
    let layout = first
        .layout
        .as_ref()
        .ok_or("the first stack records no sky layout")?;
    let solve = read_solve::<KeptSolve>(sources_folder, &first.identity)
        .ok_or("the sources have no plate solve of the first stack")?;
    let wcs = solve.on_stack(layout)?;
    Ok(crate::gaia_photometry::dr4_cells(
        &wcs,
        layout.output_width,
        layout.output_height,
        solve.observation_epoch(),
    ))
}

// ---- solving a stack file ---------------------------------------------

/// How long [`solve_stack_file`] searches before it gives up.
const SOLVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
/// The pixel scales a solve tries when nobody says the stack's, in
/// arcseconds per pixel.
const SOLVE_SCALES: (f64, f64) = (0.1, 20.0);
/// How far from a given pixel scale a solve looks, as a factor each way.
const SCALE_TOLERANCE: f64 = 1.25;

/// What a person knows of where a stack points, which its header often
/// does not keep.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PointingHint {
    /// Right ascension and declination of the picture's middle, in ICRS
    /// degrees.
    pub center: Option<(f64, f64)>,
    pub scale_arcsec_per_pixel: Option<f64>,
}

impl PointingHint {
    fn scale(&self) -> Option<f64> {
        self.scale_arcsec_per_pixel
            .filter(|scale| scale.is_finite() && *scale > 0.0)
    }
}

/// Plate solves a stack a person has as a file, FITS or XISF, on its own
/// pixels.
///
/// With a center and a pixel scale in `hint`, Seiza first solves around
/// them, which needs the star catalog alone. Otherwise, and when that
/// finds nothing, Seiza solves the file with what its header says of where
/// it points and its pixel scale, and blind when the header says nothing;
/// a pixel scale in `hint` narrows the blind search. `catalogs` is a
/// folder that holds the star catalog and the blind index, or `None` for
/// Seiza's standard places. The error says which catalog is missing and
/// where it was looked for, or why no solve was found.
pub fn solve_stack_file(
    path: &Path,
    hint: PointingHint,
    catalogs: Option<&Path>,
) -> Result<KeptSolve, String> {
    solved_stack(path, hint, catalogs, 0).map(|(_, kept)| kept)
}

/// The SIP order [`solve_stack_with_distortion`] fits: enough for the
/// field curvature of a camera lens or a reducer, and few enough terms
/// that a stack's stars settle them.
const DISTORTION_ORDER: u8 = 3;

/// A stack file's plate solution with its optics' distortion.
#[derive(Debug, Clone, PartialEq)]
pub struct StackSolution {
    pub wcs: seiza::Wcs,
    /// The solved stack's size in pixels.
    pub width: u32,
    pub height: u32,
}

/// A stack file's plate solution with its optics' distortion, found as
/// [`solve_stack_file`] finds its own: what places one telescope's stack
/// on another's pixels, where a solution without distortion is off by
/// pixels toward the corners. Seiza fits the distortion when enough stars
/// matched, and leaves it out otherwise.
pub fn solve_stack_with_distortion(
    path: &Path,
    hint: PointingHint,
    catalogs: Option<&Path>,
) -> Result<StackSolution, String> {
    solved_stack(path, hint, catalogs, DISTORTION_ORDER).map(|(wcs, kept)| StackSolution {
        wcs,
        width: kept.image_width,
        height: kept.image_height,
    })
}

/// The solution of a stack file with distortion to `sip_order`, and what
/// is kept of it.
fn solved_stack(
    path: &Path,
    hint: PointingHint,
    catalogs: Option<&Path>,
    sip_order: u8,
) -> Result<(seiza::Wcs, KeptSolve), String> {
    let source = catalogs.map_or(GaiaSource::Standard, |folder| GaiaSource::At(folder.into()));
    let star_path = seiza::data_paths::star_data(catalogs).map_err(|_| {
        format!(
            "the star catalog (such as stars-deep-gaia17.bin) is not installed; looked in {}",
            source.looked()
        )
    })?;
    let limits = seiza::solve::SolveLimits::within(SOLVE_LIMIT);
    let kept = |wcs: &seiza::Wcs, width: u32, height: u32, solution: &seiza::solve::Solution| {
        let fitted = wcs.clone();
        let wcs = seiza::Wcs {
            sip: None,
            ..wcs.clone()
        };
        let kept = KeptSolve {
            pixel_scale_arcsec_per_pixel: wcs.scale_arcsec_per_px(),
            wcs: WcsResponse::tan(&wcs),
            image_width: width,
            image_height: height,
            matched_stars: solution.matched_stars,
            rms_arcsec: solution.rms_arcsec,
            of_stack: true,
            camera: crate::image_io::camera_of(path),
            capture_time: crate::image_io::capture_time_of(path),
        };
        (fitted, kept)
    };

    // Around where a person said the stack points.
    if let (Some(center), Some(scale)) = (hint.center, hint.scale()) {
        let near = (|| {
            let image = seiza_image_io::read_astronomy(path).ok()?.image;
            let (width, height) = (
                u32::try_from(image.width).ok()?,
                u32::try_from(image.height).ok()?,
            );
            let stars = seiza::image_solve::detect_on_stretch(
                &image,
                &seiza::detect::DetectConfig {
                    max_stars: 600,
                    ..Default::default()
                },
            );
            let catalog = seiza::catalog::TileCatalog::open(&star_path).ok()?;
            let found = seiza::prior::solve_with_prior(
                &stars,
                &catalog,
                None,
                &seiza::prior::SolvePrior {
                    wcs: None,
                    center: Some(center),
                    scale_arcsec_px: Some(scale),
                },
                &seiza::blind::BlindParams {
                    sip_order,
                    ..Default::default()
                },
                (width, height),
                &limits,
            )
            .ok()?;
            Some(kept(&found.solution.wcs, width, height, &found.solution))
        })();
        if let Some(solved) = near {
            return Ok(solved);
        }
    }

    let (min_scale, max_scale) = match hint.scale() {
        Some(scale) => (scale / SCALE_TOLERANCE, scale * SCALE_TOLERANCE),
        None => SOLVE_SCALES,
    };
    let solved = seiza::image_solve::solve_image(
        path,
        &seiza::image_solve::ImageSolveOptions {
            catalog_directory: catalogs,
            min_scale_arcsec_px: min_scale,
            max_scale_arcsec_px: max_scale,
            sip_order,
        },
        &limits,
    )
    .map_err(|error| error.to_string())?;
    // A header's own solution that no star confirmed may describe other
    // pixels: only a solve of these pixels places Gaia's stars on them.
    if solved.source == seiza::prior::SolveSource::HeaderUnchecked {
        return Err(
            "its stars matched no part of the sky, and its header's own solution could not be checked"
                .into(),
        );
    }
    Ok(kept(
        &solved.solution.wcs,
        solved.width,
        solved.height,
        &solved.solution,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_distance_file_tells_its_release_and_depth() {
        use seiza::catalog::{DistanceStar, StarDistanceCatalogBuilder};
        let folder = tempfile::tempdir().unwrap();
        let written = |name: &str, faintest: f32, credit: &str| {
            let path = folder.path().join(name);
            let mut catalog = StarDistanceCatalogBuilder::new(180, 2017.5, faintest, credit);
            catalog.add(DistanceStar {
                ra: 20.0,
                dec: 10.0,
                mag: 12.0,
                distance_pc: Some(500.0),
                hipparcos: false,
            });
            catalog.write_to(&path).unwrap();
            StarDistanceFile::read(&path).unwrap()
        };
        // The three files Seiza hosts under one name.
        let dr3 = written(
            "dr3.bin",
            16.0,
            "Gaia DR3 (ESA/Gaia/DPAC, CC BY-SA 3.0 IGO); distances from a paper",
        );
        assert_eq!(dr3.words(), "Gaia DR3 stars to magnitude 16");
        assert_eq!(dr3.stars, 1);
        let shallow = written("g13.bin", 13.0, "Gaia DR4 (ESA/Gaia/DPAC)");
        assert_eq!(shallow.words(), "Gaia DR4 stars to magnitude 13");
        let deep = written("g17.bin", 17.0, "Gaia DR4 (ESA/Gaia/DPAC)");
        assert_eq!(deep.words(), "Gaia DR4 stars to magnitude 17");
        // A file of another kind is not one.
        let other = folder.path().join("other.bin");
        std::fs::write(&other, b"not a catalog").unwrap();
        assert_eq!(StarDistanceFile::read(&other), None);
        // A scene matches stars as faint as a deeper file holds, and no
        // brighter than usual with a shallower one or none.
        let at = |name: &str| GaiaSource::At(folder.path().join(name));
        assert_eq!(
            StarDistanceFile::match_magnitude(&at("g17.bin"), 16.0),
            17.0
        );
        assert_eq!(
            StarDistanceFile::match_magnitude(&at("dr3.bin"), 16.0),
            16.0
        );
        assert_eq!(
            StarDistanceFile::match_magnitude(&at("g13.bin"), 16.0),
            16.0
        );
        assert_eq!(
            StarDistanceFile::match_magnitude(&at("other.bin"), 16.0),
            16.0
        );
    }

    #[test]
    fn chosen_filters_make_the_calibration_spectral_and_narrowband_renders_lines_equal() {
        use seiza_compose::spectral::SpectralWhite;
        // No filters: the stars' colors are fitted with no curves, and a
        // record of the defaults reads and writes as before.
        let plain = StackColorCalibration::default();
        assert!(plain.options().spectral.is_none());
        assert_eq!(
            serde_json::to_value(plain).unwrap(),
            serde_json::json!({
                "enabled": true, "neutralize_background": true, "white_reference": "solar"
            })
        );

        let chroma = StackColorCalibration {
            filters: CalibrationFilters::Chroma,
            sensor: CalibrationSensor::SonyImx455,
            ..StackColorCalibration::default()
        };
        let rgb = chroma.options().spectral.unwrap();
        assert_eq!(rgb.white, SpectralWhite::Star);
        assert_eq!(
            rgb.passbands[0].filter,
            seiza_compose::spectral::Curve::named("chroma-27041-red").unwrap()
        );
        // Luminance has no curve in the set: no spectral model for it.
        assert!(chroma
            .options_for([
                StackColorRole::Luminance,
                StackColorRole::Green,
                StackColorRole::Blue
            ])
            .spectral
            .is_none());

        let lines = chroma
            .options_for([
                StackColorRole::Sii,
                StackColorRole::Ha,
                StackColorRole::Oiii,
            ])
            .spectral
            .unwrap();
        assert_eq!(lines.white, SpectralWhite::EqualLineFlux);
        assert_eq!(lines.passbands[1].line_nm, Some(656.28));
        lines.validate().unwrap();

        // Red, green and blue through curves are carried into the space
        // the picture is in; narrowband lines are false color and never
        // are, and a calibration without curves has nothing to carry.
        let into = |settings: &StackColorCalibration, roles| {
            let mut options = settings.options_for(roles);
            in_space(&mut options, WorkingSpace::DisplayP3);
            options.spectral.and_then(|model| model.space)
        };
        let rgb_roles = [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ];
        assert_eq!(into(&chroma, rgb_roles), Some(WorkingSpace::DisplayP3));
        let line_roles = [
            StackColorRole::Sii,
            StackColorRole::Ha,
            StackColorRole::Oiii,
        ];
        assert_eq!(into(&chroma, line_roles), None);
        assert_eq!(into(&plain, rgb_roles), None);

        // Narrowband needs the filters.
        let unfiltered = StackColorCalibration {
            narrowband: true,
            ..StackColorCalibration::default()
        };
        assert!(unfiltered.validate().is_err());
        assert!(StackColorCalibration {
            narrowband: true,
            ..chroma
        }
        .validate()
        .is_ok());
    }

    /// LRGB filters of one maker and narrowband filters of another: each
    /// channel is predicted through its own filter. Narrowband filters
    /// alone are enough to calibrate the lines.
    #[test]
    fn lrgb_and_narrowband_filters_are_chosen_apart() {
        use seiza_compose::spectral::Curve;
        let mixed = StackColorCalibration {
            filters: CalibrationFilters::Antlia,
            narrowband_filters: Some(NarrowbandFilters::Chroma3Nm),
            sensor: CalibrationSensor::SonyImx571,
            ..StackColorCalibration::default()
        };
        assert_eq!(
            mixed.options().spectral.unwrap().passbands[0].filter,
            Curve::named("antlia-lrgb-v-pro-red").unwrap()
        );
        let lines = mixed
            .options_for([
                StackColorRole::Sii,
                StackColorRole::Ha,
                StackColorRole::Oiii,
            ])
            .spectral
            .unwrap();
        assert_eq!(
            lines.passbands[1].filter,
            Curve::named("chroma-27001-ha-3nm").unwrap()
        );
        // Unset, the narrowband filters are the LRGB maker's, as before.
        let antlia = StackColorCalibration {
            narrowband_filters: None,
            ..mixed
        };
        assert_eq!(antlia.line_filters(), Some(NarrowbandFilters::Antlia3NmPro));
        // Chroma's Sloan filters have no narrowband set; narrowband filters
        // chosen alone calibrate the lines.
        let sloan = StackColorCalibration {
            filters: CalibrationFilters::ChromaSloan,
            narrowband: true,
            ..antlia
        };
        assert!(sloan.validate().is_err());
        let only_lines = StackColorCalibration {
            filters: CalibrationFilters::None,
            narrowband_filters: Some(NarrowbandFilters::BaaderUltra3_5Nm),
            narrowband: true,
            ..antlia
        };
        assert!(only_lines.validate().is_ok());
        assert_eq!(
            serde_json::to_value(only_lines).unwrap()["narrowband_filters"],
            "baader_ultra_3_5nm"
        );
        // Narrowband filters chosen calibrate the lines without the old
        // switch; `none` calibrates none, whatever the switch says.
        let chosen = StackColorCalibration {
            narrowband_filters: Some(NarrowbandFilters::Chroma5Nm),
            narrowband: false,
            ..antlia
        };
        assert!(chosen.calibrates_lines());
        let off = StackColorCalibration {
            narrowband_filters: Some(NarrowbandFilters::NotCalibrated),
            narrowband: true,
            ..antlia
        };
        assert!(!off.calibrates_lines());
        assert_eq!(off.line_filters(), None);
        assert!(off.validate().is_ok());
        // Every width has a curve for each line.
        for filters in [
            NarrowbandFilters::Chroma3Nm,
            NarrowbandFilters::Chroma5Nm,
            NarrowbandFilters::Chroma8Nm,
            NarrowbandFilters::Antlia3NmPro,
            NarrowbandFilters::Antlia4_5NmEdge,
            NarrowbandFilters::AstronomikMaxFr6Nm,
            NarrowbandFilters::AstronomikMaxFr12Nm,
            NarrowbandFilters::BaaderUltra3_5Nm,
            NarrowbandFilters::BaaderCmos6_5Nm,
        ] {
            for role in [
                StackColorRole::Ha,
                StackColorRole::Oiii,
                StackColorRole::Sii,
            ] {
                let name = filters.curve(role).unwrap();
                assert!(Curve::named(name).is_some(), "{name}");
            }
        }
    }

    #[test]
    fn a_color_camera_s_pixels_are_its_passbands_without_filters() {
        use CalibrationSensor::{
            SonyImx294Color, SonyImx455Color, SonyImx533Color, SonyImx571Color, SonyImx585Color,
        };
        for (camera, sensor) in [
            ("ZWO ASI2600MC Pro", SonyImx571Color),
            ("ZWO ASI2600MC Duo", SonyImx571Color),
            ("QHY268C", SonyImx571Color),
            ("Poseidon-C Pro", SonyImx571Color),
            ("ZWO ASI6200MC Pro", SonyImx455Color),
            ("ZWO ASI585MC", SonyImx585Color),
            ("Uranus-C", SonyImx585Color),
            ("ZWO ASI533MC Pro", SonyImx533Color),
            ("Saturn-C SQR", SonyImx533Color),
            ("ZWO ASI294MC Pro", SonyImx294Color),
            ("Artemis-C Pro", SonyImx294Color),
        ] {
            assert_eq!(sensor_of_camera(camera), Some(sensor), "{camera}");
        }
        // No filter set: the camera's own pixels give the curves.
        let osc = StackColorCalibration::default().for_camera(Some("ZWO ASI2600MC Pro"));
        assert_eq!(osc.sensor, SonyImx571Color);
        assert!(osc.curves_unavailable().is_none());
        let model = osc.options().spectral.unwrap();
        model.validate().unwrap();
        let named = |passband: &seiza_compose::spectral::Passband, name: &str| {
            passband.sensor == seiza_compose::spectral::Curve::named(name).unwrap()
                && passband.filter == seiza_compose::spectral::Curve::named("uv-ir-cut").unwrap()
        };
        assert!(named(&model.passbands[0], "sony-imx571c-red"));
        assert!(named(&model.passbands[1], "sony-imx571c-green"));
        assert!(named(&model.passbands[2], "sony-imx571c-blue"));
        // A filter set chosen for a mono camera does not change a color one.
        let with_filters = StackColorCalibration {
            filters: CalibrationFilters::Chroma,
            ..osc
        };
        assert_eq!(with_filters.options().spectral, Some(model));
        // A mono camera without a filter set has no curves.
        let mono = StackColorCalibration::default().for_camera(Some("ZWO ASI2600MM Pro"));
        assert!(mono.options().spectral.is_none());
    }

    #[test]
    fn red_green_and_blue_without_filters_or_sensor_say_what_to_choose() {
        use CalibrationSensor::{SonyImx455, SonyImx571Color};
        let defaults = StackColorCalibration::default();
        assert!(defaults
            .rgb_curves_missing()
            .is_some_and(|why| why.contains("camera's sensor is not known")));
        // The ASI6200MM's sensor is known; only the filters are missing.
        let mono = defaults.for_camera(Some("ZWO ASI6200MM Pro"));
        assert_eq!(mono.sensor, SonyImx455);
        assert_eq!(
            mono.rgb_curves_missing(),
            Some("no LRGB filters are chosen; choose them under LRGB filters")
        );
        let chroma = StackColorCalibration {
            filters: CalibrationFilters::Chroma,
            ..mono
        };
        assert_eq!(chroma.rgb_curves_missing(), None);
        // A color camera's pixels are its own passbands: no filters needed.
        let color = StackColorCalibration {
            sensor: SonyImx571Color,
            ..defaults
        };
        assert_eq!(color.rgb_curves_missing(), None);
        // Filters without a known sensor give the sensor's reason.
        let unknown = StackColorCalibration {
            filters: CalibrationFilters::Chroma,
            ..defaults
        };
        assert_eq!(unknown.rgb_curves_missing(), unknown.curves_unavailable());
    }

    #[test]
    fn a_mono_camera_s_name_gives_its_sensor_and_auto_takes_it() {
        use CalibrationSensor::{Auto, SonyImx455, SonyImx571, SonyImx585};
        assert_eq!(sensor_of_camera("ZWO ASI2600MM Pro"), Some(SonyImx571));
        assert_eq!(sensor_of_camera("QHY268M"), Some(SonyImx571));
        assert_eq!(sensor_of_camera("Poseidon-M Pro"), Some(SonyImx571));
        assert_eq!(sensor_of_camera("ZWO ASI6200MM Pro"), Some(SonyImx455));
        assert_eq!(sensor_of_camera("Zeus-M Pro"), Some(SonyImx455));
        assert_eq!(sensor_of_camera("ZWO ASI585MM Pro"), Some(SonyImx585));
        assert_eq!(sensor_of_camera("Uranus-M"), Some(SonyImx585));
        assert_eq!(
            sensor_of_camera("ZWO ASI533MM Pro"),
            Some(CalibrationSensor::SonyImx533)
        );
        // A color camera named after its mono model, and an unknown one,
        // have no sensor here.
        assert_eq!(sensor_of_camera("Atik Apx26 Color"), None);
        assert_eq!(sensor_of_camera("Camera"), None);

        let chroma = StackColorCalibration {
            filters: CalibrationFilters::Chroma,
            ..StackColorCalibration::default()
        };
        assert_eq!(chroma.sensor, Auto);
        assert!(chroma.curves_unavailable().is_some());
        assert!(chroma.options().spectral.is_none());
        let resolved = chroma.for_camera(Some("ZWO ASI585MM Pro"));
        assert_eq!(resolved.sensor, SonyImx585);
        assert!(resolved.curves_unavailable().is_none());
        assert!(resolved.options().spectral.is_some());
        // A sensor a person chose stays.
        let chosen = StackColorCalibration {
            sensor: SonyImx455,
            ..chroma
        };
        assert_eq!(chosen.for_camera(Some("ZWO ASI585MM")).sensor, SonyImx455);
        // Sloan: i' red, r' green, g' blue.
        let sloan = StackColorCalibration {
            filters: CalibrationFilters::ChromaSloan,
            sensor: SonyImx571,
            ..StackColorCalibration::default()
        };
        let model = sloan.options().spectral.unwrap();
        assert_eq!(
            model.passbands[0].filter,
            seiza_compose::spectral::Curve::named("chroma-27058-sloan-i").unwrap()
        );
    }

    #[test]
    fn a_picture_without_sii_measures_oiii_twice_around_h_alpha() {
        use StackColorRole::{Ha, Oiii, Sii};
        assert_eq!(narrowband_roles(|_| true), Some([Sii, Ha, Oiii]));
        assert_eq!(narrowband_roles(|role| role != Sii), Some([Oiii, Ha, Oiii]));
        assert_eq!(narrowband_roles(|role| role != Oiii), Some([Sii, Ha, Sii]));
        assert_eq!(narrowband_roles(|role| role != Ha), None);
    }
    use crate::studio::StepRecord;

    fn response() -> WcsResponse {
        WcsResponse::tan(&seiza::Wcs {
            crval: (299.9, 22.72),
            crpix: (100.0, 80.0),
            cd: [[-2.5e-4, 0.0], [0.0, 2.5e-4]],
            sip: None,
        })
    }

    fn kept() -> KeptSolve {
        KeptSolve {
            wcs: response(),
            image_width: 200,
            image_height: 160,
            matched_stars: 120,
            rms_arcsec: 0.3,
            pixel_scale_arcsec_per_pixel: 0.9,
            of_stack: false,
            camera: None,
            capture_time: None,
        }
    }

    #[test]
    fn a_kept_solve_is_read_only_for_the_stack_it_was_made_for() {
        let folder = tempfile::tempdir().unwrap();
        let identity = stack_identity(&"a".repeat(64), 0, "r1");
        assert_eq!(read_solve::<KeptSolve>(folder.path(), &identity), None);
        // A server's solve says more than calibration reads; all of it is
        // kept in the file.
        let mut whole = serde_json::to_value(kept()).unwrap();
        whole["footprint"] = serde_json::json!([[299.0, 22.0]]);
        write_solve(folder.path(), &identity, &whole).unwrap();
        assert_eq!(
            read_solve::<KeptSolve>(folder.path(), &identity),
            Some(kept())
        );
        let text = std::fs::read_to_string(folder.path().join(SOLVE_FILE)).unwrap();
        assert!(text.contains("footprint"));
        // Another build of the stack, or another stack, has no solve here.
        let rebuilt = stack_identity(&"a".repeat(64), 0, "r2");
        assert_eq!(read_solve::<KeptSolve>(folder.path(), &rebuilt), None);
        let other = stack_identity(&"b".repeat(64), 0, "r1");
        assert_eq!(read_solve::<KeptSolve>(folder.path(), &other), None);
        // The solution a kept solve gives Seiza is the one written.
        let wcs = wcs_from_response(&kept().wcs);
        assert_eq!(wcs.crval, (299.9, 22.72));
        assert_eq!(wcs.cd[1][1], 2.5e-4);
    }

    #[test]
    fn a_picture_s_gaia_dr4_sky_cell_is_read_from_its_kept_solve() {
        let folder = tempfile::tempdir().unwrap();
        // Nothing prepared, then a stack with no plate solve: each says
        // what is missing.
        assert!(picture_dr4_cells(folder.path()).is_err());
        let record = serde_json::json!({
            "role": "red",
            "job_id": "c".repeat(64),
            "group_index": 2,
            "artifact_revision": "r7",
            "sky_orientation": {
                "convention": "source_frame",
                "version": 1,
                "source": "file",
                "output_width": 200,
                "output_height": 160,
                "source_to_output": AffineTransform::IDENTITY,
            },
        });
        std::fs::write(
            folder.path().join(SOURCES_FILE),
            serde_json::to_string(&[&record]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            picture_dr4_cells(folder.path()),
            Err("the sources have no plate solve of the first stack".to_string())
        );
        // With the solve kept, a picture three arcminutes across lies in
        // one sky cell: the cell of its center.
        let identity = FirstStack::read(folder.path()).unwrap().identity;
        write_solve(folder.path(), &identity, &kept()).unwrap();
        let cells = picture_dr4_cells(folder.path()).unwrap();
        let wcs = wcs_from_response(&kept().wcs);
        assert_eq!(
            cells,
            crate::gaia_photometry::dr4_cells(&wcs, 200, 160, None)
        );
        assert_eq!(cells.len(), 1, "{cells:?}");
        // A solve that records when the frame was taken asks for the cells
        // of that year, as the picture's calibration does. Near a cell
        // edge the margin for proper motion reaches the next cell.
        let at_an_edge = WcsResponse::tan(&seiza::Wcs {
            crval: (0.0, 0.075),
            crpix: (100.0, 80.0),
            cd: [[-1.0 / 3600.0, 0.0], [0.0, 1.0 / 3600.0]],
            sip: None,
        });
        let undated = KeptSolve {
            wcs: at_an_edge,
            ..kept()
        };
        write_solve(folder.path(), &identity, &undated).unwrap();
        let alone = picture_dr4_cells(folder.path()).unwrap();
        assert_eq!(alone.len(), 1, "{alone:?}");
        let dated = KeptSolve {
            capture_time: Some("2026-01-01T00:00:00".into()),
            ..undated
        };
        assert!((dated.observation_epoch().unwrap() - 2026.0).abs() < 0.01);
        write_solve(folder.path(), &identity, &dated).unwrap();
        let with_margin = picture_dr4_cells(folder.path()).unwrap();
        assert!(
            with_margin.len() > 1 && with_margin.contains(&alone[0]),
            "{with_margin:?}"
        );
    }

    #[test]
    fn the_first_stack_is_read_from_the_sources_folder() {
        let folder = tempfile::tempdir().unwrap();
        assert!(FirstStack::read(folder.path()).is_err());
        let record = serde_json::json!({
            "role": "red",
            "job_id": "c".repeat(64),
            "group_index": 2,
            "artifact_revision": "r7",
            "sky_orientation": {
                "convention": "source_frame",
                "version": 1,
                "source": "file",
                "output_width": 200,
                "output_height": 160,
                "source_to_output": AffineTransform::IDENTITY,
            },
        });
        std::fs::write(
            folder.path().join(SOURCES_FILE),
            serde_json::to_string(&[&record, &serde_json::json!({ "role": "green" })]).unwrap(),
        )
        .unwrap();
        let first = FirstStack::read(folder.path()).unwrap();
        assert_eq!(first.identity, format!("{}:2:r7", "c".repeat(64)));
        let layout = first.layout.unwrap();
        assert_eq!((layout.output_width, layout.output_height), (200, 160));
        assert!(!is_mosaic_source(&layout.source));
        // A stack built before layouts were recorded has none.
        let mut older = record.clone();
        older["sky_orientation"] = serde_json::Value::Null;
        assert_eq!(FirstStack::from_record(&older).unwrap().layout, None);
        assert!(FirstStack::from_record(&serde_json::json!({ "role": "red" })).is_err());
    }

    /// Three registered channels of one gray level, 200 by 160.
    fn registered() -> RegisteredChannels {
        RegisteredChannels::flat_for_tests(
            200,
            160,
            &[
                (StackColorRole::Red, 0.2),
                (StackColorRole::Green, 0.2),
                (StackColorRole::Blue, 0.2),
            ],
        )
    }

    fn layout(source: &str) -> Option<SkyLayout> {
        Some(SkyLayout {
            source: source.into(),
            output_width: 200,
            output_height: 160,
            source_to_output: AffineTransform::IDENTITY,
        })
    }

    #[test]
    fn a_picture_that_cannot_be_calibrated_says_why_and_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let nowhere = GaiaSource::At(folder.path().join("no-catalogs"));
        let document = crate::prepare::new_document(
            "test",
            &[
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
        )
        .unwrap();
        let identity = stack_identity(&"a".repeat(64), 0, "r1");
        let first = |layout| FirstStack {
            identity: identity.clone(),
            layout,
        };
        let why = |calibration: Calibration| match calibration {
            Calibration::Skipped { why } => why,
            other => panic!("{other:?}"),
        };
        let mut prepared = registered();
        let before = prepared.stacked(StackColorRole::Red).unwrap().data;

        // No sky layout, then no kept solve, for a mosaic as for a stack.
        let said = why(calibrate_colors(
            &mut prepared,
            &first(None),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains("no sky layout"), "{said}");
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout(MOSAIC_CANVAS)),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains("no plate solve"), "{said}");
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout("file")),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains("no plate solve"), "{said}");
        // When a try to solve this build of the stack failed, the reason
        // is given. A reason kept for another build is not.
        let other = stack_identity(&"b".repeat(64), 0, "r1");
        write_solve_failure(folder.path(), &other, "no stars were found").unwrap();
        assert_eq!(read_solve_failure(folder.path(), &identity), None);
        write_solve_failure(
            folder.path(),
            &identity,
            "the star catalog is not installed",
        )
        .unwrap();
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout("file")),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert_eq!(
            said,
            "the first stack was not plate solved: the star catalog is not installed"
        );

        // A mosaic's stack is its canvas, which a solve of the reference
        // frame does not cover. A solve of the stack itself is used: the
        // next thing missing is the catalog.
        write_solve(folder.path(), &identity, &kept()).unwrap();
        // A solve replaces the reason an earlier try failed.
        assert_eq!(read_solve_failure(folder.path(), &identity), None);
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout(MOSAIC_CANVAS)),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(
            said.contains("mosaic's stack has no plate solve of its own"),
            "{said}"
        );
        let of_stack = KeptSolve {
            of_stack: true,
            ..kept()
        };
        write_solve(folder.path(), &identity, &of_stack).unwrap();
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout(MOSAIC_CANVAS)),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains(GAIA_PHOTOMETRY_FILE), "{said}");
        // A solve of the stack is the stack's solution as it is; one of
        // the reference frame is carried through the layout.
        let moved = SkyLayout {
            source_to_output: AffineTransform {
                translation_x: 25.0,
                ..AffineTransform::IDENTITY
            },
            ..layout("file").unwrap()
        };
        assert_eq!(
            of_stack.on_stack(&moved).unwrap().crpix,
            wcs_from_response(&kept().wcs).crpix
        );
        let carried = kept().on_stack(&moved).unwrap();
        assert!((carried.crpix.0 - wcs_from_response(&kept().wcs).crpix.0 - 25.0).abs() < 1e-6);
        // A solve written before solves said what they are of reads as
        // one of the reference frame.
        let old: KeptSolve =
            serde_json::from_value(serde_json::json!({ "wcs": kept().wcs })).unwrap();
        assert!(!old.of_stack);
        assert!(serde_json::to_value(kept())
            .unwrap()
            .get("of_stack")
            .is_none());

        // A solve, and no catalog: the reason names the file and the place.
        write_solve(folder.path(), &identity, &kept()).unwrap();
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout("file")),
            folder.path(),
            &document,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains(GAIA_PHOTOMETRY_FILE), "{said}");
        assert!(said.contains("no-catalogs"), "{said}");
        assert_eq!(prepared.stacked(StackColorRole::Red).unwrap().data, before);

        // The step turned off asks for nothing, with or without a solve.
        let mut off = document.clone();
        let step = off
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == flow_operations::COLOR_CALIBRATION)
            .map(|step| step.id)
            .expect("the default flow calibrates colors");
        assert!(off.set_step_enabled(step, false));
        assert!(matches!(
            calibrate_colors(
                &mut prepared,
                &first(layout("file")),
                folder.path(),
                &off,
                &nowhere,
                &nowhere,
                WorkingSpace::DisplayP3,
            ),
            Calibration::NotAsked
        ));
        // So does a picture without red, green and blue.
        let mut narrow = RegisteredChannels::flat_for_tests(200, 160, &[(StackColorRole::Ha, 0.2)]);
        assert!(matches!(
            calibrate_colors(
                &mut narrow,
                &first(layout("file")),
                folder.path(),
                &document,
                &nowhere,
                &nowhere,
                WorkingSpace::DisplayP3,
            ),
            Calibration::NotAsked
        ));
        // Settings that cannot be read are a reason, not a default.
        let mut odd = document.clone();
        let record = StepRecord::new(StepKind::Operation {
            operation: flow_operations::COLOR_CALIBRATION.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings: serde_json::json!({ "enabled": "yes" }),
        });
        let _ = odd.remove_step(step);
        odd.insert_step(StageKind::Linear, 0, record).unwrap();
        let said = why(calibrate_colors(
            &mut prepared,
            &first(layout("file")),
            folder.path(),
            &odd,
            &nowhere,
            &nowhere,
            WorkingSpace::DisplayP3,
        ));
        assert!(said.contains("settings"), "{said}");
    }

    #[test]
    fn missing_catalogs_are_named_with_where_they_were_looked_for() {
        let folder = tempfile::tempdir().unwrap();
        let empty = GaiaSource::At(folder.path().to_path_buf());
        let error = empty.photometry().err().unwrap();
        assert!(error.contains(GAIA_PHOTOMETRY_FILE), "{error}");
        assert!(
            error.contains(&folder.path().display().to_string()),
            "{error}"
        );
        let listed = catalog_files(&empty);
        assert_eq!(listed.len(), 7);
        assert!(listed
            .iter()
            .all(|file| file.path.is_none() && file.bytes.is_none()));
        // A file in the folder is found, with its size.
        std::fs::write(folder.path().join(GAIA_PHOTOMETRY_FILE), b"not a catalog").unwrap();
        let listed = catalog_files(&empty);
        assert_eq!(listed[0].bytes, Some(13));
        // One that is not a catalog says it could not be read.
        let error = empty.photometry().err().unwrap();
        assert!(error.contains("could not be read"), "{error}");
        // A stack file is not solved without a star catalog.
        let error = solve_stack_file(
            Path::new("nothing.fits"),
            PointingHint::default(),
            Some(folder.path()),
        )
        .unwrap_err();
        assert!(error.contains("star catalog"), "{error}");
    }

    /// Solves a real stack file with this computer's catalogs. Run with
    /// `PSF_STUDIO_SOLVE_FILE=/path/to/stack.fits cargo test -p
    /// psf-studio-core --features calibration -- --ignored a_real_stack`.
    #[test]
    #[ignore = "needs a stack file and Seiza's catalogs on this computer"]
    fn a_real_stack_file_is_solved_with_the_installed_catalogs() {
        let Some(file) = std::env::var_os("PSF_STUDIO_SOLVE_FILE") else {
            return;
        };
        // `PSF_STUDIO_SOLVE_HINT=RA,DEC,SCALE` solves around a pointing.
        let hint = std::env::var("PSF_STUDIO_SOLVE_HINT")
            .ok()
            .map(|hint| {
                let numbers: Vec<f64> = hint
                    .split(',')
                    .filter_map(|number| number.trim().parse().ok())
                    .collect();
                PointingHint {
                    center: Some((numbers[0], numbers[1])),
                    scale_arcsec_per_pixel: Some(numbers[2]),
                }
            })
            .unwrap_or_default();
        let started = std::time::Instant::now();
        let solved = solve_stack_file(Path::new(&file), hint, None).unwrap();
        println!(
            "solved in {:.1} s: {} stars, {:.2} arcsec RMS, {:.3} arcsec per pixel, center {:?}, {} x {}",
            started.elapsed().as_secs_f64(),
            solved.matched_stars,
            solved.rms_arcsec,
            solved.pixel_scale_arcsec_per_pixel,
            solved.wcs.crval,
            solved.image_width,
            solved.image_height,
        );
        assert!(solved.matched_stars > 10);
    }

    #[test]
    fn a_solution_is_carried_through_a_layout_and_a_crop() {
        let wcs = wcs_from_response(&response());
        let same = carry_wcs(&wcs, AffineTransform::IDENTITY, None).unwrap();
        assert_eq!(same.crpix, wcs.crpix);
        // A crop moves the reference pixel by its corner.
        let cropped = carry_wcs(
            &wcs,
            AffineTransform::IDENTITY,
            Some(ReferenceRegion {
                x: 30,
                y: 20,
                width: 100,
                height: 100,
            }),
        )
        .unwrap();
        assert!((cropped.crpix.0 - (wcs.crpix.0 - 30.0)).abs() < 1e-9);
        assert!((cropped.crpix.1 - (wcs.crpix.1 - 20.0)).abs() < 1e-9);
    }

    /// A store calibrated through curves before they converted its colors is
    /// prepared again; any other store is current.
    #[test]
    fn a_store_from_before_the_conversion_is_in_camera_colors() {
        use StackColorRole::{Blue, Green, Red};
        let folder = tempfile::tempdir().unwrap();
        let picture = |settings: serde_json::Value| {
            let mut picture = crate::prepare::new_document("M 42", &[Red, Green, Blue]).unwrap();
            let step = picture
                .stage(StageKind::Linear)
                .steps
                .iter()
                .find(|step| step.kind.name() == flow_operations::COLOR_CALIBRATION)
                .map(|step| step.id)
                .unwrap();
            assert!(picture.set_step_settings(step, settings));
            picture
        };
        let old =
            serde_json::json!({ "calibration": { "status": "done", "gains": [1.1, 1.0, 0.9] } });
        let outdated = |record: &serde_json::Value, picture: &Document| {
            prepared_in_camera_colors(record, picture, folder.path(), "first")
        };
        let chosen = serde_json::json!({ "filters": "chroma", "sensor": "sony_imx571" });
        let curves = picture(chosen.clone());
        assert!(outdated(&old, &curves));
        // Without curves, the colors stay the camera's either way.
        assert!(!outdated(&old, &picture(serde_json::json!({}))));
        let mut off = chosen;
        off["enabled"] = false.into();
        assert!(!outdated(&old, &picture(off)));
        // An automatic sensor is the one of the kept solve's camera.
        let automatic = picture(serde_json::json!({ "filters": "chroma" }));
        assert!(!outdated(&old, &automatic));
        let solve = serde_json::json!({
            "wcs": {
                "crval": [10.0, 20.0], "crpix": [1.0, 1.0],
                "cd": [[-0.0003, 0.0], [0.0, 0.0003]],
                "ctype": ["RA---TAN", "DEC--TAN"], "cunit": ["deg", "deg"],
                "radesys": "ICRS", "equinox": 2000.0
            },
            "camera": "ZWO ASI2600MM Pro"
        });
        write_solve(folder.path(), "first", &solve).unwrap();
        assert!(outdated(&old, &automatic));
        // A store prepared since says what became of its colors.
        for (key, value) in [
            ("into", serde_json::json!({ "space": "rec2020" })),
            (
                "camera_channels",
                serde_json::json!("no LRGB filters are chosen"),
            ),
            ("status", serde_json::json!("skipped")),
        ] {
            let mut new = old.clone();
            new["calibration"][key] = value;
            assert!(!outdated(&new, &curves), "{key}");
        }
    }
}
