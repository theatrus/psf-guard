//! macOS: a video through AVFoundation's asset writer, which encodes with
//! VideoToolbox and writes the MP4 or QuickTime file.
//!
//! Each frame is a pixel buffer from the writer's own pool, in the
//! encoder's format (`420v` for 8 bits, `x420` for 10), which this crate
//! fills. The buffer is marked with the video's colors, so the writer
//! converts nothing.

use crate::planes::Planes;
use crate::{Codec, Error, Result, Settings, Signal};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus,
    AVFileTypeAppleM4V, AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaTypeVideo,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC,
    AVVideoColorPrimariesKey, AVVideoColorPrimaries_ITU_R_2020, AVVideoColorPrimaries_ITU_R_709_2,
    AVVideoColorPropertiesKey, AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey,
    AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey, AVVideoProfileLevelH264HighAutoLevel,
    AVVideoProfileLevelKey, AVVideoTransferFunctionKey, AVVideoTransferFunction_ITU_R_709_2,
    AVVideoTransferFunction_SMPTE_ST_2084_PQ, AVVideoWidthKey, AVVideoYCbCrMatrixKey,
    AVVideoYCbCrMatrix_ITU_R_2020, AVVideoYCbCrMatrix_ITU_R_709_2,
};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_media::{kCMTimeZero, CMTime};
use objc2_core_video::{
    kCVImageBufferChromaLocationTopFieldKey, kCVImageBufferChromaLocation_Left,
    kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_2020,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferTransferFunctionKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
    kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_2020,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, CVAttachmentMode, CVPixelBuffer,
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSData, NSDictionary, NSError, NSNumber, NSString, NSURL};
use objc2_video_toolbox::{
    kVTCompressionPropertyKey_ContentLightLevelInfo,
    kVTCompressionPropertyKey_MasteringDisplayColorVolume, kVTProfileLevel_HEVC_Main10_AutoLevel,
};
use std::path::Path;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

pub(crate) const NAME: Option<&str> = Some("macOS");
pub(crate) const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov"];

/// How long the encoder may take over one frame, or over finishing the
/// file, before the video is given up.
const PATIENCE: Duration = Duration::from_secs(120);

type Dictionary = NSDictionary<NSString, AnyObject>;

/// A Core Foundation string as the Foundation string it also is.
fn ns(string: &CFString) -> &NSString {
    // SAFETY: CFString and NSString are the same object, toll-free.
    unsafe { &*std::ptr::from_ref(string).cast::<NSString>() }
}

fn dictionary(entries: &[(&NSString, &AnyObject)]) -> Retained<Dictionary> {
    let keys: Vec<&NSString> = entries.iter().map(|(key, _)| *key).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, value)| *value).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// A constant of AVFoundation, which every macOS PSF Studio runs on has.
fn constant(value: Option<&'static NSString>) -> Result<&'static NSString> {
    value.ok_or_else(|| Error::Unavailable("this macOS is too old to write the video".into()))
}

fn words(error: &NSError) -> String {
    error.localizedDescription().to_string()
}

/// The video's colors, as the writer's settings and as a pixel buffer's
/// marks: primaries, curve and matrix.
struct Colors {
    settings: [Option<&'static NSString>; 3],
    buffer: [&'static CFString; 3],
}

fn colors(signal: Signal) -> Colors {
    // SAFETY: constants of AVFoundation and Core Video, read only.
    unsafe {
        match signal {
            Signal::Sdr => Colors {
                settings: [
                    AVVideoColorPrimaries_ITU_R_709_2,
                    AVVideoTransferFunction_ITU_R_709_2,
                    AVVideoYCbCrMatrix_ITU_R_709_2,
                ],
                buffer: [
                    kCVImageBufferColorPrimaries_ITU_R_709_2,
                    kCVImageBufferTransferFunction_ITU_R_709_2,
                    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                ],
            },
            Signal::Hdr10 { .. } => Colors {
                settings: [
                    AVVideoColorPrimaries_ITU_R_2020,
                    AVVideoTransferFunction_SMPTE_ST_2084_PQ,
                    AVVideoYCbCrMatrix_ITU_R_2020,
                ],
                buffer: [
                    kCVImageBufferColorPrimaries_ITU_R_2020,
                    kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                    kCVImageBufferYCbCrMatrix_ITU_R_2020,
                ],
            },
        }
    }
}

/// The mastering screen of an HDR10 video, as the encoder takes it: a P3
/// screen with a D65 white, as bright as `mastering_nits`. Green, blue,
/// red and white as x and y in units of 0.00002, then the brightest and
/// the darkest light in units of 0.0001 candelas a square metre, each
/// with its high byte first.
fn mastering_display(mastering_nits: f32) -> Vec<u8> {
    let chromaticities: [u16; 8] = [13_250, 34_500, 7_500, 3_000, 34_000, 16_000, 15_635, 16_450];
    let brightest = (mastering_nits.clamp(1.0, 10_000.0) * 10_000.0) as u32;
    let mut bytes: Vec<u8> = chromaticities
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    bytes.extend(brightest.to_be_bytes());
    bytes.extend(1_u32.to_be_bytes());
    bytes
}

/// The brightest light of an HDR10 video and of its average frame, which
/// is not measured: two values with their high bytes first.
fn content_light_level(brightest_nits: f32) -> Vec<u8> {
    let brightest = brightest_nits.round().clamp(1.0, 10_000.0) as u16;
    [brightest.to_be_bytes(), 0_u16.to_be_bytes()].concat()
}

/// What the asset writer is told of the video.
fn output_settings(settings: &Settings) -> Result<Retained<Dictionary>> {
    let number = |value: u32| NSNumber::new_u32(value);
    // SAFETY: constants of AVFoundation and VideoToolbox, read only.
    unsafe {
        let codec = constant(match settings.codec {
            Codec::H264 => AVVideoCodecTypeH264,
            Codec::Hevc => AVVideoCodecTypeHEVC,
        })?;
        let [primaries, curve, matrix] = colors(settings.signal).settings;
        let color = dictionary(&[
            (constant(AVVideoColorPrimariesKey)?, constant(primaries)?),
            (constant(AVVideoTransferFunctionKey)?, constant(curve)?),
            (constant(AVVideoYCbCrMatrixKey)?, constant(matrix)?),
        ]);
        let (bitrate, rate, interval) = (
            number(settings.bitrate),
            number(settings.fps),
            number(settings.fps * 2),
        );
        let mut compression: Vec<(&NSString, &AnyObject)> = vec![
            (constant(AVVideoAverageBitRateKey)?, &bitrate),
            (constant(AVVideoExpectedSourceFrameRateKey)?, &rate),
            (constant(AVVideoMaxKeyFrameIntervalKey)?, &interval),
        ];
        let (mastering, light);
        match settings.signal {
            Signal::Sdr if settings.codec == Codec::H264 => compression.push((
                constant(AVVideoProfileLevelKey)?,
                constant(AVVideoProfileLevelH264HighAutoLevel)?,
            )),
            Signal::Sdr => {}
            Signal::Hdr10 {
                brightest_nits,
                mastering_nits,
            } => {
                mastering = NSData::with_bytes(&mastering_display(mastering_nits));
                light = NSData::with_bytes(&content_light_level(brightest_nits));
                compression.push((
                    constant(AVVideoProfileLevelKey)?,
                    ns(kVTProfileLevel_HEVC_Main10_AutoLevel),
                ));
                compression.push((
                    ns(kVTCompressionPropertyKey_MasteringDisplayColorVolume),
                    &mastering,
                ));
                compression.push((ns(kVTCompressionPropertyKey_ContentLightLevelInfo), &light));
            }
        }
        let compression = dictionary(&compression);
        let (width, height) = (number(settings.width), number(settings.height));
        Ok(dictionary(&[
            (constant(AVVideoCodecKey)?, codec),
            (constant(AVVideoWidthKey)?, &width),
            (constant(AVVideoHeightKey)?, &height),
            (constant(AVVideoColorPropertiesKey)?, &color),
            (constant(AVVideoCompressionPropertiesKey)?, &compression),
        ]))
    }
}

/// An asset writer for `output`, which it does not touch until it starts
/// writing.
fn asset_writer(output: &Path) -> Result<Retained<AVAssetWriter>> {
    let path = output.to_str().ok_or_else(|| {
        Error::Output(format!(
            "{} is not a name macOS can write",
            output.display()
        ))
    })?;
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    // SAFETY: constants of AVFoundation, and a call with a URL and a type.
    unsafe {
        let kind = constant(match extension.as_deref() {
            Some("mov") => AVFileTypeQuickTimeMovie,
            Some("m4v") => AVFileTypeAppleM4V,
            _ => AVFileTypeMPEG4,
        })?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        AVAssetWriter::assetWriterWithURL_fileType_error(&url, kind)
            .map_err(|error| Error::Encoder(words(&error)))
    }
}

fn refused(settings: &Settings) -> Error {
    let codec = match (settings.codec, settings.signal) {
        (_, Signal::Hdr10 { .. }) => "an HDR video",
        (Codec::H264, _) => "H.264",
        (Codec::Hevc, _) => "HEVC",
    };
    Error::Unavailable(format!(
        "this Mac cannot encode {codec} at {} × {}",
        settings.width, settings.height
    ))
}

pub(crate) fn check(settings: &Settings) -> Result<()> {
    let writer = asset_writer(&std::env::temp_dir().join("psf-video-encoder-check.mp4"))?;
    let output = output_settings(settings)?;
    // SAFETY: the settings are a dictionary of the keys the writer reads.
    let can = unsafe {
        writer.canApplyOutputSettings_forMediaType(Some(&output), constant(AVMediaTypeVideo)?)
    };
    if can {
        Ok(())
    } else {
        Err(refused(settings))
    }
}

pub(crate) struct Writer {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    fps: i32,
    height: usize,
    colors: [&'static CFString; 3],
}

impl Writer {
    pub fn start(output: &Path, settings: &Settings) -> Result<Self> {
        // The asset writer refuses a file that is already there.
        match std::fs::remove_file(output) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(Error::Output(format!(
                    "could not replace {}: {error}",
                    output.display()
                )));
            }
        }
        let writer = asset_writer(output)?;
        let video = output_settings(settings)?;
        let format = match settings.signal {
            Signal::Sdr => kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            Signal::Hdr10 { .. } => kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
        };
        // SAFETY: the dictionaries hold the keys and the kinds of value
        // the writer, its input and its adaptor read; an input is made
        // only of settings the writer said it can apply, and added only
        // when the writer said it can be.
        unsafe {
            let media = constant(AVMediaTypeVideo)?;
            if !writer.canApplyOutputSettings_forMediaType(Some(&video), media) {
                return Err(refused(settings));
            }
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                media,
                Some(&video),
            );
            input.setExpectsMediaDataInRealTime(false);
            let (format, width, height) = (
                NSNumber::new_u32(format),
                NSNumber::new_u32(settings.width),
                NSNumber::new_u32(settings.height),
            );
            let buffers = dictionary(&[
                (ns(kCVPixelBufferPixelFormatTypeKey), &format),
                (ns(kCVPixelBufferWidthKey), &width),
                (ns(kCVPixelBufferHeightKey), &height),
            ]);
            let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&input, Some(&buffers));
            if !writer.canAddInput(&input) {
                return Err(refused(settings));
            }
            writer.addInput(&input);
            // The index goes first in the file, so a player starts before
            // it has the whole of it.
            writer.setShouldOptimizeForNetworkUse(true);
            let this = Self {
                writer,
                input,
                adaptor,
                fps: settings.fps as i32,
                height: settings.height as usize,
                colors: colors(settings.signal).buffer,
            };
            if !this.writer.startWriting() {
                return Err(this.failure("the file could not be started"));
            }
            this.writer.startSessionAtSourceTime(kCMTimeZero);
            Ok(this)
        }
    }

    /// Why the writer failed, in its own words when it has them.
    fn failure(&self, otherwise: &str) -> Error {
        // SAFETY: reads the writer's error.
        let error = unsafe { self.writer.error() };
        Error::Encoder(error.map_or_else(|| otherwise.to_string(), |error| words(&error)))
    }

    pub fn push(&mut self, index: u64, fill: &mut dyn FnMut(Planes<'_>)) -> Result<()> {
        // SAFETY: the buffer comes from the adaptor's pool, so it has the
        // two planes of the format asked for; its planes are written
        // while it is locked, within the rows Core Video says they have.
        unsafe {
            // The encoder takes frames at its own pace.
            let asked = Instant::now();
            while !self.input.isReadyForMoreMediaData() {
                if self.writer.status() != AVAssetWriterStatus::Writing {
                    return Err(self.failure("the encoder stopped"));
                }
                if asked.elapsed() > PATIENCE {
                    return Err(Error::Encoder("the encoder took no more frames".into()));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let pool = self
                .adaptor
                .pixelBufferPool()
                .ok_or_else(|| self.failure("the encoder gave no frame to fill"))?;
            let mut made: *mut CVPixelBuffer = std::ptr::null_mut();
            let status =
                CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut made));
            let Some(made) = NonNull::new(made).filter(|_| status == 0) else {
                return Err(Error::Encoder(format!(
                    "the encoder gave no frame to fill ({status})"
                )));
            };
            let buffer = CFRetained::from_raw(made);
            let status = CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
            if status != 0 {
                return Err(Error::Encoder(format!(
                    "a frame could not be written to ({status})"
                )));
            }
            let plane = |index: usize, rows: usize| {
                let stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, index);
                let start = CVPixelBufferGetBaseAddressOfPlane(&buffer, index).cast::<u8>();
                (std::slice::from_raw_parts_mut(start, stride * rows), stride)
            };
            let (luma, luma_stride) = plane(0, self.height);
            let (chroma, chroma_stride) = plane(1, self.height / 2);
            fill(Planes {
                luma,
                luma_stride,
                chroma,
                chroma_stride,
            });
            CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
            let [primaries, curve, matrix] = self.colors;
            for (key, value) in [
                (kCVImageBufferColorPrimariesKey, primaries),
                (kCVImageBufferTransferFunctionKey, curve),
                (kCVImageBufferYCbCrMatrixKey, matrix),
                (
                    kCVImageBufferChromaLocationTopFieldKey,
                    kCVImageBufferChromaLocation_Left,
                ),
            ] {
                buffer.set_attachment(key, value, CVAttachmentMode::ShouldPropagate);
            }
            let time = CMTime::new(index as i64, self.fps);
            if !self
                .adaptor
                .appendPixelBuffer_withPresentationTime(&buffer, time)
            {
                return Err(self.failure("the encoder refused a frame"));
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        let (done, finished) = std::sync::mpsc::channel::<()>();
        let told = RcBlock::new(move || {
            let _ = done.send(());
        });
        // SAFETY: the input is this writer's, and the block is kept until
        // the writer has called it or is given up.
        unsafe {
            self.input.markAsFinished();
            self.writer.finishWritingWithCompletionHandler(&told);
            if finished.recv_timeout(PATIENCE).is_err() {
                self.writer.cancelWriting();
                return Err(Error::Encoder("the file was not finished in time".into()));
            }
            if self.writer.status() == AVAssetWriterStatus::Completed {
                Ok(())
            } else {
                Err(self.failure("the file could not be finished"))
            }
        }
    }

    pub fn cancel(self) {
        // SAFETY: a writer that never started ignores the call.
        unsafe { self.writer.cancelWriting() };
    }
}
