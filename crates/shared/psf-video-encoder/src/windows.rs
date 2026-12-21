//! Windows: a video through Media Foundation's sink writer, which finds
//! an encoder (the computer's hardware encoder when it has one), and
//! writes the MP4 file.
//!
//! Each frame is a memory buffer in the encoder's format (NV12 for 8
//! bits, P010 for 10), which this crate fills. The frame's type is marked
//! with the video's colors, so the sink writer converts nothing.

use crate::planes::{plane_bytes, Planes};
use crate::{Codec, Error, Result, Settings, Signal};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use windows::core::{s, w, Interface, GUID, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Media::MediaFoundation::{
    eAVEncH264VProfile_High, eAVEncH265VProfile_Main_420_10, eAVEncH265VProfile_Main_420_8,
    IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSinkWriter,
    MFMediaType_Video, MFNominalRange_16_235, MFTranscodeContainerType_MPEG4,
    MFVideoChromaSubsampling_MPEG2, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoFormat_P010, MFVideoInterlace_Progressive, MFVideoPrimaries_BT2020,
    MFVideoPrimaries_BT709, MFVideoTransFunc_2084, MFVideoTransFunc_709,
    MFVideoTransferMatrix_BT2020_10, MFVideoTransferMatrix_BT709, MFSTARTUP_LITE,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO, MF_MT_AVG_BITRATE,
    MF_MT_CUSTOM_VIDEO_PRIMARIES, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MAX_FRAME_AVERAGE_LUMINANCE_LEVEL,
    MF_MT_MAX_LUMINANCE_LEVEL, MF_MT_MAX_MASTERING_LUMINANCE, MF_MT_MIN_MASTERING_LUMINANCE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_CHROMA_SITING,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_VIDEO_PROFILE, MF_MT_YUV_MATRIX,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING,
    MF_TRANSCODE_CONTAINERTYPE, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

pub(crate) const NAME: Option<&str> = Some("Windows");
pub(crate) const EXTENSIONS: &[&str] = &["mp4", "m4v"];

/// Media Foundation counts time in units of 100 nanoseconds.
const TICKS_A_SECOND: u64 = 10_000_000;

fn words(error: windows::core::Error) -> Error {
    Error::Encoder(format!("{} ({:#010x})", error.message(), error.code().0))
}

/// Media Foundation's functions, found by name when a video is first
/// asked for.
///
/// They are not linked: a Windows without Media Foundation (an N edition
/// without the Media Feature Pack, or a server without the feature) has
/// none of its libraries, and a program that links them does not start
/// there. Found this way, PSF Studio starts, and a video file there needs
/// ffmpeg.
struct Library {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    media_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    memory_buffer: unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT,
    sample: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    encoders: unsafe extern "system" fn(
        GUID,
        u32,
        *const MFT_REGISTER_TYPE_INFO,
        *const MFT_REGISTER_TYPE_INFO,
        *mut *mut Option<IMFActivate>,
        *mut u32,
    ) -> HRESULT,
    sink_writer:
        unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT,
}

/// What Windows answers when Media Foundation's libraries are missing.
const MISSING: &str = "Media Foundation is not installed on this Windows";

/// A function of a loaded library as Windows hands it over, before it is
/// given its type.
type Entry = unsafe extern "system" fn() -> isize;

/// The function `name` of `module`, as the function type `F`.
///
/// SAFETY: `F` is the type of function the library documents for `name`.
unsafe fn found<F: Copy>(module: HMODULE, name: PCSTR) -> std::result::Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<Entry>()) };
    let entry: Entry =
        unsafe { GetProcAddress(module, name) }.ok_or_else(|| MISSING.to_string())?;
    // SAFETY: both are function pointers, of one size.
    Ok(unsafe { std::mem::transmute_copy::<Entry, F>(&entry) })
}

/// The library's functions, or why this computer has none.
fn library() -> Result<&'static Library> {
    static LIBRARY: OnceLock<std::result::Result<Library, String>> = OnceLock::new();
    LIBRARY
        .get_or_init(Library::load)
        .as_ref()
        .map_err(|why| Error::Unavailable(why.clone()))
}

impl Library {
    fn load() -> std::result::Result<Self, String> {
        // SAFETY: the libraries are Windows's own, from its system
        // folder, and stay loaded. Each function is given the type its
        // documentation states.
        unsafe {
            let open = |name: PCWSTR| {
                LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                    .map_err(|_| MISSING.to_string())
            };
            let platform = open(w!("mfplat.dll"))?;
            let read_write = open(w!("mfreadwrite.dll"))?;
            Ok(Self {
                startup: found(platform, s!("MFStartup"))?,
                shutdown: found(platform, s!("MFShutdown"))?,
                attributes: found(platform, s!("MFCreateAttributes"))?,
                media_type: found(platform, s!("MFCreateMediaType"))?,
                memory_buffer: found(platform, s!("MFCreateMemoryBuffer"))?,
                sample: found(platform, s!("MFCreateSample"))?,
                encoders: found(platform, s!("MFTEnumEx"))?,
                sink_writer: found(read_write, s!("MFCreateSinkWriterFromURL"))?,
            })
        }
    }

    /// What `make` made: a COM object of kind `T`.
    ///
    /// SAFETY: `make` fills the pointer it is given with an object of
    /// kind `T`, or fails.
    unsafe fn made<T: Interface>(
        make: impl FnOnce(*mut *mut c_void) -> HRESULT,
    ) -> windows::core::Result<T> {
        let mut raw = std::ptr::null_mut();
        make(&mut raw).ok()?;
        if raw.is_null() {
            return Err(windows::core::Error::empty());
        }
        Ok(unsafe { T::from_raw(raw) })
    }

    fn new_attributes(&self, size: u32) -> windows::core::Result<IMFAttributes> {
        // SAFETY: MFCreateAttributes makes an attribute store.
        unsafe { Self::made(|raw| (self.attributes)(raw, size)) }
    }

    fn new_media_type(&self) -> windows::core::Result<IMFMediaType> {
        // SAFETY: MFCreateMediaType makes a media type.
        unsafe { Self::made(|raw| (self.media_type)(raw)) }
    }

    fn new_memory_buffer(&self, bytes: u32) -> windows::core::Result<IMFMediaBuffer> {
        // SAFETY: MFCreateMemoryBuffer makes a buffer of `bytes`.
        unsafe { Self::made(|raw| (self.memory_buffer)(bytes, raw)) }
    }

    fn new_sample(&self) -> windows::core::Result<IMFSample> {
        // SAFETY: MFCreateSample makes a sample.
        unsafe { Self::made(|raw| (self.sample)(raw)) }
    }

    /// A sink writer of the file `name`, a string that ends in a zero.
    fn new_sink_writer(
        &self,
        name: &[u16],
        options: &IMFAttributes,
    ) -> windows::core::Result<IMFSinkWriter> {
        debug_assert_eq!(name.last(), Some(&0));
        // SAFETY: `name` ends in a zero, no byte stream is given, and
        // `options` lives through the call.
        unsafe {
            Self::made(|raw| {
                (self.sink_writer)(
                    PCWSTR(name.as_ptr()),
                    std::ptr::null_mut(),
                    options.as_raw(),
                    raw,
                )
            })
        }
    }
}

/// Media Foundation, started for as long as this is kept.
struct Session {
    library: &'static Library,
    /// Whether this thread's COM was started here, and so is ended here.
    com: bool,
}

impl Session {
    fn start() -> Result<Self> {
        let library = library()?;
        // SAFETY: starts COM and Media Foundation for this thread; each
        // is ended once in `drop`. A thread that already has COM in
        // another mode keeps it.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(error) = (library.startup)(MF_VERSION, MFSTARTUP_LITE).ok() {
                if com {
                    CoUninitialize();
                }
                return Err(Error::Unavailable(format!(
                    "Windows could not start Media Foundation: {}",
                    error.message()
                )));
            }
            Ok(Self { library, com })
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: ends what `start` began.
        unsafe {
            let _ = (self.library.shutdown)();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

/// The format the encoder writes, and the format of the frames it takes.
fn formats(settings: &Settings) -> (GUID, GUID) {
    let written = match settings.codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
    };
    let taken = match settings.signal {
        Signal::Sdr => MFVideoFormat_NV12,
        Signal::Hdr10 { .. } => MFVideoFormat_P010,
    };
    (written, taken)
}

/// How many encoders this computer has that take `taken` and write
/// `written`.
fn encoders(library: &Library, written: GUID, taken: GUID) -> Result<u32> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: taken,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: written,
    };
    let mut found: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0_u32;
    // SAFETY: Media Foundation fills `found` with `count` encoders, each
    // released here, in memory freed here.
    unsafe {
        let kinds = MFT_ENUM_FLAG_HARDWARE
            | MFT_ENUM_FLAG_SYNCMFT
            | MFT_ENUM_FLAG_ASYNCMFT
            | MFT_ENUM_FLAG_SORTANDFILTER;
        (library.encoders)(
            MFT_CATEGORY_VIDEO_ENCODER,
            kinds.0 as u32,
            &input,
            &output,
            &mut found,
            &mut count,
        )
        .ok()
        .map_err(words)?;
        if !found.is_null() {
            for encoder in std::slice::from_raw_parts_mut(found, count as usize) {
                drop(encoder.take());
            }
            CoTaskMemFree(Some(found.cast()));
        }
    }
    Ok(count)
}

pub(crate) fn check(settings: &Settings) -> Result<()> {
    let session = Session::start()?;
    let (written, taken) = formats(settings);
    if encoders(session.library, written, taken)? > 0 {
        return Ok(());
    }
    let what = match (settings.codec, settings.signal) {
        (_, Signal::Hdr10 { .. }) => "HEVC with 10 bits, which an HDR video needs",
        (Codec::H264, _) => "H.264",
        (Codec::Hevc, _) => "HEVC",
    };
    Err(Error::Unavailable(format!(
        "this computer has no encoder for {what}"
    )))
}

/// Two numbers as Media Foundation keeps a size or a ratio: the first in
/// the upper half.
fn pair(first: u32, second: u32) -> u64 {
    (u64::from(first) << 32) | u64::from(second)
}

/// What both the frames given and the video written are: the size, the
/// rate and the colors.
///
/// SAFETY: `kind` is a media type; every key is set with its own kind of
/// value.
unsafe fn describe(kind: &IMFMediaType, format: GUID, settings: &Settings) -> Result<()> {
    let (primaries, curve, matrix) = match settings.signal {
        Signal::Sdr => (
            MFVideoPrimaries_BT709.0,
            MFVideoTransFunc_709.0,
            MFVideoTransferMatrix_BT709.0,
        ),
        Signal::Hdr10 { .. } => (
            MFVideoPrimaries_BT2020.0,
            MFVideoTransFunc_2084.0,
            MFVideoTransferMatrix_BT2020_10.0,
        ),
    };
    let set = |key: &GUID, value: i32| unsafe { kind.SetUINT32(key, value as u32) };
    unsafe {
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, &format)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.width, settings.height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
    }
    set(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0)?;
    set(&MF_MT_VIDEO_PRIMARIES, primaries)?;
    set(&MF_MT_TRANSFER_FUNCTION, curve)?;
    set(&MF_MT_YUV_MATRIX, matrix)?;
    set(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0)?;
    set(&MF_MT_VIDEO_CHROMA_SITING, MFVideoChromaSubsampling_MPEG2.0)?;
    if let Signal::Hdr10 {
        brightest_nits,
        mastering_nits,
    } = settings.signal
    {
        // A P3 mastering screen with a D65 white: red, green, blue and
        // white as x and y.
        let screen: [f32; 8] = [0.680, 0.320, 0.265, 0.690, 0.150, 0.060, 0.3127, 0.3290];
        let screen: Vec<u8> = screen
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let nits = |value: f32| value.round().clamp(1.0, 10_000.0) as u32;
        unsafe {
            kind.SetBlob(&MF_MT_CUSTOM_VIDEO_PRIMARIES, &screen)?;
            kind.SetUINT32(&MF_MT_MAX_LUMINANCE_LEVEL, nits(brightest_nits))?;
            kind.SetUINT32(&MF_MT_MAX_FRAME_AVERAGE_LUMINANCE_LEVEL, 0)?;
            kind.SetUINT32(&MF_MT_MAX_MASTERING_LUMINANCE, nits(mastering_nits))?;
            // In units of 0.0001 candelas a square metre.
            kind.SetUINT32(&MF_MT_MIN_MASTERING_LUMINANCE, 1)?;
        }
    }
    Ok(())
}

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Self {
        words(error)
    }
}

pub(crate) struct Writer {
    // The sink writer is let go before Media Foundation is ended.
    writer: IMFSinkWriter,
    stream: u32,
    fps: u64,
    height: usize,
    /// The bytes from one row of a plane to the next.
    stride: usize,
    session: Session,
}

impl Writer {
    pub fn start(output: &Path, settings: &Settings) -> Result<Self> {
        let session = Session::start()?;
        let (written, taken) = formats(settings);
        let name: Vec<u16> = output.as_os_str().encode_wide().chain([0]).collect();
        let (profile, stride) = match (settings.codec, settings.signal) {
            (_, Signal::Hdr10 { .. }) => (eAVEncH265VProfile_Main_420_10.0, 2 * settings.width),
            (Codec::Hevc, Signal::Sdr) => (eAVEncH265VProfile_Main_420_8.0, settings.width),
            (Codec::H264, Signal::Sdr) => (eAVEncH264VProfile_High.0, settings.width),
        };
        // SAFETY: the calls are made as Media Foundation documents them:
        // attributes and media types are made, filled and handed to the
        // sink writer, which keeps its own references.
        unsafe {
            let options = session.library.new_attributes(3)?;
            options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            // The frames come as fast as they are drawn, not at the
            // video's pace.
            options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            options.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let writer = session.library.new_sink_writer(&name, &options)?;

            let video = session.library.new_media_type()?;
            describe(&video, written, settings)?;
            video.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate)?;
            video.SetUINT32(&MF_MT_VIDEO_PROFILE, profile as u32)?;
            let stream = writer.AddStream(&video)?;

            let frames = session.library.new_media_type()?;
            describe(&frames, taken, settings)?;
            frames.SetUINT32(&MF_MT_DEFAULT_STRIDE, stride)?;
            writer.SetInputMediaType(stream, &frames, None)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                stream,
                fps: u64::from(settings.fps),
                height: settings.height as usize,
                stride: stride as usize,
                session,
            })
        }
    }

    pub fn push(&mut self, index: u64, fill: &mut dyn FnMut(Planes<'_>)) -> Result<()> {
        let (luma_bytes, chroma_bytes) = plane_bytes(self.height, self.stride, self.stride);
        let bytes = luma_bytes + chroma_bytes;
        let starts = index * TICKS_A_SECOND / self.fps;
        let ends = (index + 1) * TICKS_A_SECOND / self.fps;
        // SAFETY: the buffer holds `bytes`, which are written while it is
        // locked; the sample keeps its own reference to the buffer.
        unsafe {
            let buffer = self.session.library.new_memory_buffer(bytes as u32)?;
            let mut start: *mut u8 = std::ptr::null_mut();
            buffer.Lock(&mut start, None, None)?;
            let (luma, chroma) =
                std::slice::from_raw_parts_mut(start, bytes).split_at_mut(luma_bytes);
            fill(Planes {
                luma,
                luma_stride: self.stride,
                chroma,
                chroma_stride: self.stride,
            });
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes as u32)?;
            let sample = self.session.library.new_sample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(starts as i64)?;
            sample.SetSampleDuration((ends - starts) as i64)?;
            self.writer.WriteSample(self.stream, &sample)?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        // SAFETY: ends the file the writer began.
        unsafe { self.writer.Finalize()? };
        Ok(())
    }

    /// Lets the file go, so it can be removed.
    pub fn cancel(self) {}
}
