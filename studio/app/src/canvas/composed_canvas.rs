//! The canvas's own surface on Windows.
//!
//! GPUI draws a Windows window into an 8-bit sRGB swap chain, so a canvas
//! drawn as an image in that window is SDR. Here the canvas presents to a
//! swap chain of its own, in half floats and scRGB, which Windows shows in
//! HDR and in the display's whole gamut. The swap chain belongs to a
//! DirectComposition surface, which GPUI shows beneath the window's
//! content wherever the canvas's element is painted, as it shows the
//! canvas's view on macOS.
//!
//! Only a Windows window that GPUI draws through DirectComposition, on a
//! GPU with DirectX 12, has such a surface. Every other window draws the
//! canvas as an image ([`super::windows_canvas`]).

use gpui::NativeView;
#[cfg(not(windows))]
use gpui::{App, Window};

/// A canvas that presents to a surface of its own.
pub(super) struct ComposedCanvas {
    /// The surface as an element of the window.
    pub native_view: NativeView,
}

/// What a canvas's own surface is made of.
pub(super) struct Opened {
    pub canvas: ComposedCanvas,
    /// The surface the canvas presents to.
    pub surface: wgpu::Surface<'static>,
    /// A surface made from the window itself. Nothing is presented to it:
    /// the renderer asks it which display the window is on.
    pub window: Option<wgpu::Surface<'static>>,
    /// The window's handle, an `HWND`, to ask Windows whether it
    /// color-manages that display in SDR ([`super::windows_display`]).
    pub window_handle: Option<isize>,
}

/// Opens a surface for a canvas in `window`, or says why the window has
/// none.
#[cfg(not(windows))]
pub(super) fn open(
    _instance: &wgpu::Instance,
    _window: &mut Window,
    _cx: &mut App,
) -> Result<Opened, String> {
    Err("only a Windows window has a surface for the canvas".into())
}

#[cfg(windows)]
pub(super) use windows::open;

#[cfg(windows)]
mod windows {
    use super::{ComposedCanvas, Opened};
    use gpui::{App, NativeView, Window};
    use raw_window_handle::{
        HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowsDisplayHandle,
    };
    use std::ffi::c_void;
    use std::ptr::NonNull;

    /// `COMPOSITIONOBJECT_ALL_ACCESS`.
    const ALL_ACCESS: u32 = 0x0003;

    #[link(name = "dcomp")]
    unsafe extern "system" {
        fn DCompositionCreateSurfaceHandle(
            desired_access: u32,
            security_attributes: *const c_void,
            surface_handle: *mut *mut c_void,
        ) -> i32;
    }

    pub(in super::super) fn open(
        instance: &wgpu::Instance,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Opened, String> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the function writes one handle to `handle`, and takes no
        // security attributes.
        let result =
            unsafe { DCompositionCreateSurfaceHandle(ALL_ACCESS, std::ptr::null(), &mut handle) };
        let handle = NonNull::new(handle)
            .filter(|_| result >= 0)
            .ok_or_else(|| format!("Windows made no composition surface ({result:#x})"))?;
        // The handle is never closed. GPUI's visual and the render thread's
        // swap chain both read it, and neither reports when it has finished
        // with it. A window opens one handle, so this keeps a few open.
        //
        // SAFETY: `handle` is a composition surface handle, which is what a
        // Windows window takes for a native view, and it stays open.
        let native_view = unsafe { NativeView::new(handle, window, cx) }
            .map_err(|error| format!("the window shows no surface of the canvas's: {error}"))?;
        // SAFETY: `handle` is a live composition surface handle, and stays
        // open for as long as the surface made from it.
        let surface = unsafe {
            instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::SurfaceHandle(handle.as_ptr()))
        }
        .map_err(|error| format!("the GPU made no surface for the canvas: {error}"))?;
        Ok(Opened {
            canvas: ComposedCanvas { native_view },
            surface,
            window: window_surface(instance, window),
            window_handle: match HasWindowHandle::window_handle(window)
                .map(|handle| handle.as_raw())
            {
                Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                _ => None,
            },
        })
    }

    /// A surface made from `window` itself, to ask which display it is on.
    fn window_surface(
        instance: &wgpu::Instance,
        window: &Window,
    ) -> Option<wgpu::Surface<'static>> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: the window outlives the canvas, whose render thread is the
        // only reader of this surface, and nothing is presented to it.
        unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::Win32(handle),
            })
        }
        .ok()
    }
}
