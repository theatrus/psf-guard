//! Whether Windows color-manages the display a window is on while that
//! display is in SDR.
//!
//! The canvas presents half floats in scRGB. In HDR mode Windows converts
//! them to the display's colors. In SDR it does so only while the display's
//! advanced color runs in its wide-color mode, which Windows 11 turns on with
//! Automatic color management. Then the canvas can map the picture into
//! Display P3 on a wide-gamut display; otherwise Windows shows the surface's
//! values as they are, and the canvas maps the picture into sRGB.

/// Whether the display `window` is on shows color-managed wide color in
/// SDR. `false` when Windows does not say, as before Windows 11 22H2.
#[cfg(windows)]
pub(super) fn wide_color_in_sdr(window: isize) -> bool {
    imp::wide_color_in_sdr(window).unwrap_or(false)
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        QDC_ONLY_ACTIVE_PATHS,
    };
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };

    /// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2`, from Windows 11
    /// 22H2, which windows-sys does not declare.
    const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
    /// `DISPLAYCONFIG_ADVANCED_COLOR_MODE_WCG`: advanced color in SDR, with
    /// wide color.
    const MODE_WIDE_COLOR: u32 = 1;

    /// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`: its bit fields are one
    /// `u32`, and its encoding and mode are `u32` enumerations.
    #[repr(C)]
    struct AdvancedColorInfo2 {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        flags: u32,
        color_encoding: u32,
        bits_per_color_channel: u32,
        active_color_mode: u32,
    }

    pub(super) fn wide_color_in_sdr(window: isize) -> Option<bool> {
        let device = monitor_device(window as HWND)?;
        // SAFETY: each call is given buffers of the sizes it is told, and
        // headers whose type and size match the structure that holds them.
        unsafe {
            let (mut paths, mut modes) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
                != ERROR_SUCCESS
            {
                return None;
            }
            let mut path_info = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); paths as usize];
            let mut mode_info = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); modes as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path_info.as_mut_ptr(),
                &mut modes,
                mode_info.as_mut_ptr(),
                std::ptr::null_mut(),
            ) != ERROR_SUCCESS
            {
                return None;
            }
            path_info.truncate(paths as usize);
            for path in &path_info {
                let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
                source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                source.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                source.header.adapterId = path.sourceInfo.adapterId;
                source.header.id = path.sourceInfo.id;
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0
                    || !same_name(&source.viewGdiDeviceName, &device)
                {
                    continue;
                }
                let mut info: AdvancedColorInfo2 = std::mem::zeroed();
                info.header.r#type = GET_ADVANCED_COLOR_INFO_2;
                info.header.size = std::mem::size_of::<AdvancedColorInfo2>() as u32;
                info.header.adapterId = path.targetInfo.adapterId;
                info.header.id = path.targetInfo.id;
                if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
                    return None;
                }
                return Some(info.active_color_mode == MODE_WIDE_COLOR);
            }
        }
        None
    }

    /// The GDI device name, such as `\\.\DISPLAY1`, of the monitor most of
    /// `window` is on.
    fn monitor_device(window: HWND) -> Option<[u16; 32]> {
        // SAFETY: the structure's size is set as GetMonitorInfoW requires.
        unsafe {
            let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            (GetMonitorInfoW(
                monitor,
                (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
            ) != 0)
                .then_some(info.szDevice)
        }
    }

    /// Whether two NUL-terminated wide names are the same.
    fn same_name(a: &[u16], b: &[u16]) -> bool {
        let text = |name: &[u16]| {
            let end = name
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(name.len());
            name[..end].to_vec()
        };
        text(a) == text(b)
    }
}
