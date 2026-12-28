//! Per-frame FITS header extraction for the import pipeline.
//!
//! Only headers are read — never pixel data — so scanning thousands of frames
//! stays I/O bound. Field names follow N.I.N.A.'s FITS writer.

use crate::astrometry_headers::{parse_dec_deg, parse_longitude_deg, parse_ra_deg};
use seiza_fits::HeaderValue;
use std::path::{Path, PathBuf};

/// Everything import needs to know about one FITS file, straight from its
/// headers. All fields except `path` are optional: frames with missing
/// headers still import, they just group more coarsely.
///
/// Calibration health keeps it between passes, so a light's header is read
/// again only when its file changes.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FrameMeta {
    pub path: PathBuf,
    /// False when the FITS header could not be parsed at all; such frames are
    /// counted and skipped rather than imported as empty rows.
    pub readable: bool,
    /// IMAGETYP, uppercased ("LIGHT", "DARK", "FLAT", "BIAS", ...).
    pub image_type: Option<String>,
    /// The output of processing (an integration, or a calibrated or
    /// registered copy) rather than an acquisition: `class.kind` is not raw.
    pub processed: bool,
    /// What processing the frame has been through, and why we think so.
    pub class: crate::image_io::FrameClass,
    pub object: Option<String>,
    pub filter: Option<String>,
    /// DATE-OBS as epoch seconds (UTC).
    pub timestamp: Option<i64>,
    /// DATE-OBS original text, for the metadata JSON.
    pub date_obs: Option<String>,
    /// DATE-OBS only, never the local DATE-LOC fallback: the UTC instant
    /// pairing compares to the precision the writer recorded.
    pub date_obs_utc: Option<String>,
    /// DATE-LOC original text. N.I.N.A. directory templates use this local
    /// value for observing-night (`DATEMINUS12`) folders.
    pub date_local: Option<String>,
    pub exposure_s: Option<f64>,
    pub gain: Option<i64>,
    pub offset: Option<i64>,
    pub binning_x: Option<i64>,
    pub binning_y: Option<i64>,
    pub readout_mode: Option<i64>,
    /// The readout mode as a name ("High Gain Mode", "Extend Fullwell 2CMS")
    /// when the header spelled it that way. N.I.N.A. writes READOUTM as the
    /// mode's display name, so on those rigs `readout_mode` is never known
    /// and this is the only thing that tells two modes of one camera apart.
    pub readout_mode_name: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub channels: Option<i64>,
    pub bayer_pattern: Option<String>,
    pub bayer_x_offset: Option<i64>,
    pub bayer_y_offset: Option<i64>,
    /// Where the frame was meant to point: the imaged object's position
    /// (OBJCTRA and OBJCTDEC) when the header records both, otherwise the
    /// telescope's (RA and DEC). Import places and matches targets with it.
    pub ra_deg: Option<f64>,
    pub dec_deg: Option<f64>,
    pub telescope: Option<String>,
    pub camera: Option<String>,
    pub focal_length_mm: Option<f64>,
    /// FOCRATIO: the focal ratio N.I.N.A. writes from the telescope's
    /// settings.
    pub focal_ratio: Option<f64>,
    /// APTDIA: the aperture in millimetres, when the header records it.
    pub aperture_mm: Option<f64>,
    /// Arcseconds per pixel from the camera geometry (FOCALLEN, XPIXSZ and
    /// binning), as [`crate::astrometry_headers`] works it out.
    pub image_scale_arcsec: Option<f64>,
    /// SWCREATE: the capture software and its version, such as
    /// `N.I.N.A. 3.2.0.9001 (x64)`.
    pub software: Option<String>,
    pub camera_temp: Option<f64>,
    pub camera_target_temp: Option<f64>,
    pub focuser_position: Option<i64>,
    pub focuser_temp: Option<f64>,
    pub rotator_position: Option<f64>,
    pub pier_side: Option<String>,
    pub airmass: Option<f64>,
    /// SITELONG: the site's longitude in degrees, east positive, as the
    /// N.I.N.A. profile records it. Calibration splits a rig's nights at
    /// its site's local noon ([`crate::calibration::night`]).
    pub site_longitude: Option<f64>,
    /// SITELAT, in degrees. Only read to tell an unset profile (0°, 0°)
    /// from a real site.
    pub site_latitude: Option<f64>,
}

impl FrameMeta {
    /// The f-number: the header's focal ratio, else focal length over
    /// aperture when both are known.
    pub fn f_number(&self) -> Option<f64> {
        self.focal_ratio.or_else(|| {
            let focal_length = self.focal_length_mm?;
            let aperture = self.aperture_mm?;
            Some(focal_length / aperture)
        })
    }

    /// True when the frame should be imported as an acquired light frame.
    /// Calibration frames (dark/flat/bias) have no place in a scheduler DB,
    /// and neither does a master or a stack, whatever its IMAGETYP says.
    /// A missing IMAGETYP is otherwise treated as a light: plenty of
    /// processed archives strip it, and lights are what people point the
    /// importer at.
    pub fn is_light(&self) -> bool {
        // "TWILIGHT FLAT" contains "LIGHT", but is still a calibration frame.
        if crate::calibration::kind_from_meta(self).is_some()
            || self.class.kind == crate::image_io::FrameKind::Integration
        {
            return false;
        }
        match &self.image_type {
            None => true,
            Some(t) => t.contains("LIGHT"),
        }
    }

    pub fn basename(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Read one frame's headers. Unreadable files yield a `FrameMeta` with only
/// `path` set (the caller decides whether to skip or report them).
pub fn read_frame_meta(path: &Path) -> FrameMeta {
    read_frame_meta_named(path, path)
}

/// [`read_frame_meta`] for a file whose own path does not name its container,
/// such as the temporary a remote upload streams into. `declared` picks the
/// decoder; `path` supplies the bytes.
pub fn read_frame_meta_named(path: &Path, declared: &Path) -> FrameMeta {
    read_meta_and_cards(path, declared).0
}

/// Keep the original cards for calibration without reopening the frame.
pub(crate) fn read_meta_and_cards(
    path: &Path,
    declared: &Path,
) -> (FrameMeta, Vec<(String, HeaderValue)>) {
    let mut meta = FrameMeta {
        path: path.to_path_buf(),
        ..Default::default()
    };
    let Ok(header) =
        seiza_image_io::read_header_as(path, seiza_image_io::Format::astronomy(declared))
    else {
        return (meta, Vec::new());
    };
    meta.readable = true;
    meta.class = crate::image_io::classify_frame(path, declared, &header);
    meta.processed = meta.class.kind != crate::image_io::FrameKind::Raw;
    let headers = header.cards;

    let find = |names: &[&str]| -> Option<&HeaderValue> {
        names.iter().find_map(|wanted| {
            headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value)
        })
    };
    let text = |names: &[&str]| -> Option<String> {
        find(names)
            .and_then(value_text)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    // A header that parses to NaN or an infinity is a header that did not
    // record anything, and is read as absent rather than as a reading.
    // Matching treats an absent value as "cannot rule anything out"; a
    // non-finite one left in place would compare false against everything, or
    // — once the comparison moved to a crate that reads non-finite as unknown
    // — against nothing, which silently paired a light of no known
    // temperature with a dark of any temperature at all.
    let f64_of = |names: &[&str]| {
        find(names)
            .and_then(HeaderValue::as_f64)
            .filter(|value| value.is_finite())
    };
    let i64_of = |names: &[&str]| {
        find(names).and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
        })
    };
    let coordinate = |names: &[&str], parse: fn(&str) -> Option<f64>| -> Option<f64> {
        names.iter().find_map(|wanted| {
            let value = find(&[*wanted])?;
            match value {
                HeaderValue::Integer(v) => parse(&v.to_string()),
                HeaderValue::Float(v) => parse(&v.to_string()),
                HeaderValue::String(v) | HeaderValue::Raw(v) => parse(v),
                HeaderValue::Logical(_) => None,
            }
        })
    };

    // A master written by `seiza master` before Seiza 0.48.2 records its
    // kind only in SEIZAMST (BIAS, DARK or FLAT), with no IMAGETYP.
    meta.image_type = text(&["IMAGETYP", "FRAME"])
        .or_else(|| text(&["SEIZAMST"]).map(|kind| format!("MASTER {kind}")))
        .map(|t| t.to_uppercase());
    meta.object = text(&["OBJECT"]);
    meta.filter = text(&["FILTER", "FILTERNAME"]);
    meta.date_obs = text(&["DATE-OBS", "DATE-LOC"]);
    meta.date_local = text(&["DATE-LOC"]);
    meta.date_obs_utc = text(&["DATE-OBS"]);
    // A header with no date text a scan can read may still carry the start
    // as a Modified Julian Date, as some capture and stacking software
    // writes it.
    meta.timestamp = meta
        .date_obs
        .as_deref()
        .and_then(parse_fits_datetime)
        .or_else(|| f64_of(&["MJD-OBS"]).and_then(mjd_to_unix));
    meta.exposure_s = f64_of(&["EXPTIME", "EXPOSURE"]).filter(|v| *v > 0.0);
    meta.gain = i64_of(&["GAIN"]);
    meta.offset = i64_of(&["OFFSET"]);
    meta.binning_x = i64_of(&["XBINNING"]).filter(|v| *v > 0);
    meta.binning_y = i64_of(&["YBINNING"]).filter(|v| *v > 0);
    // N.I.N.A. writes READOUTM as the mode's display *name*; only a numeric
    // value can round-trip into TS's integer column. The name is kept
    // alongside so calibration matching can still tell modes apart.
    let readout_keys = ["READOUTM", "READOUT", "READMODE"];
    meta.readout_mode = i64_of(&readout_keys);
    meta.readout_mode_name = text(&readout_keys).filter(|name| name.parse::<f64>().is_err());
    meta.width = i64_of(&["NAXIS1"]).filter(|v| *v > 0);
    meta.height = i64_of(&["NAXIS2"]).filter(|v| *v > 0);
    meta.channels = i64_of(&["NAXIS3"]).filter(|v| *v > 0).or(Some(1));
    // However the pattern is written ('RGGB', 'rg gb', RGGB without quotes),
    // under BAYERPAT or COLORTYP, it is kept in one form.
    meta.bayer_pattern = seiza_fits::BAYER_KEYWORDS
        .iter()
        .find_map(|keyword| seiza_fits::BayerPattern::parse(&text(&[keyword])?))
        .map(|pattern| pattern.as_str().to_string());
    meta.bayer_x_offset = i64_of(&["XBAYROFF"]);
    meta.bayer_y_offset = i64_of(&["YBAYROFF"]);
    // N.I.N.A. writes the target's position as OBJCTRA and OBJCTDEC and the
    // mount's reported position as RA and DEC. A mount that is centered by
    // offset rather than synced, as on many hosted rigs, can report a
    // position a degree or more from the sky its frames show, so the
    // target's position is used whenever the header records both halves.
    let object = coordinate(&["OBJCTRA", "OBJRA"], parse_ra_deg)
        .zip(coordinate(&["OBJCTDEC", "OBJDEC"], parse_dec_deg));
    (meta.ra_deg, meta.dec_deg) = match object {
        Some((ra, dec)) => (Some(ra), Some(dec)),
        None => (
            coordinate(&["RA", "OBJCTRA", "OBJRA", "TELRA"], parse_ra_deg),
            coordinate(&["DEC", "OBJCTDEC", "OBJDEC", "TELDEC"], parse_dec_deg),
        ),
    };
    meta.telescope = text(&["TELESCOP"]);
    meta.camera = text(&["INSTRUME"]);
    meta.focal_length_mm = f64_of(&["FOCALLEN", "FOCAL"]).filter(|v| *v > 0.0);
    meta.focal_ratio = f64_of(&["FOCRATIO", "FRATIO"]).filter(|v| *v > 0.0);
    meta.aperture_mm = f64_of(&["APTDIA", "APERTURE"]).filter(|v| *v > 0.0);
    meta.image_scale_arcsec =
        crate::astrometry_headers::FitsAstrometryHeaders::camera_geometry_scale_arcsec(&headers);
    meta.software = text(&["SWCREATE"]);
    meta.camera_temp = f64_of(&["CCD-TEMP", "CCDTEMP"]);
    meta.camera_target_temp = f64_of(&["SET-TEMP", "SETTEMP"]);
    meta.focuser_position = i64_of(&["FOCPOS", "FOCUSPOS"]);
    meta.focuser_temp = f64_of(&["FOCTEMP", "FOCUSTEM"]);
    meta.rotator_position = f64_of(&["ROTATANG", "ROTATOR"]);
    meta.pier_side = text(&["PIERSIDE"]);
    meta.airmass = f64_of(&["AIRMASS"]).filter(|v| *v >= 1.0);
    meta.site_latitude = coordinate(&["SITELAT", "LAT-OBS", "OBSGEO-B"], parse_dec_deg);
    meta.site_longitude = coordinate(
        &["SITELONG", "SITELON", "LONG-OBS", "OBSGEO-L"],
        parse_longitude_deg,
    );
    (meta, headers)
}

fn value_text(value: &HeaderValue) -> Option<&str> {
    match value {
        HeaderValue::String(v) | HeaderValue::Raw(v) => Some(v.trim()),
        _ => None,
    }
}

/// Parse a FITS DATE-OBS style timestamp into epoch seconds (assumed UTC, as
/// N.I.N.A. writes DATE-OBS).
pub fn parse_fits_datetime(s: &str) -> Option<i64> {
    let s = s.trim();
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, format) {
            return Some(dt.and_utc().timestamp());
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp());
    }
    None
}

/// Epoch seconds of a Modified Julian Date (MJD-OBS), to the second.
fn mjd_to_unix(mjd: f64) -> Option<i64> {
    const UNIX_EPOCH_MJD: f64 = 40_587.0;
    (mjd.is_finite() && mjd > 0.0).then(|| ((mjd - UNIX_EPOCH_MJD) * 86_400.0).round() as i64)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn light_frame_detection() {
        let mut meta = FrameMeta::default();
        assert!(meta.is_light(), "missing IMAGETYP treated as light");
        meta.image_type = Some("LIGHT FRAME".into());
        assert!(meta.is_light());
        meta.image_type = Some("LIGHT".into());
        assert!(meta.is_light());
        for cal in [
            "DARK",
            "FLAT",
            "BIAS",
            "DARK FRAME",
            "TWILIGHT FLAT",
            "TWILIGHT FLAT FRAME",
            "MASTER TWILIGHT FLAT",
            "TWILIGHT DARK FLAT",
        ] {
            meta.image_type = Some(cal.into());
            assert!(!meta.is_light(), "{cal} must not import");
        }
    }

    pub use crate::test_support::write_fits;

    #[test]
    fn a_bayer_pattern_is_kept_in_one_form_however_it_is_written() {
        let dir = tempfile::tempdir().unwrap();
        for (cards, pattern) in [
            (&["BAYERPAT= 'RGGB'"][..], Some("RGGB")),
            (&["BAYERPAT= 'rg gb'"][..], Some("RGGB")),
            (&["COLORTYP= 'BGGR'"][..], Some("BGGR")),
            (&["BAYERPAT= 'none'", "COLORTYP= 'GRBG'"][..], Some("GRBG")),
            (&["COLORTYP= 'MONO'"][..], None),
        ] {
            let path = dir.path().join("frame.fits");
            write_fits(&path, cards);
            assert_eq!(
                read_frame_meta(&path).bayer_pattern.as_deref(),
                pattern,
                "{cards:?}"
            );
        }
    }

    #[test]
    fn twilight_flat_header_is_calibration_not_light() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sky-flat.fits");
        write_fits(&path, &["IMAGETYP= 'Twilight Flat'"]);
        let meta = read_frame_meta(&path);
        assert!(meta.readable);
        assert_eq!(
            crate::calibration::kind_from_meta(&meta),
            Some(crate::calibration::CalibrationKind::Flat)
        );
        assert!(!meta.is_light());
    }

    /// Seiza masters written before Seiza 0.48.2 record their kind only in
    /// SEIZAMST. They were imported as lights with no target (theatrus/seiza
    /// issue 394); they are calibration masters.
    #[test]
    fn a_seiza_master_without_imagetyp_is_calibration_not_a_light() {
        use crate::calibration::{kind_from_meta, CalibrationKind};
        let temp = tempfile::tempdir().unwrap();
        for (kind, expected) in [
            ("BIAS", CalibrationKind::Bias),
            ("DARK", CalibrationKind::Dark),
            ("FLAT", CalibrationKind::Flat),
        ] {
            let path = temp.path().join(format!("master-{kind}.fits"));
            write_fits(
                &path,
                &[
                    &format!("SEIZAMST= '{kind}'"),
                    "NCOMBINE=                   20",
                    "DARKSUB =                    T",
                ],
            );
            let meta = read_frame_meta(&path);
            assert!(meta.readable);
            assert_eq!(
                meta.image_type.as_deref(),
                Some(format!("MASTER {kind}").as_str())
            );
            assert_eq!(kind_from_meta(&meta), Some(expected), "{kind}");
            assert!(!meta.is_light(), "{kind}");
            assert!(meta.processed, "{kind} is recorded as a master");
        }
    }

    /// A master or a stack is never a light, even one that calls itself one.
    #[test]
    fn an_integration_is_never_a_light() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("masterLight.fits");
        write_fits(
            &path,
            &["IMAGETYP= 'Master Light'", "NCOMBINE=                   40"],
        );
        let meta = read_frame_meta(&path);
        assert_eq!(meta.class.kind, crate::image_io::FrameKind::Integration);
        assert!(!meta.is_light());

        // A raw light with no IMAGETYP is still a light, and so is one that
        // counts itself as one combined frame.
        for cards in [
            &["OBJECT  = 'M31'"][..],
            &["OBJECT  = 'M31'", "NCOMBINE=                    1"][..],
        ] {
            let raw = temp.path().join("raw.fits");
            write_fits(&raw, cards);
            let meta = read_frame_meta(&raw);
            assert!(meta.is_light(), "{cards:?}");
        }
    }

    #[test]
    fn a_named_readout_mode_is_kept_as_a_name() {
        // N.I.N.A. writes the mode's display name. The integer stays unknown
        // (nothing to put in the Target Scheduler column) but the name
        // survives so calibration matching can still separate modes.
        let temp = tempfile::tempdir().unwrap();
        let named = temp.path().join("named.fits");
        write_fits(
            &named,
            &["READOUTM= 'Extend Fullwell 2CMS' / Sensor readout mode"],
        );
        let meta = read_frame_meta(&named);
        assert_eq!(meta.readout_mode, None);
        assert_eq!(
            meta.readout_mode_name.as_deref(),
            Some("Extend Fullwell 2CMS")
        );

        // A numeric mode is an integer and nothing else: a number is not a
        // name, and recording it as one would make "3" fail to match 3.
        let numeric = temp.path().join("numeric.fits");
        write_fits(&numeric, &["READOUTM=                    3"]);
        let meta = read_frame_meta(&numeric);
        assert_eq!(meta.readout_mode, Some(3));
        assert_eq!(meta.readout_mode_name, None);

        let quoted = temp.path().join("quoted.fits");
        write_fits(&quoted, &["READOUTM= '3'"]);
        let meta = read_frame_meta(&quoted);
        assert_eq!(
            meta.readout_mode_name, None,
            "a quoted number is still no name"
        );
    }

    #[test]
    fn a_frame_points_at_its_object_rather_than_where_the_mount_says() {
        let temp = tempfile::tempdir().unwrap();
        // The mount reports a place 1.7 degrees from the target it was
        // centered on by offset; the frame belongs to the target.
        let offset = temp.path().join("offset.fits");
        write_fits(
            &offset,
            &[
                "RA      =     110.644970000000 / [deg] RA of telescope",
                "DEC     =     14.0891100000000 / [deg] Declination of telescope",
                "OBJCTRA = '07 29 02'           / [H M S] RA of imaged object",
                "OBJCTDEC= '+13 14 48'          / [D M S] Declination of imaged object",
            ],
        );
        let meta = read_frame_meta(&offset);
        assert!(
            (meta.ra_deg.unwrap() - 112.258_333).abs() < 1e-5,
            "{meta:?}"
        );
        assert!(
            (meta.dec_deg.unwrap() - 13.246_667).abs() < 1e-5,
            "{meta:?}"
        );

        // Without both halves of the object's position, the telescope's is
        // used whole rather than mixed with half of the object's.
        let half = temp.path().join("half.fits");
        write_fits(
            &half,
            &[
                "RA      =     110.644970000000",
                "DEC     =     14.0891100000000",
                "OBJCTRA = '07 29 02'",
            ],
        );
        let meta = read_frame_meta(&half);
        assert_eq!(
            (meta.ra_deg, meta.dec_deg),
            (Some(110.64497), Some(14.08911))
        );

        let telescope_only = temp.path().join("telescope.fits");
        write_fits(&telescope_only, &["RA      = 83.82", "DEC     = -5.39"]);
        let meta = read_frame_meta(&telescope_only);
        assert_eq!((meta.ra_deg, meta.dec_deg), (Some(83.82), Some(-5.39)));
    }

    #[test]
    fn parses_nina_timestamps() {
        // N.I.N.A. writes 7 fractional digits and no zone designator.
        assert!(parse_fits_datetime("2026-07-01T05:40:25.6971960").is_some());
        assert!(parse_fits_datetime("2024-01-15T22:00:00Z").is_some());
        assert!(parse_fits_datetime("not a date").is_none());
        // Some software writes a space between the date and the time.
        assert_eq!(
            parse_fits_datetime("2024-01-15 22:00:00"),
            parse_fits_datetime("2024-01-15T22:00:00")
        );
        // A date alone is no capture time.
        assert!(parse_fits_datetime("2024-01-15").is_none());
    }

    #[test]
    fn a_header_without_a_date_text_is_dated_by_mjd_obs() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("master.fits");
        write_fits(
            &path,
            &["IMAGETYP= 'DARK'", "MJD-OBS =     60324.9166666667"],
        );
        let meta = read_frame_meta(&path);
        assert_eq!(meta.timestamp, parse_fits_datetime("2024-01-15T22:00:00"));
    }
}
