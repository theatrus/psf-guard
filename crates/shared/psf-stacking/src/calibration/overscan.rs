//! Overscan: which part of a raw frame is the optical area, and which part
//! measures the bias level of the frame it was read with.
//!
//! A camera that reads out overscan writes frames larger than its optical
//! area. Calibration and stacking trim every raw frame of such a readout to
//! the optical area and subtract the overscan level, through Seiza's
//! [`seiza_stacking::Overscan`]. Grid, Detail and the quality scans read
//! the whole file, so stored star positions and solves keep the file's own
//! coordinates; the viewer can hide the overscan when drawing a frame.
//!
//! The geometry comes from the rig's setting when it has one, else from the
//! frame's own `TRIMSEC`/`DATASEC` and `BIASSEC` cards. A rig's setting is
//! stored with the camera, frame size and binning it was made for, and it
//! applies to every frame from that camera at that size and binning, so
//! darks and bias frames taken without a telescope name are trimmed the
//! same way as the lights they calibrate.

use crate::frame_headers::FrameMeta;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, RwLock};

pub use seiza_stacking::{Overscan, OverscanLevel, SensorRegion};

/// One rig's overscan setting, with the sensor readout it describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RigOverscan {
    /// The rig's name when the setting was saved, to name it when no open
    /// catalog holds the rig.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The camera the frames name (`INSTRUME`), as the rig records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Raw frame width, overscan included.
    pub width: usize,
    /// Raw frame height, overscan included.
    pub height: usize,
    pub binning_x: i64,
    pub binning_y: i64,
    /// The optical area kept for calibration and stacking.
    pub image: SensorRegion,
    /// Regions whose level is subtracted; empty trims only.
    #[serde(default)]
    pub bias: Vec<SensorRegion>,
    #[serde(default)]
    pub level: OverscanLevel,
    /// The viewer draws only the optical area of this readout's frames.
    #[serde(default)]
    pub hide_in_viewer: bool,
}

impl RigOverscan {
    /// The geometry Seiza applies.
    pub fn geometry(&self) -> Overscan {
        Overscan {
            sensor_width: self.width,
            sensor_height: self.height,
            image: self.image,
            bias: self.bias.clone(),
            level: self.level,
        }
    }

    /// Whether `meta` is a frame of this readout: the same camera, raw size
    /// and binning.
    pub fn matches(&self, meta: &FrameMeta) -> bool {
        let camera = |value: Option<&str>| value.map(|text| text.trim().to_lowercase());
        let binning_x = meta.binning_x.unwrap_or(1);
        camera(self.camera.as_deref()) == camera(meta.camera.as_deref())
            && meta.width == Some(self.width as i64)
            && meta.height == Some(self.height as i64)
            && binning_x == self.binning_x
            && meta.binning_y.unwrap_or(binning_x) == self.binning_y
    }
}

/// Where a frame's overscan geometry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverscanSource {
    /// A rig's setting.
    Rig,
    /// The frame's `TRIMSEC`/`DATASEC` and `BIASSEC` cards.
    Headers,
}

/// A frame's overscan geometry and what the viewer does with it.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameOverscan {
    pub geometry: Overscan,
    pub source: OverscanSource,
    pub hide_in_viewer: bool,
}

static SETTINGS: LazyLock<RwLock<Arc<BTreeMap<String, RigOverscan>>>> =
    LazyLock::new(|| RwLock::new(Arc::new(BTreeMap::new())));

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Settings one test put in force for itself.
    static TEST_SETTINGS: std::cell::RefCell<Option<Arc<BTreeMap<String, RigOverscan>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Put each rig's overscan setting in force, by rig UUID.
pub fn configure(settings: BTreeMap<String, RigOverscan>) {
    *SETTINGS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(settings);
}

/// Put settings in force for the calling test's thread alone, or `None` to
/// go back to the process's.
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_settings(settings: Option<BTreeMap<String, RigOverscan>>) {
    TEST_SETTINGS.with(|slot| *slot.borrow_mut() = settings.map(Arc::new));
}

/// Every rig's overscan setting in force, by rig UUID.
pub fn settings() -> Arc<BTreeMap<String, RigOverscan>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(settings) = TEST_SETTINGS.with(|slot| slot.borrow().clone()) {
        return settings;
    }
    SETTINGS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The rig setting that applies to `meta`: the frame's own rig first, then
/// any rig with the same camera, size and binning.
pub fn rig_setting(meta: &FrameMeta) -> Option<RigOverscan> {
    let settings = settings();
    let own = super::rules::light_rig_uuid(meta);
    settings
        .get(&own)
        .filter(|setting| setting.matches(meta))
        .or_else(|| settings.values().find(|setting| setting.matches(meta)))
        .cloned()
}

/// The rig setting that applies to a recorded calibration frame, read from
/// its recorded camera, size and binning without opening the file.
pub fn rig_setting_for_frame(frame: &super::CalibrationFrame) -> Option<RigOverscan> {
    if frame.is_master {
        return None;
    }
    rig_setting(&FrameMeta {
        telescope: frame.telescope.clone(),
        camera: frame.camera.clone(),
        width: frame.width,
        height: frame.height,
        binning_x: frame.binning_x,
        binning_y: frame.binning_y,
        ..Default::default()
    })
}

/// The part of a frame the viewer draws, in the frame's pixels: the optical
/// area of a rig setting that hides overscan in the viewer. `None` draws
/// the whole frame.
pub fn viewer_area(
    camera: Option<&str>,
    width: u32,
    height: u32,
    binning: (i64, i64),
) -> Option<SensorRegion> {
    let setting = rig_setting(&FrameMeta {
        camera: camera.map(str::to_string),
        width: Some(i64::from(width)),
        height: Some(i64::from(height)),
        binning_x: Some(binning.0),
        binning_y: Some(binning.1),
        ..Default::default()
    })?;
    setting.hide_in_viewer.then_some(setting.image)
}

/// The overscan geometry for the frame at `path`, from one header read: the
/// rig's setting, else the frame's own section cards. `None` for a frame
/// with neither, and for a header that cannot be read.
pub fn for_path(path: &Path) -> Option<FrameOverscan> {
    read_with_overscan(path).1
}

/// Read a frame for matching and overscan correction in a single pass.
pub fn read_with_overscan(path: &Path) -> (FrameMeta, Option<FrameOverscan>) {
    let (meta, cards) = crate::frame_headers::read_meta_and_cards(path, path);
    let overscan = resolve(&meta, &cards);
    (meta, overscan)
}

fn resolve(meta: &FrameMeta, cards: &[(String, seiza_fits::HeaderValue)]) -> Option<FrameOverscan> {
    if !meta.readable {
        return None;
    }
    if let Some(setting) = rig_setting(meta) {
        return Some(FrameOverscan {
            geometry: setting.geometry(),
            source: OverscanSource::Rig,
            hide_in_viewer: setting.hide_in_viewer,
        });
    }
    let (width, height) = (meta.width?, meta.height?);
    match Overscan::from_headers(cards, width as usize, height as usize) {
        Ok(Some(geometry)) => Some(FrameOverscan {
            geometry,
            source: OverscanSource::Headers,
            hide_in_viewer: false,
        }),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(
                "ignoring the overscan sections in {}: {error}",
                meta.path.display()
            );
            None
        }
    }
}

/// The geometry calibration and stacking apply to the frame at `path`.
pub fn geometry_for_path(path: &Path) -> Option<Overscan> {
    for_path(path).map(|overscan| overscan.geometry)
}

/// Open a raw frame for calibration: [`crate::image_io::open_linear_frame`],
/// then trimmed and levelled as its overscan says. A frame with no overscan
/// geometry comes back as it was read.
pub fn open_calibration_frame(
    path: &Path,
) -> Result<seiza_stacking::FitsFrame, seiza_stacking::Error> {
    let mut frame = crate::image_io::open_linear_frame(path)?;
    if let Some(overscan) = geometry_for_path(path) {
        frame.apply_overscan(&overscan)?;
    }
    Ok(frame)
}

/// Open a raw calibration frame for measuring and grading: trimmed to its
/// optical area like [`open_calibration_frame`], with no level subtracted.
/// The frame then has the size of the masters built from it, and its
/// levels stay comparable with grades recorded before the setting.
pub fn open_trimmed_frame(path: &Path) -> Result<seiza_stacking::FitsFrame, seiza_stacking::Error> {
    let mut frame = crate::image_io::open_linear_frame(path)?;
    if let Some(mut overscan) = geometry_for_path(path) {
        overscan.bias.clear();
        frame.apply_overscan(&overscan)?;
    }
    Ok(frame)
}

/// A stable text for cache keys: what a master or stack built with
/// `overscan` depends on. Empty for none, so keys made before overscan
/// existed stay the same.
pub fn cache_key(overscan: Option<&Overscan>) -> String {
    overscan
        .map(|overscan| {
            format!(
                "overscan={}",
                serde_json::to_string(overscan).unwrap_or_default()
            )
        })
        .unwrap_or_default()
}

/// Check a rig's setting: every region inside the frame, no overscan
/// region over the optical area. The message explains what is wrong.
pub fn validate(setting: &RigOverscan) -> Result<(), String> {
    if setting.width == 0 || setting.height == 0 {
        return Err("The rig has no recorded frame size, so overscan cannot be set for it.".into());
    }
    if setting.bias.len() > MAX_BIAS_REGIONS {
        return Err(format!(
            "At most {MAX_BIAS_REGIONS} overscan regions can be set."
        ));
    }
    setting
        .geometry()
        .validate()
        .map_err(|error| error.to_string().replace("invalid image: ", ""))
}

/// The most overscan regions one rig may set: PixInsight's limit, and more
/// than any sensor reads out.
pub const MAX_BIAS_REGIONS: usize = 4;

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(camera: &str, width: i64, height: i64) -> FrameMeta {
        FrameMeta {
            camera: Some(camera.into()),
            telescope: Some("Scope".into()),
            width: Some(width),
            height: Some(height),
            binning_x: Some(1),
            binning_y: Some(1),
            readable: true,
            ..Default::default()
        }
    }

    fn setting(camera: &str) -> RigOverscan {
        RigOverscan {
            name: Some("Scope · QHY600".into()),
            camera: Some(camera.into()),
            width: 9600,
            height: 6422,
            binning_x: 1,
            binning_y: 1,
            image: SensorRegion {
                x: 24,
                y: 0,
                width: 9576,
                height: 6388,
            },
            bias: vec![SensorRegion {
                x: 0,
                y: 0,
                width: 20,
                height: 6388,
            }],
            level: OverscanLevel::Frame,
            hide_in_viewer: true,
        }
    }

    #[test]
    fn a_rig_setting_applies_to_every_frame_of_its_readout() {
        let mut settings = BTreeMap::new();
        settings.insert("other-rig".to_string(), setting("QHY600M"));
        set_test_settings(Some(settings));
        // A dark from the same camera without a telescope name.
        let mut dark = meta(" qhy600m ", 9600, 6422);
        dark.telescope = None;
        assert!(rig_setting(&dark).is_some());
        // Overscan off: another frame size.
        assert!(rig_setting(&meta("QHY600M", 9576, 6388)).is_none());
        // Another camera at the same size.
        assert!(rig_setting(&meta("QHY268M", 9600, 6422)).is_none());
        let mut binned = meta("QHY600M", 9600, 6422);
        binned.binning_x = Some(2);
        assert!(rig_setting(&binned).is_none());
        set_test_settings(None);
    }

    #[test]
    fn validation_explains_a_region_outside_the_frame() {
        let mut bad = setting("QHY600M");
        bad.image.width = 9600;
        let message = validate(&bad).unwrap_err();
        assert!(
            message.contains("does not fit a 9600x6422 sensor"),
            "{message}"
        );
        assert!(validate(&setting("QHY600M")).is_ok());
        let mut no_size = setting("QHY600M");
        no_size.width = 0;
        assert!(validate(&no_size).is_err());
    }

    /// A 12x8 raw frame from `camera`: columns 0..2 overscan at `level`,
    /// the rest `level + 100`, written with `headers` besides.
    fn write_raw(
        path: &Path,
        camera: &str,
        level: f32,
        headers: &[(&str, seiza_fits::HeaderValue)],
    ) {
        let data: Vec<f32> = (0..12 * 8)
            .map(|index| if index % 12 < 2 { level } else { level + 100.0 })
            .collect();
        let cards = vec![
            (
                "INSTRUME".to_string(),
                seiza_fits::HeaderValue::String(camera.into()),
            ),
            ("XBINNING".to_string(), seiza_fits::HeaderValue::Integer(1)),
            ("YBINNING".to_string(), seiza_fits::HeaderValue::Integer(1)),
        ];
        // Section cards are not carried by the processed-image writer, so
        // they go in as cards of their own.
        let extra: Vec<_> = headers
            .iter()
            .map(|(key, value)| seiza_fits::WriteHeaderCard::new(*key, value.clone()))
            .collect();
        seiza_stacking::write_processed_image_fits_f32(
            path,
            &seiza_stacking::LinearImage::new(12, 8, 1, data).unwrap(),
            &cards,
            &extra,
        )
        .unwrap();
    }

    fn small_setting(camera: &str) -> RigOverscan {
        RigOverscan {
            width: 12,
            height: 8,
            image: SensorRegion {
                x: 2,
                y: 0,
                width: 10,
                height: 8,
            },
            bias: vec![SensorRegion {
                x: 0,
                y: 0,
                width: 2,
                height: 8,
            }],
            ..setting(camera)
        }
    }

    #[test]
    fn a_calibration_read_trims_by_the_rig_setting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dark.fits");
        write_raw(&path, "QHY600M", 1000.0, &[]);
        set_test_settings(Some(BTreeMap::from([(
            "rig".to_string(),
            small_setting("QHY600M"),
        )])));
        let found = for_path(&path).unwrap();
        assert_eq!(found.source, OverscanSource::Rig);
        assert!(found.hide_in_viewer);
        let frame = open_calibration_frame(&path).unwrap();
        assert_eq!((frame.image.width, frame.image.height), (10, 8));
        assert!(frame.image.data.iter().all(|value| *value == 100.0));
        // Another camera's frame of the same size is read whole.
        let other = dir.path().join("other.fits");
        write_raw(&other, "ASI2600MM Pro", 1000.0, &[]);
        assert!(for_path(&other).is_none());
        assert_eq!(open_calibration_frame(&other).unwrap().image.width, 12);
        set_test_settings(None);
    }

    #[test]
    fn a_calibration_read_trims_by_the_frame_headers_without_a_setting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("light.fits");
        write_raw(
            &path,
            "QHY600M",
            500.0,
            &[
                (
                    "TRIMSEC",
                    seiza_fits::HeaderValue::String("[3:12,1:8]".into()),
                ),
                (
                    "BIASSEC",
                    seiza_fits::HeaderValue::String("[1:2,1:8]".into()),
                ),
            ],
        );
        set_test_settings(Some(BTreeMap::new()));
        let found = for_path(&path).unwrap();
        assert_eq!(found.source, OverscanSource::Headers);
        assert!(!found.hide_in_viewer);
        assert_eq!(found.geometry, small_setting("QHY600M").geometry());
        let frame = open_calibration_frame(&path).unwrap();
        assert_eq!(frame.image.width, 10);
        assert!(frame.image.data.iter().all(|value| *value == 100.0));
        set_test_settings(None);
    }

    #[test]
    fn the_viewer_area_follows_the_setting_in_force() {
        set_test_settings(Some(BTreeMap::from([(
            "rig".to_string(),
            small_setting("QHY600M"),
        )])));
        assert_eq!(
            viewer_area(Some("QHY600M"), 12, 8, (1, 1)),
            Some(small_setting("QHY600M").image)
        );
        assert_eq!(viewer_area(Some("QHY600M"), 10, 8, (1, 1)), None);
        let mut shown = small_setting("QHY600M");
        shown.hide_in_viewer = false;
        set_test_settings(Some(BTreeMap::from([("rig".to_string(), shown)])));
        assert_eq!(viewer_area(Some("QHY600M"), 12, 8, (1, 1)), None);
        set_test_settings(None);
    }

    #[test]
    fn cache_keys_change_only_with_overscan() {
        assert_eq!(cache_key(None), "");
        let geometry = setting("QHY600M").geometry();
        let mut changed = geometry.clone();
        changed.level = OverscanLevel::Row;
        assert_ne!(cache_key(Some(&geometry)), cache_key(Some(&changed)));
    }
}
