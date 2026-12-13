//! What a video's frames are written to: a file through ffmpeg, a file
//! through the computer's own encoder, or numbered PNG files.
//!
//! Seiza writes through ffmpeg and writes the PNG files. The computer's
//! encoder is `psf-video-encoder`: AVFoundation on macOS and Media
//! Foundation on Windows, for a computer with no ffmpeg. It takes the
//! same frames. An HDR frame becomes the HDR10 signal Seiza's ffmpeg
//! writer makes ([`Hdr10Signal`]), so both write the same values.

use std::path::{Path, PathBuf};

use image::{Rgb32FImage, RgbImage};
use psf_video_encoder as computer;
use seiza_parallax::encode::Error;
use seiza_parallax::{
    Codec, DisplayRange, DisplaySink, FfmpegHdrSink, FfmpegSink, FrameSink, Hdr10Signal,
    PngSequence, Primaries, VideoSettings,
};

/// The codec and range of a video file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoFormat {
    /// H.264, SDR: plays everywhere.
    #[default]
    H264,
    /// HEVC, SDR: a smaller file.
    Hevc,
    /// HDR10: HEVC with 10 bits a channel, BT.2020 colors on the PQ
    /// curve, with the picture's highlights above white. For an HDR
    /// picture.
    Hdr,
}

impl VideoFormat {
    /// The name the control socket and a saved setting use.
    pub fn key(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Hdr => "hdr",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [Self::H264, Self::Hevc, Self::Hdr]
            .into_iter()
            .find(|format| format.key() == key)
    }

    /// The format's name as PSF Studio shows it.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Hdr => "HDR",
        }
    }
}

/// The words for an HDR video asked of a picture that is not HDR.
pub const NOT_AN_HDR_PICTURE: &str = "This picture is not HDR, so an HDR video would show nothing an SDR one does not. Turn on HDR for the picture, or choose H.264 or HEVC.";

/// Where a video is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoFile {
    /// A video file through the ffmpeg `program`: MP4, MOV or Matroska by
    /// the file's extension.
    Ffmpeg {
        program: PathBuf,
        file: PathBuf,
        format: VideoFormat,
    },
    /// A video file through the computer's own encoder: an MP4, or on
    /// macOS a MOV, by the file's extension.
    Computer { file: PathBuf, format: VideoFormat },
    /// Numbered PNG files, `frame-00000.png` onward, in a folder. They
    /// are SDR, in sRGB, for an HDR video too.
    Frames { folder: PathBuf },
}

impl VideoFile {
    /// The format of a video file. `None` for PNG frames.
    pub fn format(&self) -> Option<VideoFormat> {
        match self {
            Self::Ffmpeg { format, .. } | Self::Computer { format, .. } => Some(*format),
            Self::Frames { .. } => None,
        }
    }
}

/// The ffmpeg on this computer: on the `PATH`, or where Homebrew and
/// MacPorts install it, which an app opened from the Finder does not have
/// on its `PATH`.
pub fn ffmpeg_program() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    let usual = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
    ]
    .map(PathBuf::from);
    on_path
        .into_iter()
        .chain(usual)
        .map(|folder| folder.join(name))
        .find(|program| program.is_file() && FfmpegSink::available(program))
}

/// What the computer's own encoder is called, for a line a person reads:
/// `macOS` or `Windows`. `None` on a computer that has none PSF Studio
/// can use, which writes a video file through ffmpeg only.
pub fn computer_encoder() -> Option<&'static str> {
    computer::NAME
}

/// The endings of the file names the computer's own encoder writes,
/// without the dot.
pub fn computer_extensions() -> &'static [&'static str] {
    computer::EXTENSIONS
}

/// Whether the computer's own encoder can write a video of `format` to
/// `file`, or why it cannot: the computer has no such encoder, or the
/// file's name is of a kind it does not write. Nothing is written.
///
/// The video's size is not looked at: an encoder that refuses a size says
/// so when the video is started.
pub fn computer_can_write(file: &Path, format: VideoFormat) -> Result<(), String> {
    // A 1080p video, as most are.
    let settings = computer::Settings {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate: 12_000_000,
        codec: computer_codec(format),
        signal: match format {
            VideoFormat::Hdr => computer::Signal::Hdr10 {
                brightest_nits: 1_000.0,
                mastering_nits: 1_000.0,
            },
            VideoFormat::H264 | VideoFormat::Hevc => computer::Signal::Sdr,
        },
    };
    computer::check(file, &settings).map_err(|error| error.to_string())
}

fn computer_codec(format: VideoFormat) -> computer::Codec {
    match format {
        VideoFormat::H264 => computer::Codec::H264,
        VideoFormat::Hevc | VideoFormat::Hdr => computer::Codec::Hevc,
    }
}

/// Where a video's frames go: an encoder of 8-bit frames, or one of
/// display values in floats, which an HDR video is made of.
pub(crate) enum Written {
    Bytes(Box<dyn FrameSink>),
    Display(Box<dyn DisplaySink>),
}

/// Starts writing `file`. A video file is checked first, so a file name
/// or an encoder that cannot be used is refused before a frame is drawn.
///
/// `range` is the range of the frames an HDR video is given, whose red,
/// green and blue are the working space's, which are BT.2020's. An HDR
/// video of a picture that is not HDR is refused.
pub(crate) fn start_writing(
    file: &VideoFile,
    settings: VideoSettings,
    range: DisplayRange,
) -> Result<Written, String> {
    let words = |error: Error| error.to_string();
    if file.format() == Some(VideoFormat::Hdr) && !range.is_hdr() {
        return Err(NOT_AN_HDR_PICTURE.to_string());
    }
    Ok(match file {
        VideoFile::Ffmpeg {
            program,
            file,
            format: VideoFormat::Hdr,
        } => {
            FfmpegHdrSink::check(program, file).map_err(words)?;
            Written::Display(Box::new(
                FfmpegHdrSink::start(program, file, settings, Primaries::Rec2020, range)
                    .map_err(words)?,
            ))
        }
        VideoFile::Ffmpeg {
            program,
            file,
            format,
        } => {
            let codec = if *format == VideoFormat::H264 {
                Codec::H264
            } else {
                Codec::Hevc
            };
            FfmpegSink::check(program, file, codec).map_err(words)?;
            Written::Bytes(Box::new(
                FfmpegSink::start(program, file, settings, codec).map_err(words)?,
            ))
        }
        VideoFile::Computer { file, format } => by_computer(file, *format, settings, range)?,
        VideoFile::Frames { folder } => {
            Written::Bytes(Box::new(PngSequence::new(folder, settings).map_err(words)?))
        }
    })
}

/// Starts writing `file` through the computer's own encoder.
fn by_computer(
    file: &Path,
    format: VideoFormat,
    settings: VideoSettings,
    range: DisplayRange,
) -> Result<Written, String> {
    let signal = Hdr10Signal::new(Primaries::Rec2020, range);
    let asked = computer::Settings {
        width: settings.width,
        height: settings.height,
        fps: settings.fps,
        bitrate: computer_bitrate(settings.bitrate, format),
        codec: computer_codec(format),
        signal: match format {
            VideoFormat::Hdr => computer::Signal::Hdr10 {
                brightest_nits: signal.brightest_nits(),
                mastering_nits: signal.mastering_nits(),
            },
            VideoFormat::H264 | VideoFormat::Hevc => computer::Signal::Sdr,
        },
    };
    let writer = computer::Writer::start(file, asked).map_err(|error| error.to_string())?;
    Ok(if format == VideoFormat::Hdr {
        Written::Display(Box::new(ComputerHdr {
            writer,
            signal,
            values: vec![0; settings.width as usize * settings.height as usize * 3],
            size: (settings.width, settings.height),
        }))
    } else {
        Written::Bytes(Box::new(ComputerFrames {
            writer,
            size: (settings.width, settings.height),
        }))
    })
}

/// The bits a second the computer's encoder is asked for, of the
/// `bitrate` a video's settings give.
///
/// The computer's encoder writes about as many bits as it is asked for,
/// where ffmpeg is asked for a quality and writes what that takes. A
/// 1080p fly-through at 30 frames a second came to 19 million bits a
/// second through ffmpeg in H.264 and 12 million in HEVC, of the 31
/// million its settings give. So H.264 is asked for six tenths of
/// `bitrate` and HEVC, which needs fewer bits for the same picture, for
/// four tenths.
fn computer_bitrate(bitrate: u32, format: VideoFormat) -> u32 {
    let tenths = match format {
        VideoFormat::H264 => 6,
        VideoFormat::Hevc | VideoFormat::Hdr => 4,
    };
    (u64::from(bitrate) * tenths / 10).max(1) as u32
}

/// The computer's encoder's words as an error of Seiza's sinks, which
/// shows them as they are.
fn refused(error: computer::Error) -> Error {
    Error::Output(error.to_string())
}

fn check_size(got: (u32, u32), expected: (u32, u32)) -> Result<(), Error> {
    if got == expected {
        Ok(())
    } else {
        Err(Error::FrameSize { got, expected })
    }
}

/// An SDR video through the computer's encoder. Dropped before it is
/// finished, it removes the unfinished file, as Seiza's ffmpeg sink does.
struct ComputerFrames {
    writer: computer::Writer,
    size: (u32, u32),
}

impl FrameSink for ComputerFrames {
    fn push(&mut self, frame: &RgbImage) -> Result<(), Error> {
        check_size(frame.dimensions(), self.size)?;
        self.writer.push_rgb8(frame.as_raw()).map_err(refused)
    }

    fn finish(self: Box<Self>) -> Result<(), Error> {
        self.writer.finish().map_err(refused)
    }
}

/// An HDR10 video through the computer's encoder, from frames as display
/// values.
struct ComputerHdr {
    writer: computer::Writer,
    signal: Hdr10Signal,
    /// A frame's signal: red, green and blue, 16 bits each.
    values: Vec<u16>,
    size: (u32, u32),
}

impl DisplaySink for ComputerHdr {
    fn push(&mut self, frame: &Rgb32FImage) -> Result<(), Error> {
        check_size(frame.dimensions(), self.size)?;
        self.signal.frame(frame, &mut self.values);
        self.writer.push_pq16(&self.values).map_err(refused)
    }

    fn finish(self: Box<Self>) -> Result<(), Error> {
        self.writer.finish().map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> VideoSettings {
        VideoSettings {
            width: 64,
            height: 48,
            fps: 30,
            bitrate: 400_000,
        }
    }

    #[test]
    fn a_format_is_read_from_the_name_the_control_socket_gives_it() {
        for format in [VideoFormat::H264, VideoFormat::Hevc, VideoFormat::Hdr] {
            assert_eq!(VideoFormat::from_key(format.key()), Some(format));
        }
        assert_eq!(VideoFormat::from_key("av1"), None);
        let folder = PathBuf::from("frames");
        assert_eq!(VideoFile::Frames { folder }.format(), None);
    }

    #[test]
    fn the_computer_s_encoder_is_asked_before_a_video_whether_it_can_write_it() {
        let folder = tempfile::tempdir().unwrap();
        // A Matroska file is one it never writes, on any computer.
        let matroska = folder.path().join("video.mkv");
        assert!(computer_can_write(&matroska, VideoFormat::H264).is_err());
        let file = folder.path().join("video.mp4");
        if computer_encoder().is_none() {
            assert!(computer_can_write(&file, VideoFormat::H264).is_err());
        }
        // Asking writes nothing.
        let _ = computer_can_write(&file, VideoFormat::H264);
        let _ = computer_can_write(&file, VideoFormat::Hdr);
        assert!(!file.exists() && !matroska.exists());
        #[cfg(target_os = "macos")]
        for format in [VideoFormat::H264, VideoFormat::Hevc] {
            assert_eq!(computer_can_write(&file, format), Ok(()));
        }
    }

    #[test]
    fn the_computer_s_encoder_is_asked_for_fewer_bits_for_hevc() {
        // 1080p at 30 frames a second, half a bit a pixel a frame.
        let given = 1920 * 1080 * 30 / 2;
        assert_eq!(computer_bitrate(given, VideoFormat::H264), 18_662_400);
        assert_eq!(computer_bitrate(given, VideoFormat::Hevc), 12_441_600);
        assert_eq!(computer_bitrate(given, VideoFormat::Hdr), 12_441_600);
        assert_eq!(computer_bitrate(u32::MAX, VideoFormat::H264), 2_576_980_377);
        assert_eq!(computer_bitrate(0, VideoFormat::Hevc), 1);
    }

    #[test]
    fn an_hdr_video_of_an_sdr_picture_is_refused_by_either_encoder() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("video.mp4");
        for target in [
            VideoFile::Computer {
                file: file.clone(),
                format: VideoFormat::Hdr,
            },
            VideoFile::Ffmpeg {
                program: PathBuf::from("ffmpeg"),
                file: file.clone(),
                format: VideoFormat::Hdr,
            },
        ] {
            let refused = start_writing(&target, settings(), DisplayRange::SDR)
                .err()
                .expect("refused");
            assert_eq!(refused, NOT_AN_HDR_PICTURE);
        }
        assert!(!file.exists());
    }

    #[test]
    fn the_computer_s_encoder_writes_sdr_and_hdr_videos_from_seiza_s_frames() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("video.mp4");
        if computer_encoder().is_none() {
            // A computer with no encoder says so, and writes nothing.
            let target = VideoFile::Computer {
                file: file.clone(),
                format: VideoFormat::H264,
            };
            assert!(start_writing(&target, settings(), DisplayRange::SDR).is_err());
            assert!(!file.exists());
            return;
        }
        for format in [VideoFormat::H264, VideoFormat::Hevc, VideoFormat::Hdr] {
            let target = VideoFile::Computer {
                file: file.clone(),
                format,
            };
            let range = DisplayRange::hdr(2.0);
            let written = match start_writing(&target, settings(), range) {
                Ok(written) => written,
                Err(why) => {
                    eprintln!("skipped {}: {why}", format.name());
                    continue;
                }
            };
            match written {
                Written::Bytes(mut sink) => {
                    assert_ne!(format, VideoFormat::Hdr);
                    // A frame of another size is refused.
                    assert!(matches!(
                        sink.push(&RgbImage::new(2, 2)),
                        Err(Error::FrameSize { .. })
                    ));
                    for index in 0..12 {
                        let frame = RgbImage::from_fn(64, 48, |x, y| {
                            image::Rgb([(x * 4) as u8, (y * 5) as u8, index * 20])
                        });
                        sink.push(&frame).unwrap();
                    }
                    sink.finish().unwrap();
                }
                Written::Display(mut sink) => {
                    assert_eq!(format, VideoFormat::Hdr);
                    assert!(matches!(
                        sink.push(&Rgb32FImage::new(2, 2)),
                        Err(Error::FrameSize { .. })
                    ));
                    for index in 0..12 {
                        let frame = Rgb32FImage::from_fn(64, 48, |x, y| {
                            image::Rgb([x as f32 / 32.0, y as f32 / 48.0, index as f32 / 12.0])
                        });
                        sink.push(&frame).unwrap();
                    }
                    sink.finish().unwrap();
                }
            }
            assert!(std::fs::metadata(&file).unwrap().len() > 500);
        }
        // A video that is not finished leaves no file.
        let target = VideoFile::Computer {
            file: file.clone(),
            format: VideoFormat::H264,
        };
        std::fs::remove_file(&file).unwrap();
        if let Ok(Written::Bytes(mut sink)) = start_writing(&target, settings(), DisplayRange::SDR)
        {
            sink.push(&RgbImage::new(64, 48)).unwrap();
            drop(sink);
            assert!(!file.exists());
        }
    }
}
