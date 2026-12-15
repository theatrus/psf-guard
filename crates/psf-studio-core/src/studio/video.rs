//! A fly-through video of a picture: a camera that flies toward the
//! picture's main nebula, past the stars and the depth planes in front of
//! it, each at its own distance.
//!
//! The document keeps the video as a list of stops. The camera glides from
//! each stop to the next and may stay at one for a while. Seiza draws the
//! frames (`psf_studio_scene::parallax_video`); this module holds only
//! what a person sets, so a picture opened anywhere keeps its video.
//!
//! Places are in the document's pixels, as a mask's and a depth plane's
//! are, whatever the crop.

use super::input_name::{InputName, Made};
use super::{Document, LayerSource};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The frame a video is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoFrame {
    /// 1920 × 1080.
    #[default]
    Hd,
    /// 3840 × 2160.
    Uhd,
    /// 1080 × 1080.
    Square,
    /// 1080 × 1920, for a phone held upright.
    Tall,
    /// The picture's own shape, 1920 pixels on its longer side.
    Picture,
}

impl VideoFrame {
    pub const ALL: [VideoFrame; 5] = [
        VideoFrame::Hd,
        VideoFrame::Uhd,
        VideoFrame::Square,
        VideoFrame::Tall,
        VideoFrame::Picture,
    ];

    /// The frame's name in the list of sizes.
    pub fn label(self) -> &'static str {
        match self {
            VideoFrame::Hd => "1080p · 1920 × 1080",
            VideoFrame::Uhd => "4K · 3840 × 2160",
            VideoFrame::Square => "Square · 1080 × 1080",
            VideoFrame::Tall => "Upright · 1080 × 1920",
            VideoFrame::Picture => "The picture's shape",
        }
    }

    /// The frame's name as a file or a command gives it.
    pub fn key(self) -> &'static str {
        match self {
            VideoFrame::Hd => "hd",
            VideoFrame::Uhd => "uhd",
            VideoFrame::Square => "square",
            VideoFrame::Tall => "tall",
            VideoFrame::Picture => "picture",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|frame| frame.key() == key)
    }

    /// The frame's width and height in pixels for a picture of `picture`
    /// pixels. Both are even, as video encoders need.
    pub fn size(self, picture: (usize, usize)) -> (usize, usize) {
        match self {
            VideoFrame::Hd => (1920, 1080),
            VideoFrame::Uhd => (3840, 2160),
            VideoFrame::Square => (1080, 1080),
            VideoFrame::Tall => (1080, 1920),
            VideoFrame::Picture => {
                let (width, height) = (picture.0.max(1) as f64, picture.1.max(1) as f64);
                let scale = 1920.0 / width.max(height);
                let even = |side: f64| (((side * scale) / 2.0).round() as usize * 2).max(16);
                (even(width), even(height))
            }
        }
    }
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// One stop of a video: where the camera is, and how long it takes to
/// come here and stays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoStop {
    pub id: Uuid,
    /// The pixel of the picture the camera centers, in the document's
    /// pixels. `None` is the middle of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<[f32; 2]>,
    /// How far the camera has flown toward the main nebula, from 0, where
    /// the picture is seen as it was taken, to [`VideoStop::MOST_FLY_IN`].
    pub fly_in: f32,
    /// How much the lens magnifies, from 1.
    pub zoom: f32,
    /// The frame's turn, in degrees counterclockwise.
    #[serde(default)]
    pub turn: f32,
    /// Seconds the camera takes to come here from the stop before. The
    /// first stop has no stop before it, so its travel is not used.
    pub travel: f32,
    /// Seconds the camera stays here.
    #[serde(default)]
    pub hold: f32,
    /// Degrees the frame turns counterclockwise while the camera stays
    /// here. Later stops' turns count from where it ends.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spin: f32,
    /// How much of the way left to the nebula the camera flies on while it
    /// stays here, from 0 to [`VideoStop::MOST_FLY_IN`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub push: f32,
    /// How much of its way here the camera turns to look rather than
    /// moves across, from 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f32,
    /// Whether a wide view here moves toward the whole picture rather than
    /// keeping `aim` in the middle, as a planned tour's stops do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pull_back: bool,
    /// What the video says while the camera is here, when titles are on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The distance, in parsecs, of what the camera centers `aim` on: a
    /// depth plane's when the stop is of one. `None` is the distance of
    /// whatever the picture shows at `aim`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_pc: Option<f64>,
}

impl VideoStop {
    /// The farthest a camera flies in: Seiza takes less than all the way.
    pub const MOST_FLY_IN: f32 = 0.95;
    /// The range of the lens.
    pub const ZOOMS: [f32; 2] = [1.0, 8.0];
    /// The range of a stop's travel, in seconds.
    pub const TRAVELS: [f32; 2] = [0.5, 60.0];
    /// The longest a camera stays, in seconds.
    pub const LONGEST_HOLD: f32 = 30.0;

    /// A stop that shows the whole picture as it was taken.
    pub fn whole() -> Self {
        Self {
            id: Uuid::new_v4(),
            aim: None,
            fly_in: 0.0,
            zoom: 1.0,
            turn: 0.0,
            travel: 5.0,
            hold: 1.0,
            spin: 0.0,
            push: 0.0,
            pan: 0.0,
            pull_back: false,
            title: None,
            depth_pc: None,
        }
    }

    /// The stop with every setting inside its range, and a number where
    /// one was not a number.
    pub fn within_limits(mut self) -> Self {
        let number = |value: f32, otherwise: f32| if value.is_finite() { value } else { otherwise };
        self.fly_in = number(self.fly_in, 0.0).clamp(0.0, Self::MOST_FLY_IN);
        self.zoom = number(self.zoom, 1.0).clamp(Self::ZOOMS[0], Self::ZOOMS[1]);
        self.turn = number(self.turn, 0.0).clamp(-720.0, 720.0);
        self.travel = number(self.travel, 5.0).clamp(Self::TRAVELS[0], Self::TRAVELS[1]);
        self.hold = number(self.hold, 0.0).clamp(0.0, Self::LONGEST_HOLD);
        self.spin = number(self.spin, 0.0).clamp(-720.0, 720.0);
        self.push = number(self.push, 0.0).clamp(0.0, Self::MOST_FLY_IN);
        self.pan = number(self.pan, 0.0).clamp(0.0, 1.0);
        self.aim = self
            .aim
            .filter(|aim| aim.iter().all(|value| value.is_finite()));
        self.depth_pc = self
            .depth_pc
            .filter(|parsecs| parsecs.is_finite() && *parsecs > 0.0);
        self.title = self
            .title
            .map(|title| title.trim().to_string())
            .filter(|title| !title.is_empty());
        self
    }
}

/// A fly-through video of the picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParallaxVideo {
    /// The camera's stops, in order: at least two.
    pub stops: Vec<VideoStop>,
    #[serde(default)]
    pub frame: VideoFrame,
    /// Frames a second.
    pub fps: u32,
    /// Whether the video ends where it began, so it can play in a loop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looped: bool,
    /// Whether each stop's title is shown while the camera is there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub titles: bool,
    /// Whether the catalog's objects are labelled with their names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub labels: bool,
    /// A line of text in the corner of every frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark: Option<String>,
    /// Whether frames are drawn at twice the size and averaged down, which
    /// keeps fine detail steady as the camera moves and takes about four
    /// times as long.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fine: bool,
}

impl ParallaxVideo {
    /// The frame rates offered.
    pub const RATES: [u32; 4] = [24, 30, 50, 60];
    /// The most stops a video has.
    pub const MOST_STOPS: usize = 40;

    /// The video a picture starts with: the whole picture, then a flight
    /// toward its middle. Its two stops have the same ids each time, so a
    /// picture that keeps no video yet can be shown this one, with a stop
    /// selected, before the first change keeps it.
    pub fn starting() -> Self {
        Self {
            stops: vec![
                VideoStop {
                    id: Uuid::from_u128(1),
                    ..VideoStop::whole()
                },
                VideoStop {
                    id: Uuid::from_u128(2),
                    fly_in: 0.4,
                    travel: 8.0,
                    ..VideoStop::whole()
                },
            ],
            frame: VideoFrame::Hd,
            fps: 30,
            looped: false,
            titles: false,
            labels: false,
            watermark: None,
            fine: false,
        }
    }

    /// The video with every setting inside its range and at least two
    /// stops.
    pub fn within_limits(mut self) -> Self {
        self.stops.truncate(Self::MOST_STOPS);
        self.stops = self
            .stops
            .into_iter()
            .map(VideoStop::within_limits)
            .collect();
        while self.stops.len() < 2 {
            self.stops.push(VideoStop::whole());
        }
        if !Self::RATES.contains(&self.fps) {
            self.fps = 30;
        }
        self.watermark = self
            .watermark
            .map(|words| words.trim().to_string())
            .filter(|words| !words.is_empty());
        self
    }

    /// The video's length in seconds as its stops give it: each stop's
    /// travel after the first, and every hold. A looped video also flies
    /// back to its first stop, which Seiza times.
    pub fn seconds(&self) -> f32 {
        self.stops
            .iter()
            .enumerate()
            .map(|(at, stop)| {
                if at == 0 {
                    stop.hold
                } else {
                    stop.travel + stop.hold
                }
            })
            .sum()
    }

    pub fn stop(&self, id: Uuid) -> Option<&VideoStop> {
        self.stops.iter().find(|stop| stop.id == id)
    }

    /// What a stop is called where the stops are listed: its title, or
    /// what it shows.
    pub fn stop_name(&self, at: usize) -> String {
        let Some(stop) = self.stops.get(at) else {
            return String::new();
        };
        match &stop.title {
            Some(title) => title.clone(),
            None if stop.aim.is_none() && stop.fly_in == 0.0 && stop.zoom == 1.0 => {
                "Whole picture".to_string()
            }
            None => format!("Stop {}", at + 1),
        }
    }

    /// Where the stop `id` is among the stops.
    pub fn position(&self, id: Uuid) -> Option<usize> {
        self.stops.iter().position(|stop| stop.id == id)
    }
}

impl Document {
    /// The picture's video, begun as [`ParallaxVideo::starting`] when it
    /// has none.
    pub fn video_or_start(&mut self) -> &mut ParallaxVideo {
        self.video.get_or_insert_with(ParallaxVideo::starting)
    }

    /// Replaces the video's stops, as a planned tour does. Fewer than two
    /// stops change nothing.
    pub fn set_video_stops(&mut self, stops: Vec<VideoStop>) -> bool {
        if stops.len() < 2 {
            return false;
        }
        let video = self.video_or_start();
        video.stops = stops;
        *video = video.clone().within_limits();
        true
    }

    /// Adds a stop after the stop `after`, or at the end: a copy of the
    /// stop before it that the camera takes five seconds to reach, so the
    /// video is the same until the new stop is changed. Returns its id.
    pub fn add_video_stop(&mut self, after: Option<Uuid>) -> Option<Uuid> {
        let video = self.video_or_start();
        if video.stops.len() >= ParallaxVideo::MOST_STOPS {
            return None;
        }
        let at = after
            .and_then(|id| video.position(id))
            .unwrap_or(video.stops.len() - 1);
        let stop = VideoStop {
            id: Uuid::new_v4(),
            travel: 5.0,
            hold: 1.0,
            spin: 0.0,
            push: 0.0,
            title: None,
            ..video.stops[at].clone()
        };
        let id = stop.id;
        video.stops.insert(at + 1, stop);
        Some(id)
    }

    /// Removes the stop `id`. A video keeps two stops at least.
    pub fn remove_video_stop(&mut self, id: Uuid) -> bool {
        let Some(video) = self.video.as_mut() else {
            return false;
        };
        if video.stops.len() <= 2 {
            return false;
        }
        let before = video.stops.len();
        video.stops.retain(|stop| stop.id != id);
        video.stops.len() != before
    }

    /// Moves the stop `id` one place earlier or later.
    pub fn move_video_stop(&mut self, id: Uuid, earlier: bool) -> bool {
        let Some(video) = self.video.as_mut() else {
            return false;
        };
        let Some(at) = video.position(id) else {
            return false;
        };
        let to = if earlier {
            at.checked_sub(1)
        } else {
            Some(at + 1).filter(|to| *to < video.stops.len())
        };
        match to {
            Some(to) => {
                video.stops.swap(at, to);
                true
            }
            None => false,
        }
    }

    /// Changes the stop `id` and keeps it inside its limits.
    pub fn change_video_stop(&mut self, id: Uuid, change: impl FnOnce(&mut VideoStop)) -> bool {
        let Some(stop) = self
            .video
            .as_mut()
            .and_then(|video| video.stops.iter_mut().find(|stop| stop.id == id))
        else {
            return false;
        };
        let mut changed = stop.clone();
        change(&mut changed);
        changed.id = id;
        *stop = changed.within_limits();
        true
    }

    /// The layers that show the stars a star removal took out of a stack,
    /// or their halos or spikes kept apart, which belong to the stars.
    pub fn star_layers(&self) -> Vec<Uuid> {
        self.layers()
            .iter()
            .filter(|layer| match &layer.source {
                LayerSource::Band { band } => matches!(
                    band.as_str().made(),
                    Some((_, Made::Stars | Made::Halos | Made::Spikes))
                ),
                _ => false,
            })
            .map(|layer| layer.id)
            .collect()
    }

    /// The document with its star layers hidden: the picture without its
    /// stars. `None` when no shown layer is of removed stars, so the
    /// picture's stars cannot be told from the rest of it.
    pub fn without_stars(&self) -> Option<Document> {
        let stars = self.star_layers();
        let mut starless = self.clone();
        let mut hidden = 0;
        for id in stars {
            if let Some(layer) = starless.layer_mut(id).filter(|layer| layer.visible) {
                layer.visible = false;
                hidden += 1;
            }
        }
        (hidden > 0).then_some(starless)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_starts_with_the_whole_picture_and_a_flight_in() {
        let mut document = Document::new("Video");
        assert!(document.video.is_none());
        let video = document.video_or_start().clone();
        assert_eq!(video.stops.len(), 2);
        assert_eq!(video.stops[0].fly_in, 0.0);
        assert!(video.stops[1].fly_in > 0.0);
        // One second at the start, eight to fly in, one at the end.
        assert_eq!(video.seconds(), 10.0);
        assert_eq!(video.frame.size((9000, 6000)), (1920, 1080));
        // The starting video is the same each time it is made.
        assert_eq!(video, ParallaxVideo::starting());
        assert_eq!(video.stop_name(0), "Whole picture");
        assert_eq!(video.stop_name(1), "Stop 2");
    }

    #[test]
    fn a_frame_of_the_picture_s_shape_has_even_sides() {
        assert_eq!(VideoFrame::Picture.size((9506, 6288)), (1920, 1270));
        assert_eq!(VideoFrame::Picture.size((3000, 4001)), (1440, 1920));
        for frame in VideoFrame::ALL {
            let (width, height) = frame.size((4001, 3001));
            assert!(width % 2 == 0 && height % 2 == 0, "{frame:?}");
            assert_eq!(VideoFrame::from_key(frame.key()), Some(frame));
        }
    }

    #[test]
    fn stops_are_added_moved_and_removed() {
        let mut document = Document::new("Video");
        let first = document.video_or_start().stops[0].id;
        let last = document.video_or_start().stops[1].id;
        // A new stop copies the stop before it.
        let added = document.add_video_stop(Some(first)).unwrap();
        let video = document.video.clone().unwrap();
        assert_eq!(video.position(added), Some(1));
        assert_eq!(video.stops[1].fly_in, video.stops[0].fly_in);
        assert_eq!(video.stops[1].travel, 5.0);
        // With no stop named it goes to the end, as a copy of the last.
        let at_end = document.add_video_stop(None).unwrap();
        let video = document.video.clone().unwrap();
        assert_eq!(video.position(at_end), Some(3));
        assert_eq!(video.stops[3].fly_in, video.stop(last).unwrap().fly_in);
        // Moving past either end changes nothing.
        assert!(!document.move_video_stop(first, true));
        assert!(document.move_video_stop(first, false));
        assert_eq!(document.video.as_ref().unwrap().position(first), Some(1));
        assert!(!document.move_video_stop(at_end, false));
        // Two stops are kept.
        assert!(document.remove_video_stop(added));
        assert!(document.remove_video_stop(at_end));
        assert!(!document.remove_video_stop(first));
        assert_eq!(document.video.as_ref().unwrap().stops.len(), 2);
    }

    #[test]
    fn a_changed_stop_stays_inside_its_limits() {
        let mut document = Document::new("Video");
        let id = document.video_or_start().stops[1].id;
        assert!(document.change_video_stop(id, |stop| {
            stop.fly_in = 3.0;
            stop.zoom = 0.1;
            stop.travel = f32::NAN;
            stop.hold = -4.0;
            stop.title = Some("  ".to_string());
            stop.aim = Some([f32::INFINITY, 2.0]);
            stop.id = Uuid::new_v4();
        }));
        let stop = document.video.as_ref().unwrap().stop(id).unwrap().clone();
        assert_eq!(stop.fly_in, VideoStop::MOST_FLY_IN);
        assert_eq!(stop.zoom, 1.0);
        assert_eq!(stop.travel, 5.0);
        assert_eq!(stop.hold, 0.0);
        assert_eq!(stop.title, None);
        assert_eq!(stop.aim, None);
        assert!(!document.change_video_stop(Uuid::new_v4(), |_| {}));
    }

    #[test]
    fn an_edit_to_the_video_is_described_by_what_it_did() {
        use crate::studio::describe_edit;
        let plain = Document::new("Video");
        let mut started = plain.clone();
        started.video_or_start();
        assert_eq!(describe_edit(&plain, &started), "Started the video");
        let mut added = started.clone();
        added.add_video_stop(None).unwrap();
        assert_eq!(describe_edit(&started, &added), "Added a stop to the video");
        assert_eq!(
            describe_edit(&added, &started),
            "Removed a stop from the video"
        );
        // A planned tour replaces every stop, however many it has.
        let mut toured = started.clone();
        let tour = (0..5).map(|_| VideoStop::whole()).collect();
        assert!(toured.set_video_stops(tour));
        assert_eq!(
            describe_edit(&started, &toured),
            "Changed the video's stops"
        );
    }

    #[test]
    fn a_video_is_written_with_the_document_and_read_back() {
        let mut document = Document::new("Video");
        assert!(!document.to_json().contains("\"video\""));
        let id = document.video_or_start().stops[1].id;
        document.change_video_stop(id, |stop| {
            stop.aim = Some([120.0, 80.0]);
            stop.title = Some("The far cloud".to_string());
            stop.depth_pc = Some(3600.0);
        });
        document.video_or_start().looped = true;
        let read = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(read.video, document.video);
        // A video with one stop, as a file written by hand may hold, is
        // given a second when it is brought inside its limits.
        let mut short = document.video.clone().unwrap();
        short.stops.truncate(1);
        short.fps = 7;
        let mended = short.within_limits();
        assert_eq!(mended.stops.len(), 2);
        assert_eq!(mended.fps, 30);
    }

    #[test]
    fn a_picture_without_star_layers_has_no_starless_version() {
        let document = Document::new("Video");
        assert!(document.star_layers().is_empty());
        assert!(document.without_stars().is_none());
    }
}
