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
    clock, Field, Head, VideoEncoder, VideoKind, WritingNow, KEY_BEFORE_SLIDER, KEY_SLIDERS,
    STOP_SLIDERS,
};
use super::{Drag, SliderId, Studio};
use crate::studio_model::{
    distance_words, KeyView, ParallaxVideo, SettingsShown, ShownUpTo, StepChange, StepDetail,
    StepKey, StepsVideo, VideoFrame, STACKS_NAME,
};
use gpui::{
    canvas, div, img, prelude::*, px, relative, rgb, AnyElement, Context, MouseButton,
    MouseDownEvent, ObjectFit, PathPromptOptions, Pixels, Point, SharedString,
};
use psf_studio_scene::parallax_video::{computer_extensions, TourPace, VideoFile, VideoFormat};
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

/// The part of a timeline block a drag began on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum BlockPart {
    /// The left edge: the time the video takes to reach the stop or key
    /// frame.
    Start,
    /// The block itself, or its name: its place among the others.
    Body,
    /// The right edge: the time the video stays.
    End,
}

/// A drag of a stop or key frame on the timeline.
#[derive(Clone, Copy, Debug)]
pub(super) struct BlockDrag {
    id: Uuid,
    part: BlockPart,
    /// Where the pointer was pressed, across the window.
    pressed: f32,
    /// The video's length when the drag began. The timeline keeps this
    /// scale until the drag ends, so an edge stays under the pointer.
    length: f64,
    /// The seconds one pixel of the track is at that scale.
    seconds_per_pixel: f64,
    /// The time the dragged edge sets, as it was when the drag began.
    from: f32,
    /// Whether the pointer has moved far enough to be a drag: a press
    /// that stays in place only selects.
    moved: bool,
}

/// The pixels the pointer moves before a press on a block is a drag.
const DRAG_STARTS: f32 = 3.0;
/// The width of the part of a block's edge that a drag changes a time by.
const EDGE: f32 = 6.0;

/// The seconds an edge sets after a drag of `pixels` from `from` seconds:
/// a tenth of a second at the finest, and never less than none. The
/// document keeps the time inside the stop's or key frame's own limits.
fn dragged_seconds(from: f32, pixels: f32, seconds_per_pixel: f64) -> f32 {
    let seconds = f64::from(from) + f64::from(pixels) * seconds_per_pixel;
    ((seconds * 10.0).round() / 10.0).max(0.0) as f32
}

/// The place the block at `at` takes when the pointer is at `seconds` on
/// the timeline: one place earlier once the pointer is before the middle
/// of the block before it, one place later once the pointer is after the
/// middle of the block after it, else its own. `times` has when the video
/// reaches each block and leaves it.
fn place_under_pointer(times: &[(f64, f64)], at: usize, seconds: f64) -> usize {
    let middle = |place: usize| {
        times
            .get(place)
            .map(|(arrive, leave)| (arrive + leave) / 2.0)
    };
    match (at.checked_sub(1).and_then(middle), middle(at + 1)) {
        (Some(before), _) if seconds < before => at - 1,
        (_, Some(after)) if seconds > after => at + 1,
        _ => at,
    }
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

    /// The length the timeline is drawn to, in seconds: the video's,
    /// or the one it had when the drag of a block began.
    fn timeline_length(&self) -> f64 {
        match self.drag {
            Some(Drag::VideoBlock(drag)) => drag.length,
            _ => self.video_length(),
        }
    }

    /// The seconds the video takes to reach the stop or key frame `id`,
    /// and the seconds it stays.
    fn video_block_seconds(&self, id: Uuid) -> Option<(f32, f32)> {
        match self.video.kind {
            VideoKind::FlyThrough => {
                let video = self.video_now();
                let stop = video.stops.iter().find(|stop| stop.id == id)?;
                Some((stop.travel, stop.hold))
            }
            VideoKind::Steps => {
                let video = self.steps_video_now();
                let key = video.key(id)?;
                Some((key.travel, key.hold))
            }
        }
    }

    /// A press on the timeline block of the stop or key frame `id`
    /// selects it, and begins a drag of that `part` of the block.
    pub(super) fn press_video_block(&mut self, id: Uuid, part: BlockPart, position: Point<Pixels>) {
        let length = self.video_length();
        self.select_video_mark(id);
        let Some((travel, hold)) = self.video_block_seconds(id) else {
            return;
        };
        let width = f32::from(self.video.track.get().size.width).max(1.0);
        self.drag = Some(Drag::VideoBlock(BlockDrag {
            id,
            part,
            pressed: f32::from(position.x),
            length,
            seconds_per_pixel: length / f64::from(width),
            from: match part {
                BlockPart::Start => travel,
                BlockPart::Body => 0.0,
                BlockPart::End => hold,
            },
            moved: false,
        }));
    }

    /// The pointer moved during a drag of a timeline block. An edge sets
    /// the time the video takes to reach the stop or key frame, or the
    /// time it stays. The block itself changes places with the block the
    /// pointer passes the middle of.
    pub(super) fn video_block_dragged(&mut self, mut drag: BlockDrag, position: Point<Pixels>) {
        let pixels = f32::from(position.x) - drag.pressed;
        if !drag.moved {
            if pixels.abs() < DRAG_STARTS {
                return;
            }
            drag.moved = true;
            self.drag = Some(Drag::VideoBlock(drag));
        }
        match drag.part {
            BlockPart::Start | BlockPart::End => {
                let seconds = dragged_seconds(drag.from, pixels, drag.seconds_per_pixel);
                // One drag of one edge is one edit to undo.
                self.edit_continues(("video block edge", drag.id, drag.part));
                self.pause_video();
                let to_reach = drag.part == BlockPart::Start;
                match self.video.kind {
                    VideoKind::FlyThrough => {
                        self.document.video_or_start();
                        self.document.change_video_stop(drag.id, |stop| {
                            if to_reach {
                                stop.travel = seconds;
                            } else {
                                stop.hold = seconds;
                            }
                        });
                    }
                    VideoKind::Steps => {
                        self.change_step_key(drag.id, |key| {
                            if to_reach {
                                key.travel = seconds;
                            } else {
                                key.hold = seconds;
                            }
                        });
                    }
                }
            }
            BlockPart::Body => {
                let track = self.video.track.get();
                let seconds =
                    f64::from(f32::from(position.x - track.origin.x)) * drag.seconds_per_pixel;
                // A fast drag can pass several blocks between two moves.
                for _ in 0..self.video_marks().marks.len() {
                    let Marks { marks, times, .. } = self.video_marks();
                    let Some(at) = marks.iter().position(|(id, _)| *id == drag.id) else {
                        break;
                    };
                    // A video that loops has one more time than blocks.
                    let times = &times[..times.len().min(marks.len())];
                    let to = place_under_pointer(times, at, seconds);
                    if to == at {
                        break;
                    }
                    // One drag of one block is one edit to undo.
                    self.edit_continues(("video block place", drag.id));
                    self.pause_video();
                    let moved = match self.video.kind {
                        VideoKind::FlyThrough => {
                            self.document.video_or_start();
                            self.document.move_video_stop(drag.id, to < at)
                        }
                        VideoKind::Steps => self.move_step_key(drag.id, to < at),
                    };
                    if !moved {
                        break;
                    }
                }
            }
        }
        // The preview shows the stop or key frame that changed.
        self.video.head = Head::Stop(drag.id);
        self.ask_video_frame();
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
                    self.change_step_key(id, |key| key.title = typed);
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
            // In front of the canvas, which keeps the mouse from what is
            // behind it. This element receives a press that picks a place,
            // and it keeps a drag that began on the timeline going while
            // the pointer is over the preview. It also reports the
            // preview's size, which is the canvas's while the canvas is
            // laid out here.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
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
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up)),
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
    /// time it stays, and a line at the frame shown. A press on a stop or
    /// its name selects it, and a drag from there changes its place. A
    /// drag of a stop's left edge sets the time the camera takes to reach
    /// it, and of its right edge the time it stays. A press anywhere else
    /// shows the frame there.
    fn video_timeline(&self, cx: &mut Context<Self>) -> gpui::Div {
        let Marks {
            marks,
            times,
            selected,
        } = self.video_marks();
        let length = self.timeline_length();
        // During a drag the timeline keeps its scale, so a longer video
        // runs past the track's end until the drag ends.
        let share = |seconds: f64| (seconds / length).max(0.0) as f32;
        let track = self.video.track.clone();
        let press = |id: Uuid, part: BlockPart| {
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.press_video_block(id, part, event.position);
                cx.stop_propagation();
                cx.notify();
            })
        };
        let names = times.iter().enumerate().map(|(at, (arrive, _))| {
            // A name has room up to the next stop, less a gap: a name too
            // long for it ends in an ellipsis and stays apart from the next.
            let until = times.get(at + 1).map_or(length, |(next, _)| *next);
            let mark = marks.get(at);
            let name = match mark {
                Some((_, name)) => name.clone(),
                // A video that loops ends where it began.
                None => "Back to the start".to_string(),
            };
            let name = div()
                .id(("video-name", at))
                .absolute()
                .top_0()
                .left(relative(share(*arrive)))
                .w(relative((share(until) - share(*arrive)).max(0.0)))
                .pr(px(8.0))
                .truncate()
                .text_xs()
                .text_color(rgb(if selected == Some(at) { TEXT } else { QUIET }))
                .child(SharedString::from(name));
            match mark {
                Some((id, _)) => name
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, press(*id, BlockPart::Body)),
                None => name,
            }
        });
        let holds = times.iter().enumerate().map(|(at, (arrive, leave))| {
            let hold = div()
                .id(("video-hold", at))
                .absolute()
                .top_0()
                .h_full()
                .left(relative(share(*arrive)))
                .w(relative((share(*leave) - share(*arrive)).max(0.0)))
                .min_w(px(EDGE))
                .rounded_sm()
                .bg(rgb(if selected == Some(at) { SELECTED } else { HOLD }));
            let Some(id) = marks.get(at).map(|(id, _)| *id) else {
                return hold.into_any_element();
            };
            let edge = |name: &'static str| {
                div()
                    .id((name, at))
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(px(EDGE))
                    .rounded_sm()
                    .cursor_col_resize()
                    .hover(|style| style.bg(rgb(QUIET)))
            };
            hold.cursor_pointer()
                .on_mouse_down(MouseButton::Left, press(id, BlockPart::Body))
                // The first stop is where the video starts: no time to
                // reach it.
                .when(at > 0, |hold| {
                    hold.child(
                        edge("video-hold-start")
                            .left(px(-EDGE / 2.0))
                            .on_mouse_down(MouseButton::Left, press(id, BlockPart::Start)),
                    )
                })
                .child(
                    edge("video-hold-end")
                        .right(px(-EDGE / 2.0))
                        .on_mouse_down(MouseButton::Left, press(id, BlockPart::End)),
                )
                .into_any_element()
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
            .child(
                div()
                    .relative()
                    .h(px(16.0))
                    .overflow_hidden()
                    .children(names),
            )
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
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .overflow_hidden()
                            .children(holds),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-4.0))
                            .h(px(30.0))
                            .w(px(2.0))
                            .left(relative(share(self.video_seconds()).min(1.0)))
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
                    crate::studio::sliders::SliderValue::new(
                        *name,
                        Self::video_slider_value(&stop, index).clamp(*low, *high),
                        *low,
                        *high,
                        index == 2,
                    ),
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
                            |this, _| match this.plan_video_tour(None, None, TourPace::default()) {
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
                        match this.plan_video_tour(None, None, TourPace::default()) {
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
                            if let Some(added) = this.add_step_key(chosen) {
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
                            if this.remove_step_key(key.id) {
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
                                this.move_step_key(id, true);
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
                                this.move_step_key(id, false);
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
                name if key.mask => name,
                name => format!("Up to {name}"),
            },
        };
        let sliders: Vec<gpui::Div> = KEY_SLIDERS
            .iter()
            .enumerate()
            // The video travels to every key frame but the first, and
            // only a key frame of a step has a picture before it.
            .filter(|(index, _)| !(at == 0 && *index == 1))
            .filter(|(index, _)| key.view != KeyView::Compare || matches!(*index, 1 | 2))
            .filter(|(index, _)| {
                *index != KEY_BEFORE_SLIDER
                    || (!key.mask && matches!(key.shows, ShownUpTo::Step(_)))
            })
            .map(|(index, (name, low, high))| {
                self.value_slider(
                    crate::studio::sliders::SliderValue::new(
                        *name,
                        Self::key_slider_value(&key, index).clamp(*low, *high),
                        *low,
                        *high,
                        false,
                    ),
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
        let mask = self.document.step_key_mask(key.shows).map(|_| {
            Self::video_button(
                "Show mask",
                "video-key-mask",
                key.mask,
                "Show mask",
                "White selects the full effect. Black protects the picture. To show the effect next, click Add and turn off Show mask on the copy.",
                cx,
                |this, _| this.edit_step_key(|key| key.mask = !key.mask),
            )
        });
        let compare = self.document.can_compare(key.shows);
        let view = (!key.mask && (self.step_key_can_follow() || compare)).then(|| {
            let mut views = Vec::new();
            for (index, view) in KeyView::ALL.into_iter().enumerate() {
                if (view == KeyView::Compare && !compare)
                    || (view == KeyView::Picture && !self.step_key_can_follow())
                {
                    continue;
                }
                let label = match (key.shows, view) {
                    (ShownUpTo::Stacks, KeyView::Compare) => "New picture defaults",
                    (ShownUpTo::Stacks, _) => "Current layer colors",
                    _ => view.label(),
                };
                views.push(Self::act(
                    label,
                    ("video-key-view", index),
                    key.view == view,
                    cx,
                    move |this| {
                        this.video.aiming = false;
                        this.edit_step_key(|key| key.view = view)
                    },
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
        // How much the key frame's steps change its picture, once the
        // scene's pictures are drawn.
        let changes_by = self
            .step_key_measures(video)
            .get(at)
            .copied()
            .flatten()
            .map(|measure| {
                let percent = measure.change * 100.0;
                let reads = match percent {
                    _ if measure.change < StepKey::NO_CHANGE => "None".to_string(),
                    percent if measure.change < StepKey::LITTLE_CHANGE => {
                        format!("{percent:.2}%, little")
                    }
                    percent => format!("{percent:.1}%"),
                };
                // Change is the video's setting for how pictures follow
                // one another, so this reading says what changed.
                Self::reading("Picture change", reads)
            });
        // A step with changed settings can be shown with only the first
        // of them made.
        let changes = self.document.step_key_setting_changes(&key);
        let made = key
            .settings_made
            .map_or(changes.len(), |made| (made as usize).min(changes.len()));
        let settings = (!changes.is_empty()).then(|| {
            let reads = match made {
                0 => "As the step was added".to_string(),
                made if made == changes.len() => "As they are".to_string(),
                made => format!("Changed up to {}", changes[made - 1].label),
            };
            let count = changes.len() as u32;
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::reading("Settings", reads))
                .child(
                    Self::choice_row()
                        .child(Self::video_button(
                            "Setting before",
                            "video-key-settings-fewer",
                            false,
                            "Setting before",
                            "Show one changed setting fewer",
                            cx,
                            move |this, _| {
                                this.edit_step_key(|key| {
                                    let made =
                                        key.settings_made.map_or(count, |made| made.min(count));
                                    key.settings_made = Some(made.saturating_sub(1));
                                })
                            },
                        ))
                        .child(Self::video_button(
                            "Setting after",
                            "video-key-settings-more",
                            false,
                            "Setting after",
                            "Show one more changed setting",
                            cx,
                            move |this, _| {
                                this.edit_step_key(|key| {
                                    let made =
                                        key.settings_made.map_or(count, |made| made.min(count));
                                    // Every change is the key frame as it
                                    // is without a count.
                                    key.settings_made = Some(made + 1).filter(|made| *made < count);
                                })
                            },
                        )),
                )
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
            .children(mask)
            .children(view)
            .children(settings)
            .children(changes_by)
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
            .when(key.view != KeyView::Compare, |panel| panel.child(Self::reading("Centers", centers))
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
            ))
            .children(Self::help(
                "A key frame shows the picture up to one step. For Star stretch, choose What the step edits to isolate the matching group of stars. For a step of one input or one layer, the key frame shows what that step edits, as the canvas does while you edit it: the input in gray, or the layer alone. Choose Whole picture to show the whole picture instead. Without a title of its own it is titled with that step's name. Zoom magnifies the place it centers; at 1 the whole picture shows. Travel is how long the video takes to come here from the key frame before, while the picture changes and the view moves. Stay is how long it stays. Before is how long the video first shows the picture before the step, from the same place: an input before its stretch, then the stretch. At 0 the picture changes on the way here. Add a key frame to look closer at what a step did: a copy shows the same step, so only the view moves.",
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
        let mut listed = Vec::new();
        for (index, shown) in SettingsShown::ALL.into_iter().enumerate() {
            listed.push(Self::act(
                shown.label(),
                ("steps-video-settings", index),
                video.settings == shown,
                cx,
                move |this| this.edit_steps_video(|video| video.settings = shown),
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
            .child(Self::field("Step settings", Self::choices(3, listed)))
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
                "Change is how one step's picture becomes the next: Fade lets the next picture come in over the one before, and Wipe moves a line across the picture with the next picture behind it. Titles shows each key frame's title while the video is there. Step settings lists the settings of a key frame's step above the title: Changed lists the ones that differ from a new step's, and All lists every setting. A setting a key frame changes moves from its starting value to yours as the video comes to it. The watermark is a line of text in the corner of every frame.",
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
                                let count = this.plan_steps_video(
                                    this.video.steps_plan_detail,
                                    this.video.steps_plan_each_setting,
                                );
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
                                this.video.steps_plan_each_setting = None;
                            },
                        )),
                );
        }
        // Plans with the steps grouped as `detail` says and a key frame
        // for each changed setting as `each_setting` says, or as the
        // video has them now. Key frames that are as planned hold no work.
        fn plan(this: &mut Studio, detail: Option<StepDetail>, each_setting: Option<bool>) {
            this.pause_video();
            // The video as the document keeps it: a key frame fitted to
            // what its step changes is still as planned.
            let now = this.document.steps_video_now();
            let same_plan = detail.is_none_or(|detail| detail == now.detail)
                && each_setting.is_none_or(|each| each == now.each_setting);
            let planned = this.planned_step_keys(detail, each_setting);
            if now.keys == planned && same_plan {
                this.video.line = "The key frames are already as planned.".to_string();
            } else if this.document.steps_video.is_none()
                || now.keys == this.planned_step_keys(None, None)
            {
                let count = this.plan_steps_video(detail, each_setting);
                this.video.line = format!("Planned {}.", super::panes::counted(count, "key frame"));
            } else {
                this.video.steps_plan_asked = true;
                this.video.steps_plan_detail = detail;
                this.video.steps_plan_each_setting = each_setting;
            }
        }
        let mut groupings = Vec::new();
        for (index, detail) in StepDetail::ALL.into_iter().enumerate() {
            groupings.push(Self::act(
                detail.label(),
                ("steps-video-detail", index),
                video.detail == detail,
                cx,
                move |this| plan(this, Some(detail), None),
            ));
        }
        block
            .child(Self::field("Key frames", Self::choices(1, groupings)))
            .child(Self::field(
                "Each changed setting",
                div().flex().child(Self::on_off(
                    "steps-video-each-setting",
                    video.each_setting,
                    cx,
                    |this, on| plan(this, None, Some(on)),
                )),
            ))
            .child(Self::actions().child(Self::video_button(
                "Plan from the steps",
                "steps-video-plan",
                false,
                "Plan from the steps",
                "Plan the key frames again",
                cx,
                |this, _| plan(this, None, None),
            )))
            .children(Self::help(
                "Key frames chooses what each key frame shows. Each step gives every step that is on a key frame. Edits gives one to an input's steps before its stretch, one to its stretch and one to its steps after it, one to each layer's edits, and one to the steps on the whole picture that run together. Inputs and layers gives each input and each layer one key frame. A picture with many steps starts with Edits, so the video is short enough to watch. Each changed setting gives a step one key frame as the step was added, and one more for each setting you changed, so the video shows what each change does. It applies to steps Studio can redraw at once: stretches, curves and the steps of layers. A choice plans the key frames again. Plan from the steps does the same with the choices as they are: use it after you add or remove steps or change their settings. The video's other settings stay.",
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
            .video_film_notes()
            .iter()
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
    fn a_dragged_edge_sets_a_time_in_tenths_of_a_second_and_never_less_than_none() {
        // 20 seconds across 400 pixels: 20 pixels a second.
        let scale = 20.0 / 400.0;
        assert_eq!(dragged_seconds(1.0, 0.0, scale), 1.0);
        assert_eq!(dragged_seconds(1.0, 40.0, scale), 3.0);
        assert_eq!(dragged_seconds(1.0, 41.0, scale), 3.1);
        assert_eq!(dragged_seconds(1.0, -10.0, scale), 0.5);
        // A drag past the block's other edge leaves no time, not less.
        assert_eq!(dragged_seconds(1.0, -400.0, scale), 0.0);
    }

    #[test]
    fn a_dragged_block_changes_places_once_the_pointer_passes_a_neighbors_middle() {
        // Three blocks: 0 to 2, 5 to 6 and 10 to 14 seconds.
        let times = [(0.0, 2.0), (5.0, 6.0), (10.0, 14.0)];
        // The middle block stays while the pointer is between the middles
        // of the blocks beside it, at 1 and 12 seconds.
        for seconds in [1.0, 5.5, 9.0, 12.0] {
            assert_eq!(place_under_pointer(&times, 1, seconds), 1, "{seconds}");
        }
        assert_eq!(place_under_pointer(&times, 1, 0.9), 0);
        assert_eq!(place_under_pointer(&times, 1, 12.1), 2);
        // The first block has none before it, and the last none after.
        assert_eq!(place_under_pointer(&times, 0, -3.0), 0);
        assert_eq!(place_under_pointer(&times, 0, 5.6), 1);
        assert_eq!(place_under_pointer(&times, 2, 99.0), 2);
        assert_eq!(place_under_pointer(&times, 2, 5.4), 1);
        // A block that moved does not move back while the pointer stays:
        // the block it passed is then on the pointer's other side.
        let after = [(0.0, 1.0), (4.0, 6.0), (10.0, 14.0)];
        assert_eq!(place_under_pointer(&after, 0, 0.9), 0);
    }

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
