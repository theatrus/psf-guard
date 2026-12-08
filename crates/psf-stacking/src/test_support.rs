//! What tests share: synthetic frames, and settings put in force for one
//! test. Built for this crate's tests and, with the `test-support` feature,
//! for the tests of the programs that build on it.

use crate::calibration::rules::{self, RuleBook, RuleValues};
use std::io::Write as _;
use std::path::Path;

/// Serializes the tests that change the process-wide external-master
/// policy, which every selection in the process reads.
pub static POLICY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Put settings in force for one test, on its own thread only, and the
/// process's back after it. Tests running beside it never see them.
pub struct RulesInForce;

/// Settings by key.
pub type Pairs<'a> = [(&'a str, serde_json::Value)];

impl RulesInForce {
    pub fn global(values: &[(&str, serde_json::Value)]) -> Self {
        Self::with(values, &[])
    }

    pub fn with(global: &[(&str, serde_json::Value)], rigs: &[(&str, &str, &Pairs<'_>)]) -> Self {
        let layer = |pairs: &[(&str, serde_json::Value)]| -> RuleValues {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect()
        };
        rules::set_test_rule_book(Some(RuleBook::new(
            layer(global),
            rigs.iter()
                .map(|(uuid, name, values)| {
                    (
                        uuid.to_string(),
                        rules::RigLayer {
                            name: Some(name.to_string()),
                            values: layer(values),
                        },
                    )
                })
                .collect(),
        )));
        Self
    }
}

impl Drop for RulesInForce {
    fn drop(&mut self) {
        rules::set_test_rule_book(None);
    }
}

/// A deterministic, roughly normal number for pixel `(x, y)` of frame
/// `seed`: unit spread, never beyond about 3.5.
pub fn noise(x: usize, y: usize, seed: u64) -> f64 {
    let mut state = seed
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(((y as u64) << 32) | x as u64);
    let mut sum = 0.0;
    for _ in 0..4 {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        sum += (z >> 11) as f64 / (1u64 << 53) as f64;
    }
    (sum - 2.0) * 3f64.sqrt()
}

/// An unsigned 16-bit FITS frame from one rig: camera `Camera` on
/// `Scope`, gain 100, offset 20, -10 °C, filter Ha. Darks and lights are
/// 300 s, flats 2 s, bias 0 s.
pub fn write_frame(
    path: &Path,
    kind: &str,
    size: (usize, usize),
    captured: &str,
    pixel: impl Fn(usize, usize) -> f64,
) {
    write_frame_with(path, kind, size, captured, &[], pixel);
}

/// [`write_frame`] with more header cards, each a whole card's text.
pub fn write_frame_with(
    path: &Path,
    kind: &str,
    (width, height): (usize, usize),
    captured: &str,
    extra: &[&str],
    pixel: impl Fn(usize, usize) -> f64,
) {
    let exposure = match kind {
        "BIAS" => 0.0,
        "FLAT" | "DARKFLAT" => 2.0,
        _ => 300.0,
    };
    let cards = [
        "SIMPLE  =                    T".to_string(),
        "BITPIX  =                   16".to_string(),
        "NAXIS   =                    2".to_string(),
        format!("NAXIS1  = {width:20}"),
        format!("NAXIS2  = {height:20}"),
        "BZERO   =                32768".to_string(),
        "BSCALE  =                    1".to_string(),
        format!("IMAGETYP= '{kind}'"),
        format!("DATE-OBS= '{captured}'"),
        "FILTER  = 'Ha'".to_string(),
        format!("EXPTIME = {exposure:20.1}"),
        "GAIN    =                  100".to_string(),
        "OFFSET  =                   20".to_string(),
        "XBINNING=                    1".to_string(),
        "YBINNING=                    1".to_string(),
        "CCD-TEMP=                -10.0".to_string(),
        "TELESCOP= 'Scope'".to_string(),
        "INSTRUME= 'Camera'".to_string(),
    ];
    let cards = cards
        .into_iter()
        .chain(extra.iter().map(|card| card.to_string()))
        .chain(["END".to_string()]);
    let mut header = Vec::new();
    for card in cards {
        let mut bytes = card.into_bytes();
        bytes.resize(80, b' ');
        header.extend(bytes);
    }
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::with_capacity(width * height * 2);
    for y in 0..height {
        for x in 0..width {
            let value = pixel(x, y).round().clamp(0.0, 65_535.0) as u16;
            payload.extend(((i32::from(value) - 32_768) as i16).to_be_bytes());
        }
    }
    payload.resize(payload.len().div_ceil(2880) * 2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
}

/// A minimal 4×4 FITS file with the given header cards after the axes.
pub fn write_fits(path: &Path, cards: &[&str]) {
    let mut header = Vec::new();
    for card in [
        "SIMPLE  =                    T",
        "BITPIX  =                   16",
        "NAXIS   =                    2",
        "NAXIS1  =                    4",
        "NAXIS2  =                    4",
    ]
    .iter()
    .chain(cards)
    .chain(["END"].iter())
    {
        let mut bytes = card.as_bytes().to_vec();
        bytes.resize(80, b' ');
        header.extend(bytes);
    }
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut contents = header;
    contents.extend(vec![0_u8; 2880]);
    std::fs::write(path, contents).unwrap();
}

/// One 80-byte header card.
pub fn fits_card(output: &mut Vec<u8>, value: &str) {
    let mut card = value.as_bytes().to_vec();
    card.resize(80, b' ');
    output.extend(card);
}

/// A 4×4 16-bit frame of one value, from the rig [`write_frame`] writes.
pub fn write_test_fits(path: &Path, kind: &str, value: i16) {
    write_test_fits_with_gain(path, kind, value, 100);
}

pub fn write_test_fits_with_gain(path: &Path, kind: &str, value: i16, gain: i64) {
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                   16");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, &format!("IMAGETYP= '{kind}'"));
    fits_card(&mut header, "FILTER  = 'Ha'");
    fits_card(&mut header, "EXPTIME =                300.0");
    fits_card(&mut header, &format!("GAIN    = {gain:20}"));
    fits_card(&mut header, "OFFSET  =                   20");
    fits_card(&mut header, "XBINNING=                    1");
    fits_card(&mut header, "YBINNING=                    1");
    fits_card(&mut header, "CCD-TEMP=                -10.0");
    fits_card(&mut header, "TELESCOP= 'Scope'");
    fits_card(&mut header, "INSTRUME= 'Camera'");
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for _ in 0..16 {
        payload.extend(value.to_be_bytes());
    }
    payload.resize(2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
}
