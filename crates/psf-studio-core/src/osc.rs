//! One-shot-color stacks as channel stacks.
//!
//! A color camera's stack is three planes on one grid. PSF Guard and PSF
//! Studio split it, after integration, into channel stacks that every later
//! step treats as a mono setup's: red, green and blue, or the two emission
//! lines a dual-band filter passes. Seiza does the split
//! (`seiza_compose::split_rgb` and `seiza_compose::unmix_lines`); this
//! module chooses the mode for a filter, keys the result, and writes each
//! channel as a stack file. See `docs/design/osc-processing.md`.

use crate::color::StackColorRole;
use anyhow::{bail, Context, Result};
use seiza_compose::{LineResponse, LineUnmixOptions, LineUnmixReport};
use seiza_fits::{HeaderValue, WriteHeaderCard};
use seiza_stacking::{FitsFrame, LinearImage};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The version of the channel stack files this module writes. It is part
/// of [`OscSplit::key`], so a change to what a file holds makes new files.
const FILES_VERSION: u32 = 1;

/// What the three planes of a one-shot-color stack are split into. It is
/// chosen per filter: a frame set's FILTER value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OscMode {
    /// Red, green and blue: no filter, or a broadband one.
    Rgb,
    /// H-alpha and OIII, through a dual-band filter.
    HaOiii,
    /// SII and OIII, through a dual-band filter that passes no H-alpha.
    SiiOiii,
}

impl OscMode {
    pub const ALL: [OscMode; 3] = [OscMode::Rgb, OscMode::HaOiii, OscMode::SiiOiii];

    /// The mode's name, as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            OscMode::Rgb => "RGB",
            OscMode::HaOiii => "Dual narrowband (H-alpha and OIII)",
            OscMode::SiiOiii => "Dual narrowband (SII and OIII)",
        }
    }

    /// What the mode gives, in a sentence.
    pub fn help(self) -> &'static str {
        match self {
            OscMode::Rgb => "Red, green and blue channel stacks, for a camera with no filter or a broadband one.",
            OscMode::HaOiii => "H-alpha and OIII channel stacks, separated from red, green and blue, for a dual-band filter such as the L-eXtreme.",
            OscMode::SiiOiii => "SII and OIII channel stacks, for a dual-band filter that passes SII and no H-alpha.",
        }
    }

    /// The mode as stored and as a file name carries it.
    pub fn as_str(self) -> &'static str {
        match self {
            OscMode::Rgb => "rgb",
            OscMode::HaOiii => "ha_oiii",
            OscMode::SiiOiii => "sii_oiii",
        }
    }

    /// The channels the mode gives, in the order they are made.
    pub fn roles(self) -> &'static [StackColorRole] {
        match self {
            OscMode::Rgb => &[
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
            OscMode::HaOiii => &[StackColorRole::Ha, StackColorRole::Oiii],
            OscMode::SiiOiii => &[StackColorRole::Sii, StackColorRole::Oiii],
        }
    }

    /// The response of a Sony IMX571 color sensor to each of the mode's
    /// lines, which a split uses unless it gives its own. Empty for RGB.
    pub fn default_responses(self) -> Vec<LineResponse> {
        match self {
            OscMode::Rgb => Vec::new(),
            OscMode::HaOiii => vec![LineResponse::IMX571_HA, LineResponse::IMX571_OIII],
            OscMode::SiiOiii => vec![LineResponse::IMX571_SII, LineResponse::IMX571_OIII],
        }
    }

    /// The mode a filter's name suggests: dual narrowband for a name that
    /// is a dual-band filter's, RGB for every other name and for none.
    pub fn for_filter(filter_name: &str) -> OscMode {
        let folded = filter_name.to_lowercase().replace('α', "a");
        let compact: String = folded
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .collect();
        let tokens: Vec<&str> = folded
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|token| !token.is_empty())
            .collect();
        let named = |names: &[&str]| names.iter().any(|name| compact.contains(name));
        let token = |names: &[&str]| names.iter().any(|name| tokens.contains(name));
        // Filters that pass SII and OIII and no H-alpha.
        if named(&["siioiii", "s2o3", "oiiisii", "o3s2"]) || token(&["c2", "d2", "soo"]) {
            return OscMode::SiiOiii;
        }
        if named(&[
            "lextreme",
            "lenhance",
            "lultimate",
            "alpt",
            "nbz",
            "dual",
            "duo",
            "dnb",
            "triband",
            "haoiii",
            "hao3",
            "oiiiha",
            "o3ha",
        ]) || token(&["c1", "d1", "hoo", "nb1", "triad"])
        {
            return OscMode::HaOiii;
        }
        OscMode::Rgb
    }
}

impl std::fmt::Display for OscMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for OscMode {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        OscMode::ALL
            .into_iter()
            .find(|mode| mode.as_str() == text)
            .with_context(|| format!("{text:?} is not rgb, ha_oiii or sii_oiii"))
    }
}

/// How one filter's one-shot-color stacks are split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OscSplit {
    pub mode: OscMode,
    /// The camera's response to each of the mode's lines, in the order of
    /// [`OscMode::roles`], for a camera whose color filters differ from an
    /// IMX571's. `None` uses [`OscMode::default_responses`]. Not read in
    /// RGB mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses: Option<Vec<LineResponse>>,
}

impl OscSplit {
    /// The split of `mode` with the built-in responses.
    pub fn of(mode: OscMode) -> Self {
        Self {
            mode,
            responses: None,
        }
    }

    /// The split a filter's name suggests.
    pub fn for_filter(filter_name: &str) -> Self {
        Self::of(OscMode::for_filter(filter_name))
    }

    /// The responses the split solves the lines with. Empty for RGB.
    pub fn line_responses(&self) -> Result<Vec<LineResponse>> {
        let defaults = self.mode.default_responses();
        match (&self.responses, self.mode) {
            (_, OscMode::Rgb) | (None, _) => Ok(defaults),
            (Some(own), _) if own.len() == defaults.len() => Ok(own.clone()),
            (Some(own), _) => bail!(
                "{} takes {} line responses, and {} were given",
                self.mode.label(),
                defaults.len(),
                own.len()
            ),
        }
    }

    /// What the channel stacks of a split are keyed by, beside the stack
    /// they come from: the mode, the responses, and the versions of the
    /// code that makes them. Two splits with one key give the same files.
    pub fn key(&self) -> String {
        let responses = self
            .line_responses()
            .unwrap_or_default()
            .iter()
            .map(|response| {
                format!(
                    "{:e},{:e},{:e}",
                    response.red, response.green, response.blue
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        format!(
            "osc-v{FILES_VERSION}|{}|{responses}|compose-{}",
            self.mode.as_str(),
            seiza_compose::OUTPUT_VERSION
        )
    }
}

/// One channel of a split one-shot-color stack.
pub struct OscChannel {
    pub role: StackColorRole,
    pub image: LinearImage,
}

/// The FILTER value a channel stack file carries, which
/// [`crate::color::classify_filter`] reads back as `role`.
pub fn filter_of(role: StackColorRole) -> &'static str {
    match role {
        StackColorRole::Luminance => "L",
        StackColorRole::Red => "R",
        StackColorRole::Green => "G",
        StackColorRole::Blue => "B",
        StackColorRole::Ha => "Ha",
        StackColorRole::Oiii => "OIII",
        StackColorRole::Sii => "SII",
    }
}

/// Splits a one-shot-color stack, as integrated, into the channels of
/// `split`'s mode. A line separation also returns Seiza's report: the
/// weights it used and the noise and sky levels it measured.
pub fn split_stack(
    image: &LinearImage,
    split: &OscSplit,
) -> Result<(Vec<OscChannel>, Option<LineUnmixReport>)> {
    if image.channels != 3 {
        bail!(
            "a one-shot-color stack has three planes, and this image has {}",
            image.channels
        );
    }
    let roles = split.mode.roles();
    let (images, report): (Vec<LinearImage>, _) = match split.mode {
        OscMode::Rgb => (seiza_compose::split_rgb(image)?.into(), None),
        OscMode::HaOiii | OscMode::SiiOiii => {
            let unmix = seiza_compose::unmix_lines(
                image,
                &split.line_responses()?,
                &LineUnmixOptions::default(),
            )?;
            (unmix.lines, Some(unmix.report))
        }
    };
    Ok((
        roles
            .iter()
            .zip(images)
            .map(|(role, image)| OscChannel { role: *role, image })
            .collect(),
        report,
    ))
}

/// How many planes the image in `path` has, from its header alone.
pub fn planes(path: &Path) -> Result<usize> {
    // A one-pixel window gives the image's planes from the header.
    let window = crate::image_io::read_window(path, 0, 0, 1, 1)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(window.planes)
}

/// Writes one channel of a split stack as a stack file at `path`, through
/// a partial file. The file keeps the stack's WCS and what its header says
/// of the observation, with the channel as its FILTER and without the
/// headers that describe a mosaic of color photosites.
pub fn write_channel(
    path: &Path,
    channel: &OscChannel,
    stack_headers: &[(String, HeaderValue)],
    split: &OscSplit,
) -> Result<()> {
    let headers: Vec<(String, HeaderValue)> = stack_headers
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "BAYERPAT" | "XBAYROFF" | "YBAYROFF"))
        .cloned()
        .collect();
    let cards = [
        WriteHeaderCard::new(
            "FILTER",
            HeaderValue::String(filter_of(channel.role).into()),
        ),
        WriteHeaderCard::new("OSCMODE", HeaderValue::String(split.mode.as_str().into()))
            .with_comment("split from a one-shot-color stack"),
    ];
    let name = path
        .file_name()
        .with_context(|| format!("{} is not a file's path", path.display()))?
        .to_string_lossy();
    let partial = path.with_file_name(format!(
        "{name}.{}.part.fits",
        crate::tools::temporary_tag()
    ));
    let written =
        seiza_stacking::write_processed_image_fits_f32(&partial, &channel.image, &headers, &cards)
            .map_err(anyhow::Error::from)
            .and_then(|()| std::fs::rename(&partial, path).map_err(anyhow::Error::from));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

/// Reads a one-shot-color stack through [`crate::image_io`] and checks it
/// has three planes.
pub fn open_stack(path: &Path) -> Result<FitsFrame> {
    let frame = crate::image_io::open_linear_frame(path)
        .with_context(|| format!("reading {}", path.display()))?;
    if frame.image.channels != 3 {
        bail!(
            "{} has {} plane(s); a one-shot-color stack has three",
            path.display(),
            frame.image.channels
        );
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_name_suggests_its_mode() {
        for name in [
            "L-eXtreme",
            "L-Extreme",
            "L-eNhance",
            "Optolong L-Ultimate 3nm",
            "ALP-T",
            "NBZ",
            "Dual Band",
            "DUO",
            "Ha-OIII",
            "HαOIII",
            "Askar C1",
            "TriBand",
        ] {
            assert_eq!(OscMode::for_filter(name), OscMode::HaOiii, "{name}");
        }
        for name in ["Askar C2", "SII-OIII", "S2O3", "D2"] {
            assert_eq!(OscMode::for_filter(name), OscMode::SiiOiii, "{name}");
        }
        for name in [
            "",
            "OSC",
            "NoFilter",
            "L-Pro",
            "UV/IR",
            "L",
            "Clear",
            "L-Quad Enhance",
        ] {
            assert_eq!(OscMode::for_filter(name), OscMode::Rgb, "{name}");
        }
    }

    #[test]
    fn a_mode_reads_back_from_its_text_and_json() {
        for mode in OscMode::ALL {
            assert_eq!(mode.as_str().parse::<OscMode>().unwrap(), mode);
            assert_eq!(
                serde_json::to_value(mode).unwrap(),
                serde_json::json!(mode.as_str())
            );
        }
        assert!("hoo".parse::<OscMode>().is_err());
    }

    #[test]
    fn the_key_follows_the_mode_and_the_responses() {
        let dual = OscSplit::of(OscMode::HaOiii);
        assert_ne!(dual.key(), OscSplit::of(OscMode::Rgb).key());
        assert_ne!(dual.key(), OscSplit::of(OscMode::SiiOiii).key());
        // The built-in responses given outright are the same split.
        let spelled = OscSplit {
            mode: OscMode::HaOiii,
            responses: Some(OscMode::HaOiii.default_responses()),
        };
        assert_eq!(dual.key(), spelled.key());
        let mut own = OscMode::HaOiii.default_responses();
        own[1].blue = 0.6;
        let changed = OscSplit {
            mode: OscMode::HaOiii,
            responses: Some(own),
        };
        assert_ne!(dual.key(), changed.key());
        // RGB reads no responses.
        let rgb = OscSplit {
            mode: OscMode::Rgb,
            responses: Some(OscMode::HaOiii.default_responses()),
        };
        assert_eq!(rgb.key(), OscSplit::of(OscMode::Rgb).key());
        let short = OscSplit {
            mode: OscMode::HaOiii,
            responses: Some(vec![LineResponse::IMX571_HA]),
        };
        assert!(short.line_responses().is_err());
    }

    /// A stack with a ramp of H-alpha across it and a ramp of OIII down
    /// it, as an IMX571 records them, over a sky with noise.
    fn dual_band_stack() -> LinearImage {
        let (width, height) = (48, 40);
        let (ha, oiii) = (LineResponse::IMX571_HA, LineResponse::IMX571_OIII);
        let mut state = 0x2545_f491_u32;
        let mut jitter = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            f64::from(state % 1300) / 100.0 - 6.5
        };
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let (h, o) = (40.0 * x as f64, 30.0 * y as f64);
                data.push((500.0 + h * ha.red + o * oiii.red + jitter()) as f32);
                data.push((700.0 + h * ha.green + o * oiii.green + jitter()) as f32);
                data.push((400.0 + h * ha.blue + o * oiii.blue + jitter()) as f32);
            }
        }
        LinearImage::new(width, height, 3, data).unwrap()
    }

    #[test]
    fn a_stack_splits_into_the_channels_of_its_mode() {
        let stack = dual_band_stack();
        let (rgb, report) = split_stack(&stack, &OscSplit::of(OscMode::Rgb)).unwrap();
        assert!(report.is_none());
        let roles: Vec<_> = rgb.iter().map(|channel| channel.role).collect();
        assert_eq!(roles, OscMode::Rgb.roles());
        assert_eq!(rgb[1].image.data[5], stack.data[5 * 3 + 1]);

        let (lines, report) = split_stack(&stack, &OscSplit::of(OscMode::HaOiii)).unwrap();
        assert_eq!(report.unwrap().weights.len(), 2);
        assert_eq!(lines[0].role, StackColorRole::Ha);
        assert_eq!(lines[1].role, StackColorRole::Oiii);
        // H-alpha rises across the stack and not down it; OIII the other
        // way round.
        let at = |image: &LinearImage, x: usize, y: usize| f64::from(image.data[y * 48 + x]);
        let ha = &lines[0].image;
        let oiii = &lines[1].image;
        assert!((at(ha, 40, 5) - at(ha, 8, 5) - 40.0 * 32.0).abs() < 20.0);
        assert!((at(ha, 8, 35) - at(ha, 8, 5)).abs() < 20.0);
        assert!((at(oiii, 8, 35) - at(oiii, 8, 5) - 30.0 * 30.0).abs() < 20.0);
        assert!((at(oiii, 40, 5) - at(oiii, 8, 5)).abs() < 20.0);

        let mono = LinearImage::new(2, 1, 1, vec![1.0, 2.0]).unwrap();
        assert!(split_stack(&mono, &OscSplit::of(OscMode::Rgb)).is_err());
    }

    #[test]
    fn a_channel_file_is_a_mono_stack_with_its_filter_and_no_bayer_headers() {
        let folder = tempfile::tempdir().unwrap();
        let stack = dual_band_stack();
        let split = OscSplit::of(OscMode::HaOiii);
        let (lines, _) = split_stack(&stack, &split).unwrap();
        let headers = vec![
            ("BAYERPAT".to_string(), HeaderValue::String("RGGB".into())),
            ("OBJECT".to_string(), HeaderValue::String("NGC 2238".into())),
            (
                "FILTER".to_string(),
                HeaderValue::String("L-eXtreme".into()),
            ),
        ];
        let path = folder.path().join("oiii.fits");
        write_channel(&path, &lines[1], &headers, &split).unwrap();
        assert_eq!(planes(&path).unwrap(), 1);
        let frame = crate::image_io::open_linear_frame(&path).unwrap();
        assert_eq!(frame.image.data, lines[1].image.data);
        let text = |key: &str| crate::image_io::header_text(&frame.headers, key);
        assert_eq!(text("FILTER"), Some("OIII"));
        assert_eq!(text("OBJECT"), Some("NGC 2238"));
        assert_eq!(text("OSCMODE"), Some("ha_oiii"));
        assert_eq!(text("BAYERPAT"), None);
        assert_eq!(
            crate::prepare::channel_of_file(&path).unwrap(),
            StackColorRole::Oiii
        );
        // No partial file is left beside it.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
