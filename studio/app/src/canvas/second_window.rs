//! The second window: another canvas of the open picture, for a second
//! display.
//!
//! The window has the picture and nothing else: no tree, no inspector and
//! no tools. A bar at its top chooses what it shows. It follows the row
//! selected in the main window, as the main window's own panes do; or it
//! shows the final picture whatever is selected; or it stays on what it
//! shows now, pinned. It has the main window's ways of dividing a canvas,
//! except the wipe, and its own pan and zoom.
//!
//! Both windows draw from one renderer, so a tile is loaded once for both
//! (`psf_studio_render::CanvasId`). On macOS each window has a present
//! thread. On Windows each window receives its own frames as GPUI images.

use super::icons;
use super::panes::{BACKGROUND, CONTROL, PANE, QUIET, TEXT};
use super::top_bar::{icon_button, Look};
#[cfg(not(target_os = "macos"))]
use super::windows_canvas;
use super::{CanvasHandle, CanvasState, SecondCanvasTarget, Studio};
use crate::studio_model::{panes, Place, Split};
#[cfg(target_os = "macos")]
use gpui::NativeView;
use gpui::{
    canvas, div, prelude::*, px, rgb, size, AnyElement, Bounds, Context, Entity, FocusHandle,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, WeakEntity, Window, WindowBounds, WindowOptions,
};
#[cfg(target_os = "macos")]
use objc2::rc::{Allocated, Retained};
#[cfg(target_os = "macos")]
use objc2::runtime::AnyObject;
#[cfg(target_os = "macos")]
use objc2::{class, msg_send};
#[cfg(target_os = "macos")]
use raw_window_handle::{
    AppKitDisplayHandle, AppKitWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use std::cell::Cell;
#[cfg(target_os = "macos")]
use std::ptr::NonNull;
use std::rc::Rc;

/// What the second window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum SecondShows {
    /// The row selected in the main window, as that window's panes do.
    #[default]
    Selection,
    /// The final picture, whatever is selected.
    Final,
    /// What it showed when it was pinned.
    Pinned(Vec<Place>),
}

/// The second window's choices, kept by the main window, which builds
/// both windows' scenes.
pub(super) struct SecondView {
    pub shows: SecondShows,
    pub split: Split,
    /// The open window, until it closes.
    window: Option<WeakEntity<SecondWindow>>,
    /// GPUI can create the window before the task returns its handle.
    pending: Option<PendingWindow>,
    /// Set to open the window (`true`) or close it, where that is asked
    /// with no `Context` in hand: a key, or the control socket.
    pub wanted: Option<bool>,
}

impl Default for SecondView {
    fn default() -> Self {
        Self {
            shows: SecondShows::default(),
            // One pane: the window is for looking at one picture large.
            split: Split::One,
            window: None,
            pending: None,
            wanted: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PendingWindow {
    Show,
    CloseOnArrival,
}

impl SecondView {
    fn begin_open(&mut self) -> bool {
        self.pending.replace(PendingWindow::Show).is_none()
    }

    fn request_close(&mut self) {
        if self.pending.is_some() {
            self.pending = Some(PendingWindow::CloseOnArrival);
        }
    }

    pub fn open(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.upgrade().is_some())
    }
}

impl Studio {
    /// What the second window's panes show, left to right; none while it
    /// is closed.
    pub(super) fn second_places(&self) -> Vec<Place> {
        if !self.second.open() {
            return Vec::new();
        }
        match &self.second.shows {
            SecondShows::Selection => {
                panes(self.second.split, &self.selected_place(), &self.document)
            }
            SecondShows::Final => vec![Place::Final],
            SecondShows::Pinned(places) => places.clone(),
        }
    }

    /// Opens the second window, or brings it forward when it is open.
    pub(super) fn open_second_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.second.window.as_ref().and_then(WeakEntity::upgrade) {
            let handle = window.read(cx).handle;
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            return;
        }
        if !self.second.begin_open() {
            return;
        }
        let (canvas, studio) = (self.canvas.clone(), cx.entity());
        // A second window has a surface of its own for the canvas where
        // the main window has one: the renderer then presents to surfaces.
        #[cfg(not(target_os = "macos"))]
        let instance = self.composed.is_some().then(|| self.instance.clone());
        #[cfg(target_os = "macos")]
        let instance = self.instance.clone();
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    SecondWindow::new(
                        studio,
                        canvas,
                        #[cfg(target_os = "macos")]
                        &instance,
                        #[cfg(not(target_os = "macos"))]
                        instance.as_ref(),
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |studio, cx| {
                if studio.second.pending.take() == Some(PendingWindow::CloseOnArrival) {
                    if let Ok(handle) = opened {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                }
                let window = opened.and_then(|handle| handle.entity(cx));
                match window {
                    Ok(window) => {
                        studio.second.window = Some(window.downgrade());
                        studio.refresh_canvas();
                    }
                    Err(error) => studio.say(&format!("The second window did not open: {error}.")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Closes the second window, when it is open.
    pub(super) fn close_second_window(&mut self, cx: &mut Context<Self>) {
        self.second.request_close();
        if let Some(window) = self
            .second
            .window
            .take()
            .and_then(|window| window.upgrade())
        {
            let handle = window.read(cx).handle;
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Opens or closes the second window as a key or the control socket
    /// asked.
    pub(super) fn follow_second_wanted(&mut self, cx: &mut Context<Self>) {
        match self.second.wanted.take() {
            Some(true) => self.open_second_window(cx),
            Some(false) => self.close_second_window(cx),
            None => {}
        }
    }

    /// The second window for the control socket: whether it is open, what
    /// it shows and how its canvas is divided.
    pub(super) fn control_second(&self) -> serde_json::Value {
        let document = &self.document;
        let (surface, zoom, center, scenes) = self.canvas.read(|shared| {
            shared
                .second
                .as_ref()
                .map_or(((0, 0), 0.0, [0.0; 2], 0), |canvas| {
                    (
                        canvas.surface_size,
                        canvas.view.zoom,
                        canvas.view.center,
                        canvas.scenes.len(),
                    )
                })
        });
        serde_json::json!({
            "open": self.second.open(),
            "surface": [surface.0, surface.1],
            "zoom": zoom,
            "center": center,
            "scenes": scenes,
            "shows": match &self.second.shows {
                SecondShows::Selection => "selection",
                SecondShows::Final => "final",
                SecondShows::Pinned(_) => "pinned",
            },
            "split": self.second.split,
            "panes": self
                .second_places()
                .iter()
                .map(|place| place.label(document))
                .collect::<Vec<_>>(),
        })
    }

    /// Opens or closes the second window and sets what it shows, for the
    /// control socket: `open`, `shows` ("selection", "final" or "pinned")
    /// and `split`, each optional.
    pub(super) fn control_set_second(
        &mut self,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        if let Some(open) = params["open"].as_bool() {
            self.second.wanted = Some(open);
        }
        if !params["split"].is_null() {
            let split = serde_json::from_value::<Split>(params["split"].clone())
                .map_err(|error| format!("`split` is not a split: {error}"))?;
            if split == Split::Wipe {
                return Err("the second window has no wipe".into());
            }
            self.set_second_split(split);
        }
        match params["shows"].as_str() {
            Some("selection") => self.set_second_shows(SecondShows::Selection),
            Some("final") => self.set_second_shows(SecondShows::Final),
            Some("pinned") => {
                let places = self.second_places();
                if places.is_empty() {
                    return Err("the second window is not open, so it shows nothing to pin".into());
                }
                self.set_second_shows(SecondShows::Pinned(places));
            }
            Some(other) => return Err(format!("unknown `shows`: {other}")),
            None => {}
        }
        Ok(self.control_second())
    }

    /// Changes what the second window shows.
    fn set_second_shows(&mut self, shows: SecondShows) {
        // A pin keeps the view with the panes it pins.
        let refit = !matches!(shows, SecondShows::Pinned(_));
        self.second.shows = shows;
        self.canvas.edit_second(|canvas| canvas.refit = refit);
        self.refresh_canvas();
    }

    /// Divides the second window's canvas another way. A pinned view goes
    /// back to following the selection, since its panes were another
    /// split's.
    fn set_second_split(&mut self, split: Split) {
        self.second.split = split;
        if matches!(self.second.shows, SecondShows::Pinned(_)) {
            self.second.shows = SecondShows::Selection;
        }
        self.canvas.edit_second(|canvas| canvas.refit = true);
        self.refresh_canvas();
    }
}

/// The second window's view.
pub(super) struct SecondWindow {
    studio: Entity<Studio>,
    canvas: CanvasHandle,
    #[cfg(target_os = "macos")]
    native_view: NativeView,
    /// Keeps the `NSView` that wgpu draws into alive.
    #[cfg(target_os = "macos")]
    _ns_view: Retained<AnyObject>,
    #[cfg(not(target_os = "macos"))]
    canvas_image: Option<std::sync::Arc<gpui::RenderImage>>,
    /// The canvas's own surface, where the window has one. Without it the
    /// canvas is drawn as `canvas_image`.
    #[cfg(not(target_os = "macos"))]
    composed: Option<super::composed_canvas::ComposedCanvas>,
    handle: gpui::AnyWindowHandle,
    focus: FocusHandle,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    scale_factor: f32,
    /// Where a drag that pans was last, while one is under way.
    panning: Option<Point<Pixels>>,
    /// The view a double click left for 100%: its zoom and its centre.
    before_hundred: Option<(f64, [f64; 2])>,
}

impl SecondWindow {
    fn new(
        studio: Entity<Studio>,
        canvas: CanvasHandle,
        #[cfg(target_os = "macos")] instance: &wgpu::Instance,
        #[cfg(not(target_os = "macos"))] instance: Option<&wgpu::Instance>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("PSF Studio: second window");
        let handle = window.window_handle();
        let id = handle.window_id();
        // SAFETY: `NSView` is an AppKit class, windows are opened on the main
        // thread, and the new view is in no other view hierarchy.
        #[cfg(target_os = "macos")]
        let (native_view, ns_view) = unsafe {
            let view: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
            let view: Retained<AnyObject> = msg_send![view, init];
            let native_view = NativeView::new(NonNull::from(&*view).cast(), window, cx)
                .expect("macOS windows composite native views");
            (native_view, view)
        };
        #[cfg(target_os = "macos")]
        native_view.set_background(rgb(0x08080a), cx);
        // SAFETY: the view outlives the surface: this window holds the view
        // until it closes, and closing it closes the canvas first.
        #[cfg(target_os = "macos")]
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::AppKit(AppKitWindowHandle::new(
                    NonNull::from(&*ns_view).cast(),
                )),
            })
        };
        #[cfg(target_os = "macos")]
        match surface {
            Ok(surface) => canvas.set_second(id, Some(SecondCanvasTarget::Surface(surface))),
            Err(error) => eprintln!("the second window has no surface: {error}"),
        }
        #[cfg(not(target_os = "macos"))]
        let composed =
            match instance.map(|instance| super::composed_canvas::open(instance, window, cx)) {
                Some(Ok(opened)) => {
                    canvas.set_second(id, Some(SecondCanvasTarget::Surface(opened.surface)));
                    Some(opened.canvas)
                }
                other => {
                    if let Some(Err(error)) = other {
                        eprintln!(
                            "The second window's canvas is drawn in the window, in SDR: {error}."
                        );
                    }
                    let frames = windows_canvas::frames(window, cx, |view| &mut view.canvas_image);
                    canvas.set_second(id, Some(SecondCanvasTarget::Image(frames)));
                    None
                }
            };
        // The bar's words follow the main window's selection.
        cx.observe(&studio, |_, _, cx| cx.notify()).detach();
        // Closing the window closes its canvas.
        cx.on_release(move |view, cx| {
            view.canvas.set_second(id, None);
            view.studio.update(cx, |_, cx| cx.notify());
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            studio,
            canvas,
            #[cfg(target_os = "macos")]
            native_view,
            #[cfg(target_os = "macos")]
            _ns_view: ns_view,
            #[cfg(not(target_os = "macos"))]
            canvas_image: None,
            #[cfg(not(target_os = "macos"))]
            composed,
            handle,
            focus,
            canvas_bounds: Rc::default(),
            scale_factor: window.scale_factor(),
            panning: None,
            before_hundred: None,
        }
    }

    /// A window position in the canvas's own pixels.
    fn on_canvas(&self, position: Point<Pixels>) -> [f64; 2] {
        let bounds = self.canvas_bounds.get();
        let scale = f64::from(self.scale_factor);
        [
            f64::from(position.x - bounds.origin.x) * scale,
            f64::from(position.y - bounds.origin.y) * scale,
        ]
    }

    /// The document point under a window position, in the pane it is over.
    fn to_document(&self, position: Point<Pixels>) -> [f64; 2] {
        let [x, y] = self.on_canvas(position);
        self.canvas.read(|shared| {
            let Some(canvas) = shared.second.as_ref() else {
                return [0.0, 0.0];
            };
            let (at, _) = Studio::pane_under(canvas, canvas.scenes.len().max(1), [x, y]);
            let pane = canvas.pane(at);
            canvas.document_at([
                x - pane[0] as f64 - pane[2] as f64 / 2.0,
                y - pane[1] as f64 - pane[3] as f64 / 2.0,
            ])
        })
    }

    fn edit(&self, edit: impl FnOnce(&mut CanvasState)) {
        self.canvas.edit_second(edit);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // A double click goes between 100% and the view before it, as in
        // the main window.
        if event.click_count == 2 {
            let at = self.to_document(event.position);
            let before = self.before_hundred.take();
            let mut left = None;
            self.edit(|canvas| {
                let zoom = canvas.view.zoom;
                if (zoom - 1.0).abs() > 1e-3 {
                    left = Some((zoom, canvas.view.center));
                    canvas.zoom_about(at, 1.0 / zoom);
                } else if let Some((zoom, center)) = before {
                    canvas.view.zoom = canvas.allowed_zoom(zoom);
                    canvas.view.center = center;
                } else {
                    canvas.fit();
                }
            });
            self.before_hundred = left;
            self.panning = None;
            cx.notify();
            return;
        }
        self.panning = Some(event.position);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(last) = self.panning else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.panning = None;
            return;
        }
        let scale = f64::from(self.scale_factor);
        let by = [
            f64::from(event.position.x - last.x) * scale,
            f64::from(event.position.y - last.y) * scale,
        ];
        self.panning = Some(event.position);
        self.edit(|canvas| canvas.pan_by(by));
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.panning = None;
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.to_document(event.position);
        let scale = f64::from(self.scale_factor);
        let (delta, zooms) = (event.delta, event.modifiers.secondary(cx));
        self.edit(|canvas| match delta {
            // A trackpad scroll pans; with a modifier, or from a wheel, it
            // zooms.
            ScrollDelta::Pixels(delta) if !zooms => {
                canvas.pan_by([f64::from(delta.x) * scale, f64::from(delta.y) * scale]);
            }
            delta => {
                let steps = match delta {
                    ScrollDelta::Pixels(delta) => f64::from(delta.y) * 0.01,
                    ScrollDelta::Lines(delta) => f64::from(delta.y) * 0.25,
                };
                canvas.zoom_about(anchor, steps.exp());
            }
        });
        cx.notify();
    }

    fn pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.canvas_bounds.get().contains(&event.position) {
            return;
        }
        let anchor = self.to_document(event.position);
        let factor = f64::from(event.delta).exp();
        self.edit(|canvas| canvas.zoom_about(anchor, factor));
        cx.notify();
    }

    /// An icon button of the bar, as the main window's top bar has them.
    fn button(
        id: &'static str,
        drawing: &'static str,
        look: Look,
        name: &'static str,
        what: &'static str,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        icon_button(id, drawing, look, name, what)
            .on_click(cx.listener(move |this, _, _, cx| {
                act(this, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Changes the main window's record of what this window shows.
    fn tell_studio(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Studio) + 'static) {
        self.studio.update(cx, |studio, cx| {
            change(studio);
            cx.notify();
        });
    }

    /// The bar: what the window shows, how its canvas is divided, and the
    /// zoom.
    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let (shows, split, places, document) = {
            let studio = self.studio.read(cx);
            (
                studio.second.shows.clone(),
                studio.second.split,
                studio.second_places(),
                studio.document.clone(),
            )
        };
        let shown: Vec<String> = places.iter().map(|place| place.label(&document)).collect();
        let pinned = matches!(shows, SecondShows::Pinned(_));
        let (zoom, fit, fill) = self.canvas.read(|shared| {
            shared.second.as_ref().map_or((1.0, 1.0, 1.0), |canvas| {
                (canvas.view.zoom, canvas.fit_zoom(), canvas.fill_zoom())
            })
        });
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1e-9);
        let gap = || div().flex_none().w(px(1.0)).h(px(16.0)).bg(rgb(CONTROL));
        div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(rgb(PANE))
            .text_color(rgb(TEXT))
            .child(Self::button(
                "second-selection",
                icons::FOLLOW_SELECTION,
                Look::Mode(shows == SecondShows::Selection),
                "Follow selection",
                "The row selected in the main window",
                cx,
                |this, cx| {
                    this.tell_studio(cx, |studio| {
                        studio.set_second_shows(SecondShows::Selection);
                    })
                },
            ))
            .child(Self::button(
                "second-final",
                icons::FINAL_PICTURE,
                Look::Mode(shows == SecondShows::Final),
                "Final picture",
                "Whatever is selected",
                cx,
                |this, cx| {
                    this.tell_studio(cx, |studio| {
                        studio.set_second_shows(SecondShows::Final);
                    })
                },
            ))
            .child(Self::button(
                "second-pin",
                icons::PIN,
                Look::Toggle(pinned),
                "Pin",
                "Keep the current row",
                cx,
                move |this, cx| {
                    this.tell_studio(cx, move |studio| {
                        let shows = if pinned {
                            SecondShows::Selection
                        } else {
                            SecondShows::Pinned(studio.second_places())
                        };
                        studio.set_second_shows(shows);
                    });
                },
            ))
            .child(gap())
            .child(Self::button(
                "second-one",
                icons::PANES_ONE,
                Look::Mode(split == Split::One),
                "Selected row only",
                "One pane",
                cx,
                |this, cx| this.tell_studio(cx, |studio| studio.set_second_split(Split::One)),
            ))
            .child(Self::button(
                "second-with-picture",
                icons::PANES_WITH_FINAL,
                Look::Mode(split == Split::WithPicture),
                "Selected row and final picture",
                "Two panes",
                cx,
                |this, cx| {
                    this.tell_studio(cx, |studio| studio.set_second_split(Split::WithPicture));
                },
            ))
            .child(Self::button(
                "second-before-after",
                icons::PANES_BEFORE_AFTER,
                Look::Mode(split == Split::BeforeAndAfter),
                "Before, selected row and final picture",
                "Three panes",
                cx,
                |this, cx| {
                    this.tell_studio(cx, |studio| studio.set_second_split(Split::BeforeAndAfter));
                },
            ))
            .child(gap())
            .child(Self::button(
                "second-fit",
                icons::ZOOM_FIT,
                Look::Mode(same(zoom, fit)),
                "Fit",
                "Show the whole picture",
                cx,
                |this, _| this.edit(CanvasState::fit),
            ))
            .child(Self::button(
                "second-fill",
                icons::ZOOM_FILL,
                Look::Mode(same(zoom, fill) && !same(fit, fill)),
                "Fill",
                "Fill the pane",
                cx,
                |this, _| this.edit(CanvasState::fill),
            ))
            .child(Self::button(
                "second-hundred",
                icons::ZOOM_ACTUAL,
                Look::Mode(same(zoom, 1.0)),
                "100%",
                "One picture pixel per screen pixel",
                cx,
                |this, _| this.edit(|canvas| canvas.view.zoom = canvas.allowed_zoom(1.0)),
            ))
            .child(gap())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child(shown.join("  |  ")),
            )
            .into_any_element()
    }
}

impl Render for SecondWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale_factor = window.scale_factor();
        let scale_factor = self.scale_factor;
        let canvas_bounds = self.canvas_bounds.clone();
        let handle = self.canvas.clone();
        #[cfg(target_os = "macos")]
        let bitmap = Some(self.native_view.clone().into_any_element());
        #[cfg(not(target_os = "macos"))]
        let bitmap = match &self.composed {
            // A canvas that could not render explains why in the window.
            Some(composed) if !self.canvas.read(|shared| shared.readout.error.is_some()) => {
                Some(composed.native_view.clone().into_any_element())
            }
            _ => windows_canvas::element(&self.canvas, self.canvas_image.as_ref()),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                // The zoom keys of the main window, and F for full screen.
                let done = match super::zoom::zoom_key(&event.keystroke) {
                    Some(super::zoom::ZoomKey::Toggle) => {
                        this.edit(|canvas| {
                            let fit = canvas.fit_zoom();
                            if (canvas.view.zoom - fit).abs() <= 1e-3 * fit {
                                canvas.view.zoom = canvas.allowed_zoom(1.0);
                            } else {
                                canvas.fit();
                            }
                        });
                        true
                    }
                    Some(super::zoom::ZoomKey::Fit) => {
                        this.edit(|canvas| canvas.fit());
                        true
                    }
                    Some(super::zoom::ZoomKey::Fill) => {
                        this.edit(|canvas| canvas.fill());
                        true
                    }
                    Some(super::zoom::ZoomKey::Hundred) => {
                        this.edit(|canvas| canvas.view.zoom = canvas.allowed_zoom(1.0));
                        true
                    }
                    Some(super::zoom::ZoomKey::In) => {
                        this.edit(|canvas| {
                            canvas.view.zoom = canvas.allowed_zoom(canvas.view.zoom * 1.5);
                        });
                        true
                    }
                    Some(super::zoom::ZoomKey::Out) => {
                        this.edit(|canvas| {
                            canvas.view.zoom = canvas.allowed_zoom(canvas.view.zoom / 1.5);
                        });
                        true
                    }
                    None if event.keystroke.key == "f" && !event.keystroke.modifiers.modified() => {
                        window.toggle_fullscreen();
                        true
                    }
                    None => false,
                };
                if done {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(self.bar(cx))
            .child(
                div().flex_1().w_full().relative().children(bitmap).child(
                    // In front of the picture, so GPUI receives the
                    // mouse there. It also reports the canvas's size.
                    div()
                        .absolute()
                        .size_full()
                        .top_0()
                        .left_0()
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                        .on_mouse_move(cx.listener(Self::mouse_move))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                        .on_scroll(cx.listener(Self::scroll))
                        .capture_pinch(cx.listener(Self::pinch))
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    canvas_bounds.set(bounds);
                                    let size = (
                                        (f32::from(bounds.size.width) * scale_factor).round()
                                            as u32,
                                        (f32::from(bounds.size.height) * scale_factor).round()
                                            as u32,
                                    );
                                    let known = handle.read(|shared| {
                                        shared.second.as_ref().map(|canvas| canvas.surface_size)
                                    });
                                    if known.is_some_and(|known| known != size) {
                                        handle.edit_second(|canvas| canvas.surface_size = size);
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .size_full(),
                        ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_requests_share_one_window_and_honor_the_last_request() {
        let mut view = SecondView::default();
        view.request_close();
        assert!(view.begin_open());
        assert!(!view.begin_open());
        view.request_close();
        assert_eq!(view.pending, Some(PendingWindow::CloseOnArrival));
        assert!(!view.begin_open());
        assert_eq!(view.pending.take(), Some(PendingWindow::Show));
        assert!(view.begin_open());
    }
}
