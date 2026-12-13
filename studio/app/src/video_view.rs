//! The video mode on screen: the preview, the buttons that play it, the
//! timeline of the fly-through's stops or the steps video's key frames,
//! and a panel of the selected one's settings, the video's settings and
//! its export.
//!
//! The mode covers the canvas and the panels beside it. `video.rs` holds
//! what it shows and does the work.

use super::panes::{BACKGROUND, CONTROL, PANE, QUIET, SELECTED, TEXT};
use super::top_bar::tip;
use super::video::{
    clock, Field, VideoEncoder, VideoKind, WritingNow, KEY_BEFORE_SLIDER, KEY_SLIDERS, STOP_SLIDERS,
};
use super::{Drag, SliderId, Studio};
use crate::studio_model::{
    distance_words, KeyView, ParallaxVideo, ShownUpTo, StepChange, StepDetail, StepsVideo,
    VideoFrame, STACKS_NAME,
};
use gpui::{
    canvas, div, img, prelude::*, px, relative, rgb, AnyElement, Context, MouseButton,
    MouseDownEvent, ObjectFit, PathPromptOptions, Pixels, Point, SharedString,
};
use psf_studio_scene::parallax_video::{computer_extensions, VideoFile, VideoFormat};
use uuid::Uuid;

/// A hold on the timeline that no stop is selected for.
const HOLD: u32 = 0x4a4f57;
/// The ground behind the preview.
pub(super) const SCREEN: u32 = 0x08080a;

/// When the camera reaches each stop and leaves it, as the stops give it:
/// what the timeline shows until a camera has been fitted.
fn stop_times(video: &ParallaxVideo) -> Vec<(f64, f64)> {
    let mut clock = 0.0;
    video
        .stops
        .iter()
        .enumerate()
        .map(|(at, stop)| {
            if at > 0 {
                clock += f64::from(stop.travel);
            }
            let arrive = clock;
            clock += f64::from(stop.hold);
            (arrive, clock)
        })
        .collect()
}

/// The part of `area`, a width and height, that a frame of `frame` pixels
/// fills when it is fitted inside: its left, top, width and height.
fn fitted(area: (f32, f32), frame: (usize, usize)) -> [f32; 4] {
    let (frame_width, frame_height) = (frame.0.max(1) as f32, frame.1.max(1) as f32);
    let scale = (area.0 / frame_width).min(area.1 / frame_height);
    let (width, height) = (frame_width * scale, frame_height * scale);
    [
        (area.0 - width) / 2.0,
        (area.1 - height) / 2.0,
        width,
        height,
    ]
}

/// What the timeline shows of a video of either kind.
struct Marks {
    /// Each stop or key frame's id and name.
    marks: Vec<(Uuid, String)>,
    /// When the video reaches each and leaves it, in seconds. A
    /// fly-through that loops has one more time than stops.
    times: Vec<(f64, f64)>,
    /// The place of the selected one.
    selected: Option<usize>,
}

/// The file name endings as a sentence's list: `.mp4, .mov or .mkv`.
fn endings(extensions: &[&str]) -> String {
    let names: Vec<String> = extensions.iter().map(|name| format!(".{name}")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// What the export panel's help explains: the formats offered, the file
/// names the encoder `used` writes, and the Encoder choice when it is
/// shown.
fn export_help(hdr_picture: bool, used: Option<VideoEncoder>, choice: bool) -> String {
    // The computer's encoder takes as long for either.
    let hevc = if used == Some(VideoEncoder::Computer) {
        "HEVC makes a smaller file."
    } else {
        "HEVC makes a smaller file and takes longer."
    };
    let formats = if hdr_picture {
        format!("H.264 plays everywhere. {hevc} HDR keeps the picture's highlights above white: it is an HDR10 video, HEVC in 10 bits, for an HDR screen. H.264, HEVC and the PNG frames are SDR: the highlights are compressed to fit below white.")
    } else {
        format!("H.264 plays everywhere. {hevc} An HDR picture can also be saved as an HDR video: turn on HDR in the top bar or under Final picture.")
    };
    let names = match used {
        Some(VideoEncoder::Computer) => endings(computer_extensions()),
        _ => endings(&["mp4", "mov", "mkv"]),
    };
    let encoder = if choice {
        format!(
            " Encoder chooses what writes the file: {}'s own encoder, which is faster, or ffmpeg, which also writes .mkv.",
            VideoEncoder::Computer.name()
        )
    } else {
        String::new()
    };
    format!("{formats} The video's name decides its kind: {names}.{encoder}")
}

impl Studio {
    /// The stop times the timeline shows: as filmed while those are of
    /// the stops as they are, else as the stops give them.
    fn video_stop_times(&self, video: &ParallaxVideo) -> Vec<(f64, f64)> {
        match self.video_facts() {
            Some(facts) if facts.stop_times.len() >= video.stops.len() => facts.stop_times.clone(),
            _ => stop_times(video),
        }
    }

    /// The place in the frame under `position`, as shares of the frame's
    /// width and height. `None` outside the frame.
    fn video_frame_place(&self, position: Point<Pixels>) -> Option<[f64; 2]> {
        let bounds = self.video.screen.get();
        let size = self.video.shown.as_ref()?.size;
        let frame = (size.0.max(1), size.1.max(1));
        let area = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let [left, top, width, height] = fitted(area, frame);
        let x = (f32::from(position.x - bounds.origin.x) - left) / width.max(1.0);
        let y = (f32::from(position.y - bounds.origin.y) - top) / height.max(1.0);
        ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y))
            .then_some([f64::from(x), f64::from(y)])
    }

    /// Shows the frame under the pointer on the timeline.
    pub(super) fn video_time_dragged(&mut self, position: Point<Pixels>) {
        let bounds = self.video.track.get();
        let share = f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.0);
        let seconds = f64::from(share.clamp(0.0, 1.0)) * self.video_length();
        self.show_video_at(seconds);
    }

    /// A key pressed while the video mode is open and no field is being
    /// typed in. Returns whether the key was the mode's.
    pub(super) fn press_video_key(&mut self, keystroke: &gpui::Keystroke) -> bool {
        if !self.video.open || self.settings_shown() || self.start_shown() {
            return false;
        }
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        match keystroke.key.as_str() {
            "space" => self.toggle_video_play(),
            "left" => self.step_video(if modifiers.shift { -10 } else { -1 }),
            "right" => self.step_video(if modifiers.shift { 10 } else { 1 }),
            "home" => self.show_video_at(0.0),
            "end" => self.show_video_at(f64::MAX),
            "escape"
                if self.video.aiming || self.video.tour_asked || self.video.steps_plan_asked =>
            {
                self.video.aiming = false;
                self.video.tour_asked = false;
                self.video.steps_plan_asked = false;
            }
            _ => return false,
        }
        true
    }

    /// Asks where to save the video file, then writes it there.
    fn pick_video_file(&mut self, cx: &mut Context<Self>) {
        let directory = super::export_folder::folder(super::export_folder::Export::Picture);
        let name = self.video_file_name();
        let format = self.video_format();
        let picked = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            super::export_folder::remember(&path);
            let _ = this.update(cx, |this, cx| {
                let started = this
                    .video_file(path, format, None)
                    .and_then(|file| this.start_video_export(file));
                if let Err(why) = started {
                    this.video.line = why;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks which folder to save the frames in, then writes them into a
    /// folder there named for the picture.
    fn pick_video_frames_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save frames here".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(chosen))) = picked.await else {
                return;
            };
            let Some(folder) = chosen.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let folder = this.video_frames_folder(&folder);
                if let Err(why) = this.start_video_export(VideoFile::Frames { folder }) {
                    this.video.line = why;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A key typed into the field being typed in. Return saves what was
    /// typed and Escape keeps what was there.
    fn type_in_video_field(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some((field, text)) = self.video.typing.as_mut() else {
            return false;
        };
        let field = *field;
        if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                text.push_str(pasted.trim());
            }
        } else if keystroke.key == "backspace" {
            if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                text.clear();
            } else {
                text.pop();
            }
        } else if keystroke.key == "enter" {
            let typed: String = text.chars().filter(|letter| !letter.is_control()).collect();
            let typed = Some(typed.trim().to_string()).filter(|typed| !typed.is_empty());
            self.video.typing = None;
            match field {
                Field::Title(id) => {
                    self.pause_video();
                    self.document.video_or_start();
                    self.document
                        .change_video_stop(id, |stop| stop.title = typed);
                }
                Field::Watermark => self.edit_video(|video| video.watermark = typed),
                Field::KeyTitle(id) => {
                    self.pause_video();
                    self.document.change_step_key(id, |key| key.title = typed);
                }
                Field::StepsWatermark => self.edit_steps_video(|video| video.watermark = typed),
            }
        } else if keystroke.key == "escape" {
            self.video.typing = None;
        } else if !keystroke.modifiers.secondary(cx)
            && !keystroke.modifiers.control
            && let Some(letters) = &keystroke.key_char
        {
            text.push_str(letters);
        } else {
            return false;
        }
        true
    }

    /// A line of text that is clicked to be typed over: `kept` is what it
    /// holds, and `empty` what it says while it holds nothing.
    fn video_text_field(
        &self,
        field: Field,
        kept: Option<String>,
        empty: impl Into<SharedString>,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let empty: SharedString = empty.into();
        let typing = self
            .video
            .typing
            .as_ref()
            .filter(|(typed, _)| *typed == field)
            .map(|(_, text)| text.clone());
        let frame = div()
            .id(id)
            .px_2()
            .py_0p5()
            .rounded_sm()
            .bg(rgb(CONTROL))
            .text_xs()
            .cursor_text();
        match typing {
            Some(text) => {
                let focus = self
                    .video
                    .focus
                    .clone()
                    .unwrap_or_else(|| cx.focus_handle());
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        frame
                            .track_focus(&focus)
                            .border_1()
                            .border_color(rgb(SELECTED))
                            .child(format!("{text}▏"))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                if this.type_in_video_field(&event.keystroke, cx) {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(Self::note("Return to save, Esc to keep"))
                    .into_any_element()
            }
            None => {
                let shown = match &kept {
                    Some(text) => div().child(SharedString::from(text.clone())),
                    None => div().text_color(rgb(QUIET)).child(empty),
                };
                frame
                    .child(shown)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let focus = this
                            .video
                            .focus
                            .get_or_insert_with(|| cx.focus_handle())
                            .clone();
                        this.video.typing = Some((field, kept.clone().unwrap_or_default()));
                        focus.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .into_any_element()
            }
        }
    }

    /// A button of the mode with a tip.
    fn video_button(
        label: impl Into<SharedString>,
        id: &'static str,
        on: bool,
        name: &'static str,
        what: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::button(label, id, on)
            .tooltip(tip(name, what))
            .on_click(cx.listener(move |this, _, _, cx| {
                action(this, cx);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// What the preview says in place of a frame, or over one.
    fn video_screen_words(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = |words: gpui::Div| {
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    words
                        .max_w(px(460.0))
                        .p_4()
                        .rounded_md()
                        .bg(rgb(PANE))
                        .flex()
                        .flex_col()
                        .gap_2(),
                )
                .into_any_element()
        };
        let steps = self.video.kind == VideoKind::Steps;
        if let Some(why) = self.video.refusal() {
            return Some(card(
                div()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if steps {
                                "This picture cannot be made into a steps video yet"
                            } else if super::settings::settings_installs_for_video(why) {
                                "A fly-through video needs catalogs of distances"
                            } else {
                                "This picture cannot be made into a fly-through video yet"
                            }),
                    )
                    .child(div().text_xs().child(SharedString::from(why.to_string())))
                    .child(
                        Self::action_line()
                            .children(super::settings::settings_installs_for_video(why).then(
                                || {
                                    Self::main_action(Self::open_settings_button(
                                        "video-open-settings",
                                        cx,
                                    ))
                                },
                            ))
                            .child(Self::video_button(
                                "Try again",
                                "video-prepare-again",
                                false,
                                "Try again",
                                "Prepare the picture again",
                                cx,
                                |this, _| this.prepare_video_again(),
                            )),
                    ),
            ));
        }
        if let Some((share, elapsed)) = self.video.preparing() {
            let rendering = share < 0.999;
            return Some(card(
                div()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Preparing the video"),
                    )
                    .child(Self::progress_bar(
                        300.0,
                        rendering.then_some(share),
                        elapsed,
                    ))
                    .child(Self::note(if steps {
                        "Drawing the picture at each of its steps."
                    } else if rendering {
                        "Drawing the picture with its stars and without them."
                    } else {
                        "Placing the stars and the clouds at their distances."
                    })),
            ));
        }
        if let Some(why) = &self.video.film_refused {
            return Some(card(div().child(div().text_xs().child(
                SharedString::from(if steps {
                    format!("The video cannot be drawn: {why}")
                } else {
                    format!("The camera cannot follow these stops: {why}")
                }),
            ))));
        }
        None
    }

    /// The preview: the frame shown, fitted inside. The canvas shows the
    /// frame when it has a surface of its own, and is then laid out here:
    /// it draws the frame on the GPU, with an HDR picture's highlights
    /// where the display shows them.
    fn video_screen(&self, cx: &mut Context<Self>) -> gpui::Div {
        let bounds = self.video.screen.clone();
        let aiming = self.video.aiming;
        let on_canvas = self.video_on_canvas();
        let handle = self.canvas.clone();
        let scale_factor = self.scale_factor;
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .bg(rgb(SCREEN))
            .children(on_canvas.then(|| self.canvas_element()).flatten())
            // In front of the canvas, so GPUI receives the mouse there. It
            // reports the preview's size, which is the canvas's while the
            // canvas is laid out here.
            .child(
                canvas(
                    move |measured, _, _| {
                        bounds.set(measured);
                        if !on_canvas {
                            return;
                        }
                        let size = (
                            (f32::from(measured.size.width) * scale_factor).round() as u32,
                            (f32::from(measured.size.height) * scale_factor).round() as u32,
                        );
                        if handle.read(|shared| shared.canvas.slide_size) != size {
                            handle.edit(|canvas| canvas.slide_size = size);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(
                self.video
                    .shown
                    .as_ref()
                    .and_then(|shown| shown.image.clone())
                    .map(|image| {
                        img(image)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                    }),
            )
            .when(aiming, |screen| {
                screen.cursor_crosshair().child(
                    div()
                        .absolute()
                        .top_2()
                        .left_2()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(SELECTED))
                        .text_xs()
                        .child(if self.video.kind == VideoKind::Steps {
                            "Click the place the frame should center. Esc cancels."
                        } else {
                            "Click where the camera should look. Esc cancels."
                        }),
                )
            })
            .children(self.video_screen_words(cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if this.video.aiming
                        && let Some(at) = this.video_frame_place(event.position)
                    {
                        this.aim_video_stop(at);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    /// What the timeline shows of the video.
    fn video_marks(&self) -> Marks {
        match self.video.kind {
            VideoKind::FlyThrough => {
                let video = self.video_now();
                let marks = video
                    .stops
                    .iter()
                    .enumerate()
                    .map(|(at, stop)| (stop.id, video.stop_name(at)))
                    .collect();
                Marks {
                    marks,
                    times: self.video_stop_times(&video),
                    selected: self.video_stop_selected().map(|(at, _)| at),
                }
            }
            VideoKind::Steps => {
                let video = self.steps_video_now();
                let marks = video
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(at, key)| (key.id, video.key_name(&self.document, at)))
                    .collect();
                Marks {
                    marks,
                    times: self.step_key_times(&video),
                    selected: self.step_key_selected().map(|(at, _)| at),
                }
            }
        }
    }

    /// The key frame times the timeline shows: as filmed while those are
    /// of the key frames as they are, else as the key frames give them.
    fn step_key_times(&self, video: &StepsVideo) -> Vec<(f64, f64)> {
        match self.video_facts() {
            Some(facts) if facts.stop_times.len() == video.keys.len() => facts.stop_times.clone(),
            _ => video.key_times(),
        }
    }

    /// The buttons that play the video, and where it is.
    fn video_transport(&self, cx: &mut Context<Self>) -> gpui::Div {
        let ready = self.video.scene_ready();
        let playing = self.video.playing;
        let length = self.video_length();
        let seconds = self.video_seconds().min(length);
        let frames = match (
            self.video_facts(),
            &self.video.shown,
            self.video_frame_size(),
        ) {
            (Some(facts), Some(shown), Some((width, height))) => format!(
                "Frame {} of {} · {width} × {height} at {} frames a second{}",
                shown.frame + 1,
                facts.frames,
                facts.fps,
                // The preview shows an HDR picture's highlights only where
                // the canvas shows the picture's.
                if shown.hdr { " · HDR" } else { "" }
            ),
            _ => String::new(),
        };
        div()
            .flex_none()
            .px_3()
            .py_1()
            .bg(rgb(PANE))
            .flex()
            .items_center()
            .gap_2()
            .when(ready, |row| {
                row.child(
                    Self::video_button(
                        if playing { "Pause" } else { "Play" },
                        "video-play",
                        playing,
                        if playing { "Pause" } else { "Play" },
                        "Play or pause the video (Space)",
                        cx,
                        |this, _| this.toggle_video_play(),
                    )
                    .min_w(px(56.0))
                    .text_center(),
                )
                .child(Self::video_button(
                    "Start",
                    "video-start",
                    false,
                    "Start",
                    "Show the first frame (Home)",
                    cx,
                    |this, _| this.show_video_at(0.0),
                ))
                .child(Self::video_button(
                    "‹",
                    "video-back",
                    false,
                    "Frame back",
                    "One frame back (Left); ten with Shift",
                    cx,
                    |this, _| this.step_video(-1),
                ))
                .child(Self::video_button(
                    "›",
                    "video-on",
                    false,
                    "Frame on",
                    "One frame on (Right); ten with Shift",
                    cx,
                    |this, _| this.step_video(1),
                ))
            })
            .child(div().flex_none().whitespace_nowrap().child(format!(
                "{} / {}",
                clock(seconds),
                clock(length)
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(Self::note(frames)),
            )
    }

    /// The timeline: each stop where the camera reaches it, as wide as the
    /// time it stays, and a line at the frame shown. A click on a stop
    /// selects it; a press anywhere else shows the frame there.
    fn video_timeline(&self, cx: &mut Context<Self>) -> gpui::Div {
        let Marks {
            marks,
            times,
            selected,
        } = self.video_marks();
        let length = self.video_length();
        let share = |seconds: f64| (seconds / length).clamp(0.0, 1.0) as f32;
        let track = self.video.track.clone();
        let names = times.iter().enumerate().map(|(at, (arrive, _))| {
            // A name has room up to the next stop, less a gap: a name too
            // long for it ends in an ellipsis and stays apart from the next.
            let until = times.get(at + 1).map_or(length, |(next, _)| *next);
            let name = match marks.get(at) {
                Some((_, name)) => name.clone(),
                // A video that loops ends where it began.
                None => "Back to the start".to_string(),
            };
            div()
                .absolute()
                .top_0()
                .left(relative(share(*arrive)))
                .w(relative((share(until) - share(*arrive)).max(0.0)))
                .pr(px(8.0))
                .truncate()
                .text_xs()
                .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                .child(SharedString::from(name))
        });
        let holds = times.iter().enumerate().map(|(at, (arrive, leave))| {
            let stop = marks.get(at).map(|(id, _)| *id);
            let hold = div()
                .id(("video-hold", at))
                .absolute()
                .top_0()
                .h_full()
                .left(relative(share(*arrive)))
                .w(relative((share(*leave) - share(*arrive)).max(0.0)))
                .min_w(px(6.0))
                .rounded_sm()
                .bg(rgb(if selected == Some(at) { SELECTED } else { HOLD }));
            match stop {
                Some(id) => hold
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.select_video_mark(id);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                None => hold.into_any_element(),
            }
        });
        div()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_3()
            .bg(rgb(PANE))
            .flex()
            .flex_col()
            .gap_1()
            .child(div().relative().h(px(16.0)).children(names))
            .child(
                div()
                    .id("video-track")
                    .relative()
                    .h(px(22.0))
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .child(
                        canvas(move |measured, _, _| track.set(measured), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .children(holds)
                    .child(
                        div()
                            .absolute()
                            .top(px(-4.0))
                            .h(px(30.0))
                            .w(px(2.0))
                            .left(relative(share(self.video_seconds())))
                            .bg(rgb(TEXT)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.drag = Some(Drag::VideoTime);
                            this.video_time_dragged(event.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }

    /// The list of stops, and the buttons that add, remove and move one.
    fn video_stops_list(&self, video: &ParallaxVideo, cx: &mut Context<Self>) -> gpui::Div {
        let times = self.video_stop_times(video);
        let selected = self.video_stop_selected().map(|(at, _)| at);
        let rows = video.stops.iter().enumerate().map(|(at, stop)| {
            let id = stop.id;
            let when = times.get(at).map_or(String::new(), |(arrive, leave)| {
                if leave > arrive {
                    format!("{} to {}", clock(*arrive), clock(*leave))
                } else {
                    clock(*arrive)
                }
            });
            div()
                .id(("video-stop", at))
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .bg(rgb(if selected == Some(at) {
                    SELECTED
                } else {
                    CONTROL
                }))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(px(16.0))
                        .text_xs()
                        .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                        .child(format!("{}", at + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(video.stop_name(at))),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                        .child(when),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_video_stop(id);
                    cx.stop_propagation();
                    cx.notify();
                }))
        });
        let chosen = self.video_stop_selected().map(|(_, stop)| stop.id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading("Stops"))
            .children(rows)
            .child(
                Self::choice_row()
                    .child(Self::video_button(
                        "Add",
                        "video-stop-add",
                        false,
                        "Add a stop",
                        "A copy of this stop, after it",
                        cx,
                        move |this, _| {
                            this.pause_video();
                            if let Some(added) = this.document.add_video_stop(chosen) {
                                this.select_video_stop(added);
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Remove",
                        "video-stop-remove",
                        false,
                        "Remove this stop",
                        "A video keeps two stops",
                        cx,
                        move |this, _| {
                            let Some((at, stop)) = this.video_stop_selected() else {
                                return;
                            };
                            this.pause_video();
                            this.document.video_or_start();
                            if this.document.remove_video_stop(stop.id) {
                                let video = this.video_now();
                                let next = video.stops.get(at.min(video.stops.len() - 1));
                                if let Some(next) = next.map(|stop| stop.id) {
                                    this.select_video_stop(next);
                                }
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Earlier",
                        "video-stop-earlier",
                        false,
                        "Earlier",
                        "Move this stop one place earlier",
                        cx,
                        move |this, _| {
                            if let Some(id) = chosen {
                                this.pause_video();
                                this.document.video_or_start();
                                this.document.move_video_stop(id, true);
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Later",
                        "video-stop-later",
                        false,
                        "Later",
                        "Move this stop one place later",
                        cx,
                        move |this, _| {
                            if let Some(id) = chosen {
                                this.pause_video();
                                this.document.video_or_start();
                                this.document.move_video_stop(id, false);
                            }
                        },
                    )),
            )
    }

    /// The selected stop's settings.
    fn video_stop_settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let Some((at, stop)) = self.video_stop_selected() else {
            return div();
        };
        let sliders: Vec<gpui::Div> = STOP_SLIDERS
            .iter()
            .enumerate()
            // The camera travels to every stop but the first.
            .filter(|(index, _)| !(at == 0 && *index == 3))
            .map(|(index, (name, low, high))| {
                self.value_slider(
                    *name,
                    Self::video_slider_value(&stop, index).clamp(*low, *high),
                    *low,
                    *high,
                    index == 2,
                    SliderId::VideoStop(index),
                    9200 + index,
                    cx,
                )
            })
            .collect();
        let aim = match (stop.aim, stop.depth_pc) {
            (None, _) => "The middle of the picture".to_string(),
            (Some([x, y]), None) => format!("Pixel {x:.0}, {y:.0}"),
            (Some([x, y]), Some(parsecs)) => {
                format!("Pixel {x:.0}, {y:.0}, at {}", distance_words(parsecs))
            }
        };
        let planes: Vec<_> = self
            .document
            .depth
            .iter()
            .flat_map(|depth| &depth.planes)
            .map(|plane| (plane.name.clone(), plane.center, plane.distance_pc))
            .collect();
        let plane_buttons: Vec<_> = planes
            .into_iter()
            .enumerate()
            .map(|(index, (name, center, parsecs))| {
                Self::button(SharedString::from(name), ("video-aim-plane", index), false)
                    .tooltip(tip(
                        "Look at this depth plane",
                        "At the plane's own distance",
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.video.aiming = false;
                        this.edit_video_stop(|stop| {
                            stop.aim = Some(center);
                            stop.depth_pc = Some(parsecs);
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }))
            })
            .collect();
        let aiming = self.video.aiming;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading(format!("Stop {}", at + 1)))
            .child(Self::field(
                "Title",
                self.video_text_field(
                    Field::Title(stop.id),
                    stop.title.clone(),
                    "No title",
                    "video-stop-title",
                    cx,
                ),
            ))
            .children(sliders)
            .child(Self::reading("Looks at", aim))
            .child(
                Self::choice_flow()
                    .child(Self::video_button(
                        "Pick in the preview",
                        "video-aim-pick",
                        aiming,
                        "Pick in the preview",
                        "Click where the camera should look",
                        cx,
                        |this, _| {
                            this.pause_video();
                            this.video.aiming = !this.video.aiming;
                        },
                    ))
                    .child(Self::video_button(
                        "Middle",
                        "video-aim-middle",
                        false,
                        "Middle",
                        "Look at the middle of the picture",
                        cx,
                        |this, _| {
                            this.video.aiming = false;
                            this.edit_video_stop(|stop| {
                                stop.aim = None;
                                stop.depth_pc = None;
                            });
                        },
                    ))
                    .children(plane_buttons),
            )
            .children(Self::help(
                "A stop is a place the camera comes to. Fly in is how far the camera has flown toward the main nebula: at 0% the picture is as you took it, and the farther in, the more the stars and the clouds in front move apart. Zoom magnifies without moving the camera. Travel is how long the camera takes to come here from the stop before, and Stay is how long it stays. PSF Studio may fly in less far than you ask so that the frame stays inside the picture; the line under the timeline says when it does.",
            ))
    }

    /// The settings of the whole video.
    fn video_settings(&self, video: &ParallaxVideo, cx: &mut Context<Self>) -> gpui::Div {
        let mut frames = Vec::new();
        for (index, frame) in VideoFrame::ALL.into_iter().enumerate() {
            frames.push(Self::act(
                frame.label(),
                ("video-frame", index),
                video.frame == frame,
                cx,
                move |this| this.edit_video(|video| video.frame = frame),
            ));
        }
        let mut rates = Vec::new();
        for (index, fps) in ParallaxVideo::RATES.into_iter().enumerate() {
            rates.push(Self::act(
                format!("{fps}"),
                ("video-fps", index),
                video.fps == fps,
                cx,
                move |this| this.edit_video(|video| video.fps = fps),
            ));
        }
        let switch = |label: &'static str,
                      id: &'static str,
                      on: bool,
                      cx: &mut Context<Self>,
                      set: fn(&mut ParallaxVideo, bool)| {
            Self::field(
                label,
                div()
                    .flex()
                    .child(Self::on_off(id, on, cx, move |this, on| {
                        this.edit_video(|video| set(video, on))
                    })),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading("Video"))
            .child(Self::field("Frame", Self::choices(1, frames)))
            .child(Self::field("Frames a second", Self::choices(4, rates)))
            .child(switch("Loop", "video-loop", video.looped, cx, |video, on| {
                video.looped = on
            }))
            .child(switch(
                "Titles",
                "video-titles",
                video.titles,
                cx,
                |video, on| video.titles = on,
            ))
            .child(switch(
                "Object names",
                "video-labels",
                video.labels,
                cx,
                |video, on| video.labels = on,
            ))
            .child(switch(
                "Fine detail",
                "video-fine",
                video.fine,
                cx,
                |video, on| video.fine = on,
            ))
            .child(Self::field(
                "Watermark",
                self.video_text_field(
                    Field::Watermark,
                    video.watermark.clone(),
                    "None",
                    "video-watermark",
                    cx,
                ),
            ))
            .children(Self::help(
                "Loop ends the video where it began, so it can repeat. Titles shows each stop's title while the camera is there. Object names labels the catalog's objects on the picture. Fine detail draws each frame at twice the size and averages it down, which keeps small stars steady as the camera moves and takes about four times as long to export; the preview does not use it. The watermark is a line of text in the corner of every frame.",
            ))
    }

    /// Plan a tour, which asks before it replaces the stops.
    fn video_tour(&self, video: &ParallaxVideo, cx: &mut Context<Self>) -> gpui::Div {
        let block = div().flex().flex_col().gap_1().child(Self::heading("Tour"));
        if self.video.tour_asked {
            return block
                .child(Self::warning(format!(
                    "Replace the {} stops of this video with a tour? Undo brings them back.",
                    video.stops.len()
                )))
                .child(
                    Self::choice_row()
                        .child(Self::video_button(
                            "Replace the stops",
                            "video-tour-yes",
                            false,
                            "Replace the stops",
                            "Plan a tour in their place",
                            cx,
                            |this, _| match this.plan_video_tour(None) {
                                Ok(count) => {
                                    this.video.line = format!("Planned a tour of {count} stops.")
                                }
                                Err(why) => {
                                    this.video.tour_asked = false;
                                    this.video.line = why;
                                }
                            },
                        ))
                        .child(Self::video_button(
                            "Keep the stops",
                            "video-tour-no",
                            false,
                            "Keep the stops",
                            "Plan no tour",
                            cx,
                            |this, _| this.video.tour_asked = false,
                        )),
                );
        }
        block
            .child(Self::actions().child(Self::video_button(
                "Plan a tour",
                "video-tour",
                false,
                "Plan a tour",
                "Stops at the objects on the picture",
                cx,
                |this, _| {
                    this.pause_video();
                    // The video a picture starts with holds no work.
                    if this.video_now() == ParallaxVideo::starting() {
                        match this.plan_video_tour(None) {
                            Ok(count) => {
                                this.video.line = format!("Planned a tour of {count} stops.")
                            }
                            Err(why) => this.video.line = why,
                        }
                    } else {
                        this.video.tour_asked = true;
                    }
                },
            )))
            .children(Self::help(
                "Plan a tour replaces the stops with a tour of the catalog's objects on the picture: from the whole picture to each object and back. Each stop is titled with its object's name. You can change, move and remove the stops afterwards.",
            ))
    }

    /// Export: a video file through ffmpeg or the computer's own encoder,
    /// and the frames as PNG files anywhere.
    fn video_export(&self, cx: &mut Context<Self>) -> gpui::Div {
        let block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading("Export"));
        if let Some((now, elapsed)) = self.video.writing() {
            let (share, words) = match now {
                WritingNow::Scene(share) => (
                    (share < 0.999).then_some(share),
                    "Preparing the picture at the video's size.".to_string(),
                ),
                WritingNow::Frames(frame, frames) => (
                    (frames > 0).then(|| frame as f32 / frames.max(1) as f32),
                    format!("Writing frame {frame} of {frames}."),
                ),
                WritingNow::Picture(name, number, of) => {
                    (None, format!("Drawing {name}: picture {number} of {of}."))
                }
            };
            return block
                .child(Self::progress_bar(240.0, share, elapsed))
                .child(Self::note(words))
                .child(Self::actions().child(Self::video_button(
                    "Stop",
                    "video-export-stop",
                    false,
                    "Stop",
                    "Stop writing; no file is kept",
                    cx,
                    |this, _| {
                        this.stop_video_export();
                    },
                )));
        }
        let ready = self.video.scene_ready();
        let encoders = self.video.encoders();
        let used = self.video.encoder_used();
        let can_write = used.is_some();
        // A choice only where this computer has both.
        let encoder_choices: Vec<_> = encoders
            .iter()
            .filter(|_| encoders.len() > 1)
            .map(|&offered| {
                let id = match offered {
                    VideoEncoder::Ffmpeg => "video-encoder-ffmpeg",
                    VideoEncoder::Computer => "video-encoder-computer",
                };
                Self::act(offered.name(), id, used == Some(offered), cx, move |this| {
                    this.video.encoder = Some(offered)
                })
            })
            .collect();
        let format = self.video_format();
        // HDR is offered for an HDR picture.
        let hdr_picture = self.video.hdr_picture();
        let formats: Vec<_> = [VideoFormat::H264, VideoFormat::Hevc, VideoFormat::Hdr]
            .into_iter()
            .filter(|offered| *offered != VideoFormat::Hdr || hdr_picture)
            .map(|offered| {
                let id = match offered {
                    VideoFormat::H264 => "video-h264",
                    VideoFormat::Hevc => "video-hevc",
                    VideoFormat::Hdr => "video-hdr",
                };
                Self::act(offered.name(), id, format == offered, cx, move |this| {
                    this.video.format = offered
                })
            })
            .collect();
        block
            .when(can_write, |block| {
                block
                    .child(Self::field(
                        "Format",
                        Self::choices(formats.len() as u16, formats),
                    ))
                    .when(!encoder_choices.is_empty(), |block| {
                        block.child(Self::field(
                            "Encoder",
                            Self::choices(encoder_choices.len() as u16, encoder_choices),
                        ))
                    })
                    .child(Self::actions().child(Self::main_action(Self::video_button(
                        "Export video…",
                        "video-export",
                        false,
                        "Export video",
                        "Save the video as a file",
                        cx,
                        |this, cx| this.pick_video_file(cx),
                    ))))
            })
            .when(!can_write, |block| {
                block.child(Self::note(
                    "To save a video file, install ffmpeg and open Video again. Without it, PSF Studio saves the frames as PNG files, which a video editor opens as an image sequence.",
                ))
            })
            .child(Self::actions().child(Self::video_button(
                "Export frames…",
                "video-export-frames",
                false,
                "Export frames",
                "Save every frame as a PNG file",
                cx,
                |this, cx| this.pick_video_frames_folder(cx),
            )))
            .when(!ready, |block| {
                block.child(Self::note("Export waits until the video is prepared."))
            })
            .when(!self.video.line.is_empty(), |block| {
                block.child(
                    div()
                        .text_xs()
                        .child(SharedString::from(self.video.line.clone())),
                )
            })
            .children(Self::help(export_help(
                hdr_picture,
                used,
                encoders.len() > 1,
            )))
    }

    /// What the scene is made of, and what PSF Studio changed of the
    /// stops.
    fn video_scene_notes(&self) -> Option<gpui::Div> {
        let facts = self.video.scene_facts()?;
        let mut lines = vec![
            format!(
                "Main nebula at {}, {}.",
                distance_words(facts.nebula_pc),
                facts.basis
            ),
            format!(
                "{} at distances of their own, {} of them measured by Gaia.",
                super::panes::counted(facts.stars, "star"),
                facts.measured
            ),
        ];
        for (name, parsecs) in &facts.planes {
            lines.push(format!("{name} at {}.", distance_words(*parsecs)));
        }
        let warnings: Vec<String> = facts
            .warnings
            .iter()
            .cloned()
            .chain(
                facts
                    .not_drawn
                    .iter()
                    .map(|what| format!("Not in the video: {what}")),
            )
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading("Depths"))
                .children(lines.into_iter().map(Self::note))
                .children(
                    warnings
                        .into_iter()
                        .map(|words| Self::warning(SharedString::from(words))),
                ),
        )
    }

    /// The list of a steps video's key frames, and the buttons that add,
    /// remove and move one.
    fn step_keys_list(&self, video: &StepsVideo, cx: &mut Context<Self>) -> gpui::Div {
        let times = self.step_key_times(video);
        let selected = self.step_key_selected().map(|(at, _)| at);
        let rows = video.keys.iter().enumerate().map(|(at, key)| {
            let id = key.id;
            let when = times.get(at).map_or(String::new(), |(arrive, leave)| {
                if leave > arrive {
                    format!("{} to {}", clock(*arrive), clock(*leave))
                } else {
                    clock(*arrive)
                }
            });
            div()
                .id(("video-key", at))
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .bg(rgb(if selected == Some(at) {
                    SELECTED
                } else {
                    CONTROL
                }))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(px(16.0))
                        .text_xs()
                        .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                        .child(format!("{}", at + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(video.key_name(&self.document, at))),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                        .child(when),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_step_key(id);
                    cx.stop_propagation();
                    cx.notify();
                }))
        });
        let chosen = self.step_key_selected().map(|(_, key)| key.id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading("Key frames"))
            .children(rows)
            .child(
                Self::choice_row()
                    .child(Self::video_button(
                        "Add",
                        "video-key-add",
                        false,
                        "Add a key frame",
                        "A copy of this key frame, after it",
                        cx,
                        move |this, _| {
                            this.pause_video();
                            if let Some(added) = this.document.add_step_key(chosen) {
                                this.select_step_key(added);
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Remove",
                        "video-key-remove",
                        false,
                        "Remove this key frame",
                        "A video keeps one key frame",
                        cx,
                        move |this, _| {
                            let Some((at, key)) = this.step_key_selected() else {
                                return;
                            };
                            this.pause_video();
                            if this.document.remove_step_key(key.id) {
                                let video = this.steps_video_now();
                                let next = video.keys.get(at.min(video.keys.len() - 1));
                                if let Some(next) = next.map(|key| key.id) {
                                    this.select_step_key(next);
                                }
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Earlier",
                        "video-key-earlier",
                        false,
                        "Earlier",
                        "Move this key frame one place earlier",
                        cx,
                        move |this, _| {
                            if let Some(id) = chosen {
                                this.pause_video();
                                this.document.move_step_key(id, true);
                            }
                        },
                    ))
                    .child(Self::video_button(
                        "Later",
                        "video-key-later",
                        false,
                        "Later",
                        "Move this key frame one place later",
                        cx,
                        move |this, _| {
                            if let Some(id) = chosen {
                                this.pause_video();
                                this.document.move_step_key(id, false);
                            }
                        },
                    )),
            )
    }

    /// The selected key frame's settings.
    fn step_key_settings(&self, video: &StepsVideo, cx: &mut Context<Self>) -> gpui::Div {
        let Some((at, key)) = self.step_key_selected() else {
            return div();
        };
        let shows = match key.shows {
            ShownUpTo::Stacks => format!("{STACKS_NAME}, before any step"),
            ShownUpTo::Finished => "The finished picture".to_string(),
            ShownUpTo::Step(_) => match video.shown_name(&self.document, at) {
                name if name.is_empty() => "A step that is gone: the finished picture".to_string(),
                name => format!("Up to {name}"),
            },
        };
        let sliders: Vec<gpui::Div> = KEY_SLIDERS
            .iter()
            .enumerate()
            // The video travels to every key frame but the first, and
            // only a key frame of a step has a picture before it.
            .filter(|(index, _)| !(at == 0 && *index == 1))
            .filter(|(index, _)| {
                *index != KEY_BEFORE_SLIDER || matches!(key.shows, ShownUpTo::Step(_))
            })
            .map(|(index, (name, low, high))| {
                self.value_slider(
                    *name,
                    Self::key_slider_value(&key, index).clamp(*low, *high),
                    *low,
                    *high,
                    false,
                    SliderId::VideoKey(index),
                    9300 + index,
                    cx,
                )
            })
            .collect();
        let centers = match key.aim {
            None => "The middle of the picture".to_string(),
            Some([x, y]) => format!("Pixel {x:.0}, {y:.0}"),
        };
        // The title a key frame shows without one of its own.
        let named = video.shown_name(&self.document, at);
        let no_title = if named.is_empty() || !video.titles {
            "No title".to_string()
        } else {
            named
        };
        let aiming = self.video.aiming;
        // A step of one input or one layer can be followed: the key
        // frame then shows what the canvas shows while a person edits it.
        let view = self.step_key_can_follow().then(|| {
            let mut views = Vec::new();
            for (index, view) in KeyView::ALL.into_iter().enumerate() {
                views.push(Self::act(
                    view.label(),
                    ("video-key-view", index),
                    key.view == view,
                    cx,
                    move |this| this.edit_step_key(|key| key.view = view),
                ));
            }
            let follows = self
                .document
                .step_key_place(&key)
                .map(|place| Self::reading("Follows", place.name(&self.document)));
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::field("View", Self::choices(1, views)))
                .children(follows)
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading(format!("Key frame {}", at + 1)))
            .child(Self::reading("Shows", shows))
            .child(
                Self::choice_row()
                    .child(Self::video_button(
                        "Step before",
                        "video-key-shows-before",
                        false,
                        "Step before",
                        "Show the picture one step earlier",
                        cx,
                        |this, _| this.step_key_shows(false),
                    ))
                    .child(Self::video_button(
                        "Step after",
                        "video-key-shows-after",
                        false,
                        "Step after",
                        "Show the picture one step later",
                        cx,
                        |this, _| this.step_key_shows(true),
                    )),
            )
            .children(view)
            .child(Self::field(
                "Title",
                self.video_text_field(
                    Field::KeyTitle(key.id),
                    key.title.clone(),
                    no_title,
                    "video-key-title",
                    cx,
                ),
            ))
            .children(sliders)
            .child(Self::reading("Centers", centers))
            .child(
                Self::choice_flow()
                    .child(Self::video_button(
                        "Pick in the preview",
                        "video-key-aim-pick",
                        aiming,
                        "Pick in the preview",
                        "Click the place to center",
                        cx,
                        |this, _| {
                            this.pause_video();
                            this.video.aiming = !this.video.aiming;
                        },
                    ))
                    .child(Self::video_button(
                        "Middle",
                        "video-key-aim-middle",
                        false,
                        "Middle",
                        "Center the middle of the picture",
                        cx,
                        |this, _| {
                            this.video.aiming = false;
                            this.edit_step_key(|key| key.aim = None);
                        },
                    )),
            )
            .children(Self::help(
                "A key frame shows the picture up to one step. For a step of one input or one layer, the key frame shows what that step edits, as the canvas does while you edit it: the input in gray, or the layer alone. Choose Whole picture to show the whole picture instead. Without a title of its own it is titled with that step's name. Zoom magnifies the place it centers; at 1 the whole picture shows. Travel is how long the video takes to come here from the key frame before, while the picture changes and the view moves. Stay is how long it stays. Before is how long the video first shows the picture before the step, from the same place: an input before its stretch, then the stretch. At 0 the picture changes on the way here. Add a key frame to look closer at what a step did: a copy shows the same step, so only the view moves.",
            ))
    }

    /// The settings of the whole steps video.
    fn steps_video_settings(&self, video: &StepsVideo, cx: &mut Context<Self>) -> gpui::Div {
        let mut frames = Vec::new();
        for (index, frame) in VideoFrame::ALL.into_iter().enumerate() {
            frames.push(Self::act(
                frame.label(),
                ("steps-video-frame", index),
                video.frame == frame,
                cx,
                move |this| this.edit_steps_video(|video| video.frame = frame),
            ));
        }
        let mut rates = Vec::new();
        for (index, fps) in StepsVideo::RATES.into_iter().enumerate() {
            rates.push(Self::act(
                format!("{fps}"),
                ("steps-video-fps", index),
                video.fps == fps,
                cx,
                move |this| this.edit_steps_video(|video| video.fps = fps),
            ));
        }
        let mut changes = Vec::new();
        for (index, change) in StepChange::ALL.into_iter().enumerate() {
            changes.push(Self::act(
                change.label(),
                ("steps-video-change", index),
                video.change == change,
                cx,
                move |this| this.edit_steps_video(|video| video.change = change),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::heading("Video"))
            .child(Self::field("Frame", Self::choices(1, frames)))
            .child(Self::field("Frames a second", Self::choices(4, rates)))
            .child(Self::field("Change", Self::choices(2, changes)))
            .child(Self::field(
                "Titles",
                div().flex().child(Self::on_off(
                    "steps-video-titles",
                    video.titles,
                    cx,
                    |this, on| this.edit_steps_video(|video| video.titles = on),
                )),
            ))
            .child(Self::field(
                "Watermark",
                self.video_text_field(
                    Field::StepsWatermark,
                    video.watermark.clone(),
                    "None",
                    "steps-video-watermark",
                    cx,
                ),
            ))
            .children(Self::help(
                "Change is how one step's picture becomes the next: Fade lets the next picture come in over the one before, and Wipe moves a line across the picture with the next picture behind it. Titles shows each key frame's title while the video is there. The watermark is a line of text in the corner of every frame.",
            ))
    }

    /// Plan from the steps, which asks before it replaces key frames a
    /// person has changed.
    fn steps_video_plan(&self, video: &StepsVideo, cx: &mut Context<Self>) -> gpui::Div {
        let block = div().flex().flex_col().gap_1().child(Self::heading("Plan"));
        if self.video.steps_plan_asked {
            return block
                .child(Self::warning(format!(
                    "Replace the {} of this video with newly planned ones? Undo brings them back.",
                    super::panes::counted(video.keys.len(), "key frame")
                )))
                .child(
                    Self::choice_row()
                        .child(Self::video_button(
                            "Replace the key frames",
                            "steps-video-plan-yes",
                            false,
                            "Replace the key frames",
                            "Plan the key frames again",
                            cx,
                            |this, _| {
                                let count = this.plan_steps_video(this.video.steps_plan_detail);
                                this.video.line = format!(
                                    "Planned {}.",
                                    super::panes::counted(count, "key frame")
                                );
                            },
                        ))
                        .child(Self::video_button(
                            "Keep the key frames",
                            "steps-video-plan-no",
                            false,
                            "Keep the key frames",
                            "Plan nothing",
                            cx,
                            |this, _| {
                                this.video.steps_plan_asked = false;
                                this.video.steps_plan_detail = None;
                            },
                        )),
                );
        }
        // Plans with the steps grouped as `detail` says, or as they are
        // grouped now. Key frames that are as planned hold no work.
        fn plan(this: &mut Studio, detail: Option<StepDetail>) {
            this.pause_video();
            let now = this.steps_video_now();
            let same_grouping = detail.is_none_or(|detail| detail == now.detail);
            let planned = this.planned_step_keys(detail);
            if now.keys == planned && same_grouping {
                this.video.line = "The key frames are already as planned.".to_string();
            } else if this.document.steps_video.is_none()
                || now.keys == this.planned_step_keys(None)
            {
                let count = this.plan_steps_video(detail);
                this.video.line = format!("Planned {}.", super::panes::counted(count, "key frame"));
            } else {
                this.video.steps_plan_asked = true;
                this.video.steps_plan_detail = detail;
            }
        }
        let mut groupings = Vec::new();
        for (index, detail) in StepDetail::ALL.into_iter().enumerate() {
            groupings.push(Self::act(
                detail.label(),
                ("steps-video-detail", index),
                video.detail == detail,
                cx,
                move |this| plan(this, Some(detail)),
            ));
        }
        block
            .child(Self::field("Key frames", Self::choices(1, groupings)))
            .child(Self::actions().child(Self::video_button(
                "Plan from the steps",
                "steps-video-plan",
                false,
                "Plan from the steps",
                "Plan the key frames again",
                cx,
                |this, _| plan(this, None),
            )))
            .children(Self::help(
                "Key frames chooses what each key frame shows. Each step gives every step that is on a key frame. Edits gives one to an input's steps before its stretch, one to its stretch and one to its steps after it, one to each layer's edits, and one to the steps on the whole picture that run together. Inputs and layers gives each input and each layer one key frame. A picture with many steps starts with Edits, so the video is short enough to watch. A choice plans the key frames again. Plan from the steps does the same with the choice as it is: use it after you add or remove steps. The video's other settings stay.",
            ))
    }

    /// How many pictures the steps video is made of, and what they do not
    /// have.
    fn steps_scene_notes(&self) -> Option<gpui::Div> {
        let (pictures, not_drawn) = self.video.steps_scene_facts()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading("Pictures"))
                .child(Self::note(format!(
                    "{} drawn for the key frames.",
                    super::panes::counted(pictures, "picture")
                )))
                .children(not_drawn.into_iter().map(|what| {
                    Self::warning(SharedString::from(format!("Not in the video: {what}")))
                })),
        )
    }

    /// The video mode, over the canvas and the panels beside it.
    pub(super) fn video_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let video = self.video_now();
        let kind = self.video.kind;
        let mut kinds = Vec::new();
        for (index, offered) in VideoKind::ALL.into_iter().enumerate() {
            kinds.push(Self::act(
                offered.label(),
                ("video-kind", index),
                kind == offered,
                cx,
                move |this| this.set_video_kind(offered),
            ));
        }
        // What Seiza changed of the stops so the frame stays inside the
        // picture. Its line that only counts the stops is left out.
        let notes: Vec<String> = self
            .video_facts()
            .iter()
            .flat_map(|facts| &facts.notes)
            .filter(|note| !note.starts_with("a tour of"))
            .map(|note| {
                // Seiza's notes begin in lower case.
                let mut letters = note.chars();
                match letters.next() {
                    Some(first) => format!("{}{}.", first.to_uppercase(), letters.as_str()),
                    None => String::new(),
                }
            })
            .collect();
        let panel = div()
            .id("video-panel")
            .flex_none()
            .w(px(self.panel_width.max(300.0)))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.video_panel_scroll)
            .bg(rgb(PANE))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Video"),
                    )
                    .child(Self::action(Self::video_button(
                        "Show the picture",
                        "video-close",
                        false,
                        "Show the picture",
                        "Leave the video; it is kept",
                        cx,
                        |this, _| this.close_video(),
                    ))),
            )
            .child(Self::choices(2, kinds));
        let panel = match kind {
            VideoKind::FlyThrough => panel
                .children(Self::help(
                    "A fly-through video of the picture. The camera flies toward the main nebula, past the stars and the clouds in front of it, each at the distance the catalogs give. The stops below say where the camera goes; drag on the timeline to look at any moment. The video is kept with the picture.",
                ))
                .child(self.video_stops_list(&video, cx))
                .child(self.video_stop_settings(cx))
                .child(self.video_settings(&video, cx))
                .child(self.video_tour(&video, cx))
                .child(self.video_export(cx))
                .children(self.video_scene_notes()),
            VideoKind::Steps => {
                let steps = self.steps_video_now();
                panel
                    .children(Self::help(
                        "A video of how the picture was processed. It starts with the stacked picture and shows each step in the order it runs, up to the finished picture. Each key frame below shows the picture up to one step; drag on the timeline to look at any moment. The video is kept with the picture.",
                    ))
                    .child(self.step_keys_list(&steps, cx))
                    .child(self.step_key_settings(&steps, cx))
                    .child(self.steps_video_settings(&steps, cx))
                    .child(self.steps_video_plan(&steps, cx))
                    .child(self.video_export(cx))
                    .children(self.steps_scene_notes())
            }
        };
        div()
            .id("video-mode")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgb(BACKGROUND))
            // The mouse goes no further than the mode.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.video_screen(cx))
                    .child(self.video_transport(cx))
                    .child(self.video_timeline(cx))
                    .when(!notes.is_empty(), |column| {
                        column.child(
                            div()
                                .flex_none()
                                .px_3()
                                .pb_2()
                                .bg(rgb(PANE))
                                .flex()
                                .flex_col()
                                .child(Self::heading(if kind == VideoKind::Steps {
                                    "About the video"
                                } else {
                                    "About the camera's path"
                                }))
                                .children(notes.into_iter().map(Self::note)),
                        )
                    }),
            )
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_export_help_lists_the_file_names_the_encoder_in_use_writes() {
        assert_eq!(endings(&["mp4"]), ".mp4");
        assert_eq!(endings(&["mp4", "mov"]), ".mp4 or .mov");
        assert_eq!(endings(&["mp4", "mov", "mkv"]), ".mp4, .mov or .mkv");
        let by_ffmpeg = export_help(true, Some(VideoEncoder::Ffmpeg), false);
        assert!(by_ffmpeg.ends_with("The video's name decides its kind: .mp4, .mov or .mkv."));
        assert!(by_ffmpeg.contains("HDR10"));
        // The computer's encoder writes no Matroska file, and the choice
        // is explained only where it is shown.
        let by_computer = export_help(false, Some(VideoEncoder::Computer), false);
        assert!(!by_computer.contains(".mkv"), "{by_computer}");
        assert!(!by_computer.contains("Encoder chooses"));
        assert!(!by_computer.contains("takes longer"), "{by_computer}");
        let chosen = export_help(false, Some(VideoEncoder::Ffmpeg), true);
        assert!(chosen.contains("Encoder chooses what writes the file"));
    }

    #[test]
    fn stops_are_timed_by_their_travel_and_stay() {
        let video = ParallaxVideo::starting();
        // One second at the first stop, eight to the second, one there.
        assert_eq!(stop_times(&video), vec![(0.0, 1.0), (9.0, 10.0)]);
    }

    #[test]
    fn a_frame_is_fitted_inside_the_preview() {
        let near = |fitted: [f32; 4], expected: [f32; 4]| {
            assert!(
                fitted
                    .iter()
                    .zip(expected)
                    .all(|(side, expected)| (side - expected).abs() < 0.01),
                "{fitted:?}"
            );
        };
        // A wide frame in a square: bars above and beneath.
        near(
            fitted((800.0, 800.0), (1920, 1080)),
            [0.0, 175.0, 800.0, 450.0],
        );
        // A tall frame in a wide preview: bars beside it.
        near(
            fitted((1000.0, 500.0), (1080, 1920)),
            [359.375, 0.0, 281.25, 500.0],
        );
    }
}
