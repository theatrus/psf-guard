//! The disk volume a path is on, and how full it is against a limit.

use std::path::Path;

use psf_stacking::hosted::volume_usage;

/// How far below the limit a cull brings the volume, so the next preview
/// does not start another.
pub const HEADROOM_PERCENT: f64 = 2.0;

/// Current volume use and bytes needed to reach two points below a limit.
pub fn usage_for_path(path: &Path, limit: u8) -> Option<(f64, u64)> {
    volume_usage(path).map(|usage| {
        (
            usage.percent(),
            usage.bytes_over((f64::from(limit).min(100.0) - HEADROOM_PERCENT).max(0.0)),
        )
    })
}

/// The device number of the volume holding `path`.
#[cfg(unix)]
pub fn device_of(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|metadata| metadata.dev())
}

/// The serial number of the volume holding `path`, which Windows gives in
/// place of a device number.
#[cfg(windows)]
pub fn device_of(path: &Path) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    };
    // Opened as `fs::metadata` opens it: no access asked, and a folder may
    // be opened only with backup semantics.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: BY_HANDLE_FILE_INFORMATION is plain data, valid when zeroed.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a handle that stays open until the call returns, and a struct
    // for the call to fill.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some(u64::from(info.dwVolumeSerialNumber))
}

#[cfg(not(any(unix, windows)))]
pub fn device_of(_path: &Path) -> Option<u64> {
    None
}
