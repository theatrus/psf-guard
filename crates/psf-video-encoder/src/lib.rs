//! Writes a video file with the computer's own encoder.
//!
//! macOS writes through AVFoundation, which encodes with VideoToolbox.
//! Windows writes through Media Foundation's sink writer. Both write H.264
//! or HEVC into an MP4 file, with the computer's hardware encoder when it
//! has one. Linux has no encoder of its own that every computer carries,
//! so [`check`] refuses there and a caller writes through ffmpeg.
//!
//! A [`Writer`] takes each frame as red, green and blue already on the
//! video's curve, and makes the luma and chroma planes itself
//! ([`planes`]), so both platforms encode the same values:
//!
//! - [`Signal::Sdr`]: 8 bits a channel on the sRGB curve, written with the
//!   BT.709 matrix and marked as BT.709, as Seiza's ffmpeg writer marks
//!   its files.
//! - [`Signal::Hdr10`]: 16 bits a channel on the PQ curve in BT.2020,
//!   written as HEVC Main 10 with the BT.2020 matrix, with the video's
//!   brightest light and its mastering level.
//!
//! A writer dropped before [`Writer::finish`] removes the unfinished file.

mod planes;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "none.rs"]
mod platform;

use std::fmt;
use std::path::{Path, PathBuf};

/// What the computer's encoder is called, for a line a person reads.
/// `None` where this crate has no encoder.
pub const NAME: Option<&str> = platform::NAME;

/// The endings of the file names this computer's encoder writes, without
/// the dot: `mp4` first.
pub const EXTENSIONS: &[&str] = platform::EXTENSIONS;

/// The codec of a video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

/// What a video's values are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Signal {
    /// An SDR video: frames come through [`Writer::push_rgb8`].
    Sdr,
    /// An HDR10 video: frames come through [`Writer::push_pq16`]. It is
    /// HEVC only.
    Hdr10 {
        /// The brightest light the video holds, in candelas a square
        /// metre.
        brightest_nits: f32,
        /// The brightest light of the screen the video is said to be
        /// mastered on.
        mastering_nits: f32,
    },
}

/// A video's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The frame's width in pixels. Even.
    pub width: u32,
    /// The frame's height in pixels. Even.
    pub height: u32,
    /// Frames a second.
    pub fps: u32,
    /// The bits a second the encoder aims for.
    pub bitrate: u32,
    pub codec: Codec,
    pub signal: Signal,
}

impl Settings {
    fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Why a video could not be written.
#[derive(Debug)]
pub enum Error {
    /// This computer has no encoder for the video.
    Unavailable(String),
    /// The file cannot be written: not a video's name, or no folder.
    Output(String),
    /// A frame is not what the video's settings say.
    Frame(String),
    /// The encoder failed.
    Encoder(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) | Self::Output(why) | Self::Frame(why) => {
                formatter.write_str(why)
            }
            Self::Encoder(why) => write!(formatter, "the video encoder failed: {why}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// What can be said of a video before the computer is asked: its sizes,
/// its codec and its file name.
fn check_settings(output: &Path, settings: &Settings) -> Result<()> {
    let Settings {
        width, height, fps, ..
    } = *settings;
    if width < 16 || height < 16 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(Error::Frame(format!(
            "a video's frame has even sides of 16 pixels or more; got {width} × {height}"
        )));
    }
    if fps == 0 {
        return Err(Error::Frame(
            "a video has one frame a second or more".into(),
        ));
    }
    if matches!(settings.signal, Signal::Hdr10 { .. }) && settings.codec != Codec::Hevc {
        return Err(Error::Unavailable("an HDR video is HEVC".into()));
    }
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    if !platform::EXTENSIONS.contains(&extension.as_deref().unwrap_or("")) {
        let names: Vec<String> = platform::EXTENSIONS
            .iter()
            .map(|extension| format!(".{extension}"))
            .collect();
        let names = match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            _ => names.concat(),
        };
        return Err(Error::Output(format!(
            "this computer's encoder writes a video whose name ends in {names}; {} does not",
            output.display(),
        )));
    }
    let folder = output.parent().unwrap_or(Path::new(""));
    if !folder.as_os_str().is_empty() && !folder.is_dir() {
        return Err(Error::Output(format!(
            "the folder {} is not there",
            folder.display()
        )));
    }
    Ok(())
}

/// Whether this computer can write `output` as `settings` say, without
/// writing anything.
pub fn check(output: &Path, settings: &Settings) -> Result<()> {
    if NAME.is_none() {
        return Err(Error::Unavailable(
            "this computer has no video encoder of its own that PSF Studio can use".into(),
        ));
    }
    check_settings(output, settings)?;
    platform::check(settings)
}

/// A video file being written.
pub struct Writer {
    /// `None` once the video is finished.
    platform: Option<platform::Writer>,
    settings: Settings,
    output: PathBuf,
    frames: u64,
}

impl Writer {
    /// Starts writing `output`. A file already there is replaced.
    pub fn start(output: &Path, settings: Settings) -> Result<Self> {
        check(output, &settings)?;
        Ok(Self {
            platform: Some(platform::Writer::start(output, &settings)?),
            settings,
            output: output.to_owned(),
            frames: 0,
        })
    }

    /// Adds the next frame of an SDR video: red, green and blue for each
    /// pixel, row after row, 8 bits each on the sRGB curve.
    pub fn push_rgb8(&mut self, frame: &[u8]) -> Result<()> {
        if self.settings.signal != Signal::Sdr {
            return Err(Error::Frame("an HDR video takes 16-bit frames".into()));
        }
        self.push(frame, planes::Matrix::BT709)
    }

    /// Adds the next frame of an HDR10 video: red, green and blue for each
    /// pixel, row after row, 16 bits each on the PQ curve in BT.2020.
    pub fn push_pq16(&mut self, frame: &[u16]) -> Result<()> {
        if self.settings.signal == Signal::Sdr {
            return Err(Error::Frame("an SDR video takes 8-bit frames".into()));
        }
        self.push(frame, planes::Matrix::BT2020)
    }

    fn push<S: planes::Sample>(&mut self, frame: &[S], matrix: planes::Matrix) -> Result<()> {
        let Settings { width, height, .. } = self.settings;
        if frame.len() != self.settings.pixels() * 3 {
            return Err(Error::Frame(format!(
                "a frame has {} values, not the three for each pixel of {width} × {height}",
                frame.len()
            )));
        }
        let platform = self
            .platform
            .as_mut()
            .ok_or_else(|| Error::Encoder("the video is finished".into()))?;
        platform.push(self.frames, &mut |planes| {
            planes::fill(frame, width as usize, height as usize, matrix, planes)
        })?;
        self.frames += 1;
        Ok(())
    }

    /// How many frames the video has so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Finishes the file. A video with no frame is refused, and its file
    /// removed.
    pub fn finish(mut self) -> Result<()> {
        if self.frames == 0 {
            return Err(Error::Frame("the video has no frame".into()));
        }
        let platform = self.platform.take().expect("a writer is finished once");
        let finished = platform.finish();
        if finished.is_err() {
            let _ = std::fs::remove_file(&self.output);
        }
        finished
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Stopped or failed: no file that looks finished.
        if let Some(platform) = self.platform.take() {
            platform.cancel();
            let _ = std::fs::remove_file(&self.output);
        }
    }
}

/// What a written video file states of itself: for a test, and to check
/// in a build's log a file written on a platform another computer cannot
/// run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileFacts {
    /// The codec as the file names it: `avc1` for H.264, `hvc1` or `hev1`
    /// for HEVC.
    pub codec: Option<String>,
    /// The colors the file states, as the numbers of ITU-T H.273: the
    /// primaries, the curve and the matrix. `None` when the file leaves
    /// them to the video stream inside it.
    pub colors: Option<[u16; 3]>,
    /// Whether the file states the mastering screen, as an HDR10 video
    /// does.
    pub mastering_display: bool,
    /// Whether the file states its brightest light, as an HDR10 video
    /// does.
    pub light_level: bool,
}

/// Reads [`FileFacts`] from the bytes of an MP4 or QuickTime file. It
/// looks for the records by name and does not check the file otherwise.
pub fn file_facts(bytes: &[u8]) -> FileFacts {
    let after = |name: &[u8; 4]| {
        bytes
            .windows(4)
            .position(|window| window == name)
            .map(|at| &bytes[at + 4..])
    };
    // A sample description: its flags, its count of entries, then the
    // first entry's size and name.
    let codec = after(b"stsd")
        .and_then(|rest| rest.get(12..16))
        .map(|name| String::from_utf8_lossy(name).into_owned());
    // A color record of kind `nclx`, or QuickTime's `nclc`: three numbers
    // of 16 bits.
    let colors = after(b"colr").and_then(|rest| {
        let kind = rest.get(..4)?;
        let numbers = rest.get(4..10)?;
        (kind == b"nclx" || kind == b"nclc")
            .then(|| [0, 2, 4].map(|at| u16::from_be_bytes([numbers[at], numbers[at + 1]])))
    });
    FileFacts {
        codec,
        colors,
        mastering_display: after(b"mdcv").is_some(),
        light_level: after(b"clli").is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(codec: Codec, signal: Signal) -> Settings {
        Settings {
            width: 320,
            height: 180,
            fps: 30,
            bitrate: 2_000_000,
            codec,
            signal,
        }
    }

    const HDR: Signal = Signal::Hdr10 {
        brightest_nits: 1_000.0,
        mastering_nits: 1_000.0,
    };

    #[test]
    fn a_video_is_refused_for_its_size_its_codec_or_its_name() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("video.mp4");
        let sdr = settings(Codec::H264, Signal::Sdr);
        assert!(check_settings(&file, &sdr).is_ok());
        let odd = Settings { width: 321, ..sdr };
        assert!(matches!(check_settings(&file, &odd), Err(Error::Frame(_))));
        let still = Settings { fps: 0, ..sdr };
        assert!(matches!(
            check_settings(&file, &still),
            Err(Error::Frame(_))
        ));
        // HDR10 is HEVC.
        assert!(matches!(
            check_settings(&file, &settings(Codec::H264, HDR)),
            Err(Error::Unavailable(_))
        ));
        assert!(check_settings(&file, &settings(Codec::Hevc, HDR)).is_ok());
        // A name that is no video's, and a folder that is not there.
        let picture = folder.path().join("video.tif");
        assert!(matches!(
            check_settings(&picture, &sdr),
            Err(Error::Output(_))
        ));
        let nowhere = folder.path().join("missing").join("video.mp4");
        assert!(matches!(
            check_settings(&nowhere, &sdr),
            Err(Error::Output(_))
        ));
    }

    /// A frame of a moving gradient, so an encoder has something to do.
    fn gradient(width: usize, height: usize, index: usize) -> Vec<u8> {
        let mut frame = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                frame.push(((x + index * 4) * 255 / width.max(1)) as u8);
                frame.push((y * 255 / height.max(1)) as u8);
                frame.push(128);
            }
        }
        frame
    }

    /// Whether the computer can write the video. Where it cannot, the
    /// test has nothing to check, and says so.
    fn can_write(file: &Path, settings: &Settings) -> bool {
        match check(file, settings) {
            Ok(()) => true,
            Err(why) => {
                eprintln!("skipped: {why}");
                false
            }
        }
    }

    /// The names of the boxes an MP4 file's bytes hold, at any depth:
    /// enough to see that the file is a finished video of the codec asked
    /// for.
    fn has_box(bytes: &[u8], name: &[u8; 4]) -> bool {
        bytes.windows(4).any(|window| window == name)
    }

    #[test]
    fn the_computer_writes_an_sdr_video_in_each_codec() {
        let folder = tempfile::tempdir().unwrap();
        for (codec, sample) in [(Codec::H264, "avc1"), (Codec::Hevc, "hvc1")] {
            let file = folder.path().join(format!("{codec:?}.mp4"));
            let settings = settings(codec, Signal::Sdr);
            if !can_write(&file, &settings) {
                continue;
            }
            // A file already there is replaced.
            std::fs::write(&file, b"old").unwrap();
            let mut writer = Writer::start(&file, settings).unwrap();
            // A frame of another size, and a frame of the other depth, are
            // refused and the video goes on.
            assert!(matches!(writer.push_rgb8(&[0; 12]), Err(Error::Frame(_))));
            assert!(matches!(writer.push_pq16(&[0; 12]), Err(Error::Frame(_))));
            for index in 0..30 {
                writer.push_rgb8(&gradient(320, 180, index)).unwrap();
            }
            assert_eq!(writer.frames(), 30);
            writer.finish().unwrap();
            let bytes = std::fs::read(&file).unwrap();
            assert!(bytes.len() > 1_000, "{} bytes", bytes.len());
            assert!(has_box(&bytes, b"ftyp") && has_box(&bytes, b"moov"));
            let facts = file_facts(&bytes);
            eprintln!("{codec:?}: {facts:?}");
            let named = facts.codec.as_deref();
            assert!(
                named == Some(sample) || (codec == Codec::Hevc && named == Some("hev1")),
                "the video is {codec:?}: {facts:?}"
            );
            // BT.709 colors, where the file states its colors.
            assert!(matches!(facts.colors, None | Some([1, 1, 1])), "{facts:?}");
            #[cfg(target_os = "macos")]
            assert_eq!(facts.colors, Some([1, 1, 1]));
        }
    }

    #[test]
    fn the_computer_writes_an_hdr10_video() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("hdr.mp4");
        let settings = settings(Codec::Hevc, HDR);
        if !can_write(&file, &settings) {
            return;
        }
        let mut writer = Writer::start(&file, settings).unwrap();
        for index in 0..30 {
            let frame: Vec<u16> = gradient(320, 180, index)
                .into_iter()
                .map(|value| u16::from(value) * 200)
                .collect();
            writer.push_pq16(&frame).unwrap();
        }
        writer.finish().unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(has_box(&bytes, b"moov"));
        let facts = file_facts(&bytes);
        eprintln!("HDR10: {facts:?}");
        assert!(
            matches!(facts.codec.as_deref(), Some("hvc1" | "hev1")),
            "{facts:?}"
        );
        // BT.2020 colors on the PQ curve, where the file states its
        // colors.
        assert!(matches!(facts.colors, None | Some([9, 16, 9])), "{facts:?}");
        #[cfg(target_os = "macos")]
        assert_eq!(
            facts,
            FileFacts {
                codec: Some("hvc1".to_string()),
                colors: Some([9, 16, 9]),
                mastering_display: true,
                light_level: true,
            }
        );
    }

    #[test]
    fn a_file_s_facts_are_read_from_its_records() {
        let mut bytes = b"....stsd\0\0\0\0\0\0\0\x01\0\0\0\x9ahvc1....".to_vec();
        bytes.extend_from_slice(b"\0\0\0\x13colrnclx\0\x09\0\x10\0\x09\0");
        assert_eq!(
            file_facts(&bytes),
            FileFacts {
                codec: Some("hvc1".to_string()),
                colors: Some([9, 16, 9]),
                mastering_display: false,
                light_level: false,
            }
        );
        bytes.extend_from_slice(b"....mdcv....clli");
        let facts = file_facts(&bytes);
        assert!(facts.mastering_display && facts.light_level);
        // A color record of another kind, and a file cut short, state
        // nothing.
        assert_eq!(file_facts(b"colrprof\0\0\0\0\0\0").colors, None);
        assert_eq!(file_facts(b"stsd\0\0colr"), FileFacts::default());
    }

    #[test]
    fn a_video_that_is_not_finished_leaves_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("stopped.mp4");
        let settings = settings(Codec::H264, Signal::Sdr);
        if !can_write(&file, &settings) {
            return;
        }
        let mut writer = Writer::start(&file, settings).unwrap();
        for index in 0..5 {
            writer.push_rgb8(&gradient(320, 180, index)).unwrap();
        }
        drop(writer);
        assert!(!file.exists());
        // A video with no frame is refused, and leaves no file either.
        let writer = Writer::start(&file, settings).unwrap();
        assert!(matches!(writer.finish(), Err(Error::Frame(_))));
        assert!(!file.exists());
    }
}
