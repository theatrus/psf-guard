//! Writes two seconds of a test pattern with the computer's encoder, to
//! check a file by eye or with a tool:
//!
//! ```text
//! cargo run -p psf-video-encoder --example pattern -- out.mp4 h264
//! cargo run -p psf-video-encoder --example pattern -- out.mp4 hevc
//! cargo run -p psf-video-encoder --example pattern -- out.mp4 hdr
//! ```
//!
//! The pattern is eight bars (white, yellow, cyan, green, magenta, red,
//! blue, black) over a gray ramp that moves. In an HDR video white is the
//! PQ signal of 203 candelas a square metre, and the ramp rises to 1,000.

use psf_video_encoder::{Codec, Settings, Signal, Writer};
use std::path::PathBuf;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FPS: u32 = 30;

/// The PQ signal, from 0 to 1, of a light in candelas a square metre.
fn pq(nits: f32) -> f32 {
    let light = (nits / 10_000.0).powf(2610.0 / 16384.0);
    let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 128.0, 2392.0 / 128.0);
    ((c1 + c2 * light) / (1.0 + c3 * light)).powf(2523.0 / 32.0)
}

/// The pattern's frame `index`, each value from 0 to 1 of `white`, and
/// the ramp up to `brightest`.
fn frame(index: usize, white: f32, brightest: f32) -> Vec<f32> {
    let bars: [[f32; 3]; 8] = [
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    ];
    let mut values = Vec::with_capacity(WIDTH * HEIGHT * 3);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if y < HEIGHT * 2 / 3 {
                values.extend(bars[x * 8 / WIDTH].map(|value| value * white));
            } else {
                let along = ((x + index * 8) % WIDTH) as f32 / WIDTH as f32;
                values.extend([along * brightest; 3]);
            }
        }
    }
    values
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(output), Some(kind)) = (arguments.next(), arguments.next()) else {
        return Err("give a file name and h264, hevc or hdr".into());
    };
    let (codec, signal) = match kind.as_str() {
        "h264" => (Codec::H264, Signal::Sdr),
        "hevc" => (Codec::Hevc, Signal::Sdr),
        "hdr" => (
            Codec::Hevc,
            Signal::Hdr10 {
                brightest_nits: 1_000.0,
                mastering_nits: 1_000.0,
            },
        ),
        other => return Err(format!("{other} is not h264, hevc or hdr").into()),
    };
    let settings = Settings {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        fps: FPS,
        bitrate: 8_000_000,
        codec,
        signal,
    };
    let mut writer = Writer::start(&PathBuf::from(&output), settings)?;
    for index in 0..2 * FPS as usize {
        if signal == Signal::Sdr {
            let values: Vec<u8> = frame(index, 1.0, 1.0)
                .into_iter()
                .map(|value| (value * 255.0).round() as u8)
                .collect();
            writer.push_rgb8(&values)?;
        } else {
            let values: Vec<u16> = frame(index, pq(203.0), pq(1_000.0))
                .into_iter()
                .map(|value| (value * 65_535.0).round() as u16)
                .collect();
            writer.push_pq16(&values)?;
        }
    }
    writer.finish()?;
    let bytes = std::fs::read(&output)?;
    println!(
        "wrote {output} with {}: {} bytes, {:?}",
        psf_video_encoder::NAME.unwrap_or("no encoder"),
        bytes.len(),
        psf_video_encoder::file_facts(&bytes)
    );
    Ok(())
}
