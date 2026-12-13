//! A video of a picture's processing: the picture as it was stacked, then
//! with each of its steps in the order they run, up to the finished
//! picture.
//!
//! The document keeps the video as a list of key frames. Each shows the
//! picture up to one step, from a place of its own, for a while, and may
//! have a title. A key frame follows what its step edits, as the canvas
//! does while a person edits the step: a step of one input shows that
//! input in gray, and a layer's own edit shows that layer alone
//! ([`KeyView`]). The picture changes from one key frame's to the next's
//! as the video travels between them. `psf_studio_scene::steps_video`
//! renders the pictures and draws the frames; this module holds what a
//! person sets, and which steps a picture has to show.
//!
//! Places are in the document's pixels, as a mask's are, whatever the
//! crop.

use super::flow::flow_operations as op;
use super::place::{input_steps, Place};
use super::video::VideoFrame;
use super::{is_input_group, Document, StageKind, StepRecord};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How much of the picture's processing a key frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShownUpTo {
    /// The stacks combined, before any step. What no step has stretched
    /// yet is drawn with an automatic stretch, as the canvas draws it.
    Stacks,
    /// This step and every step that runs before it.
    Step(Uuid),
    /// The picture as it is.
    Finished,
}

/// What of the picture a key frame shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyView {
    /// What the key frame's step edits, as the canvas shows it while a
    /// person edits the step: one input in gray, or one layer alone. A
    /// step on a group of inputs, on every input or on the whole picture
    /// shows the whole picture.
    #[default]
    Edited,
    /// The whole picture.
    Picture,
}

impl KeyView {
    pub const ALL: [KeyView; 2] = [KeyView::Edited, KeyView::Picture];

    /// The name PSF Studio shows.
    pub fn label(self) -> &'static str {
        match self {
            KeyView::Edited => "What the step edits",
            KeyView::Picture => "Whole picture",
        }
    }

    /// The name a file or a command gives it.
    pub fn key(self) -> &'static str {
        match self {
            KeyView::Edited => "edited",
            KeyView::Picture => "picture",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.key() == key)
    }
}

/// The picture a key frame is drawn from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum KeyPicture {
    /// The whole picture, up to this much of its processing. A step is
    /// the last of its point's, and a step that is gone reads as the
    /// finished picture, so two key frames of one picture are equal.
    Whole(ShownUpTo),
    /// What a canvas pane shows at this place: one input in gray, or one
    /// layer alone.
    Place(Place),
}

/// What a document gives each key frame of its steps video, in the key
/// frames' order: a render needs these and no more of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeysShown {
    /// The title the video shows at each key frame: none while titles
    /// are off.
    pub titles: Vec<Option<String>>,
    /// The picture each key frame is drawn from.
    pub pictures: Vec<KeyPicture>,
}

/// How the picture changes between two key frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepChange {
    /// The next picture fades in over the one before.
    #[default]
    Fade,
    /// A line crosses the picture from the left, with the next picture
    /// behind it.
    Wipe,
}

impl StepChange {
    pub const ALL: [StepChange; 2] = [StepChange::Fade, StepChange::Wipe];

    /// The name PSF Studio shows.
    pub fn label(self) -> &'static str {
        match self {
            StepChange::Fade => "Fade",
            StepChange::Wipe => "Wipe",
        }
    }

    /// The name a file or a command gives it.
    pub fn key(self) -> &'static str {
        match self {
            StepChange::Fade => "fade",
            StepChange::Wipe => "wipe",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|change| change.key() == key)
    }
}

/// One key frame of a steps video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepKey {
    pub id: Uuid,
    pub shows: ShownUpTo,
    /// Whether the key frame shows what its step edits, or the whole
    /// picture.
    #[serde(default)]
    pub view: KeyView,
    /// The pixel of the picture the frame centers, in the document's
    /// pixels. `None` is the middle of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<[f32; 2]>,
    /// How much the frame magnifies, from 1, where the whole picture
    /// shows.
    pub zoom: f32,
    /// Seconds the video takes to come here from the key frame before:
    /// the picture changes and the view moves over this time. The first
    /// key frame has none before it, so its travel is not used.
    pub travel: f32,
    /// Seconds the video stays here.
    pub hold: f32,
    /// What the video says here, when titles are on. `None` is the name
    /// of what the key frame shows ([`StepsVideo::title`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl StepKey {
    pub const ZOOMS: [f32; 2] = [1.0, 8.0];
    pub const TRAVELS: [f32; 2] = [0.2, 30.0];
    pub const LONGEST_HOLD: f32 = 30.0;

    /// A key frame of the whole picture.
    pub fn of(shows: ShownUpTo) -> Self {
        Self {
            id: Uuid::new_v4(),
            shows,
            view: KeyView::default(),
            aim: None,
            zoom: 1.0,
            travel: 1.0,
            hold: 1.5,
            title: None,
        }
    }

    /// The key frame with every value inside its limits.
    pub fn within_limits(mut self) -> Self {
        let number = |value: f32, otherwise: f32| if value.is_finite() { value } else { otherwise };
        self.zoom = number(self.zoom, 1.0).clamp(Self::ZOOMS[0], Self::ZOOMS[1]);
        self.travel = number(self.travel, 1.0).clamp(Self::TRAVELS[0], Self::TRAVELS[1]);
        self.hold = number(self.hold, 0.0).clamp(0.0, Self::LONGEST_HOLD);
        self.aim = self
            .aim
            .filter(|aim| aim.iter().all(|value| value.is_finite()));
        self.title = self
            .title
            .map(|title| title.trim().to_string())
            .filter(|title| !title.is_empty());
        self
    }
}

/// A picture's steps video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepsVideo {
    /// The key frames, in the order the video shows them. One at least.
    pub keys: Vec<StepKey>,
    #[serde(default)]
    pub frame: VideoFrame,
    /// Frames a second.
    pub fps: u32,
    #[serde(default)]
    pub change: StepChange,
    /// Whether each key frame's title shows while the video is at it.
    #[serde(default = "yes")]
    pub titles: bool,
    /// Words written small in the frame's corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark: Option<String>,
}

fn yes() -> bool {
    true
}

/// What a step edits, as far as a key frame follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Edited {
    /// A group of inputs, every input, an adjustment of the layers
    /// beneath it, or the finished picture.
    Picture,
    /// One input.
    Input(String),
    /// One layer's own edit.
    Layer(Uuid),
}

/// One step that is on, as the video's points are made from it.
struct RunStep {
    id: Uuid,
    name: String,
    /// The name of what the step applies to: an input's, a group's or a
    /// layer's. `None` is every input, or the whole picture.
    on: Option<String>,
    edited: Edited,
}

/// A point in a picture's processing that a key frame can show: one step,
/// or several of one kind that run one after another on the same thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepPoint {
    /// The steps the point adds to the point before it, in the order
    /// they run.
    pub steps: Vec<Uuid>,
    /// The point's name: its steps' name and, when another point has
    /// steps of that name, what these apply to.
    pub name: String,
    /// What the canvas shows while a person edits the point's last step,
    /// when that is one input or one layer. `None` is the whole picture.
    pub place: Option<Place>,
}

impl StepPoint {
    /// The last of the point's steps: the picture at the point is the
    /// picture up to this step.
    pub fn last(&self) -> Uuid {
        *self.steps.last().expect("a point has a step")
    }
}

/// The name of the picture before any step.
pub const STACKS_NAME: &str = "Stacked";

impl StepsVideo {
    /// The frame rates a video may have, as a fly-through's.
    pub const RATES: [u32; 4] = super::video::ParallaxVideo::RATES;
    /// How many key frames a video may have.
    pub const MOST_KEYS: usize = 120;

    /// The video a picture starts with: the stacks, then each point of
    /// `document`'s processing with its name as its title, then the
    /// finished picture without one. The same each time it is made for
    /// the same steps.
    pub fn planned(document: &Document) -> Self {
        let mut keys = vec![StepKey {
            id: Uuid::from_u128(1),
            hold: 2.0,
            ..StepKey::of(ShownUpTo::Stacks)
        }];
        for point in document.step_points() {
            keys.push(StepKey {
                // The same id each time, from the step's.
                id: Uuid::from_u128(point.last().as_u128() ^ 0x5eed),
                ..StepKey::of(ShownUpTo::Step(point.last()))
            });
        }
        keys.push(StepKey {
            id: Uuid::from_u128(2),
            hold: 3.0,
            ..StepKey::of(ShownUpTo::Finished)
        });
        keys.truncate(Self::MOST_KEYS);
        Self {
            keys,
            frame: VideoFrame::Picture,
            fps: 30,
            change: StepChange::Fade,
            titles: true,
            watermark: None,
        }
    }

    /// The video with every value inside its limits.
    pub fn within_limits(mut self) -> Self {
        self.keys.truncate(Self::MOST_KEYS);
        self.keys = self.keys.into_iter().map(StepKey::within_limits).collect();
        if self.keys.is_empty() {
            self.keys.push(StepKey::of(ShownUpTo::Finished));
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

    /// The video's length in seconds.
    pub fn seconds(&self) -> f32 {
        self.key_times()
            .last()
            .map_or(0.0, |(_, leaves)| *leaves as f32)
    }

    /// When the video reaches each key frame and leaves it, in seconds
    /// from the start.
    pub fn key_times(&self) -> Vec<(f64, f64)> {
        let mut now = 0.0;
        self.keys
            .iter()
            .enumerate()
            .map(|(at, key)| {
                if at > 0 {
                    now += f64::from(key.travel);
                }
                let reached = now;
                now += f64::from(key.hold);
                (reached, now)
            })
            .collect()
    }

    pub fn key(&self, id: Uuid) -> Option<&StepKey> {
        self.keys.iter().find(|key| key.id == id)
    }

    pub fn position(&self, id: Uuid) -> Option<usize> {
        self.keys.iter().position(|key| key.id == id)
    }

    /// The name of what the key frame at `at` shows in `document`: the
    /// name of its step's point, or of the stacks. The finished picture
    /// has none.
    pub fn shown_name(&self, document: &Document, at: usize) -> String {
        match self.keys.get(at).map(|key| key.shows) {
            Some(ShownUpTo::Stacks) => STACKS_NAME.to_string(),
            Some(ShownUpTo::Step(step)) => document
                .step_points()
                .into_iter()
                .find(|point| point.steps.contains(&step))
                .map_or_else(String::new, |point| point.name),
            Some(ShownUpTo::Finished) | None => String::new(),
        }
    }

    /// The title the video shows at the key frame at `at`: the one a
    /// person gave it, or the name of what it shows.
    pub fn title(&self, document: &Document, at: usize) -> Option<String> {
        let own = self.keys.get(at).and_then(|key| key.title.clone());
        own.or_else(|| Some(self.shown_name(document, at)))
            .filter(|title| !title.is_empty())
    }

    /// What `document` gives each key frame: its title and the picture
    /// it is drawn from.
    pub fn keys_shown(&self, document: &Document) -> KeysShown {
        let points = document.step_points();
        KeysShown {
            titles: self.shown_titles(document),
            pictures: self
                .keys
                .iter()
                .map(|key| key_picture(&points, key))
                .collect(),
        }
    }

    /// The title the video shows at each key frame, in their order: none
    /// while titles are off.
    pub fn shown_titles(&self, document: &Document) -> Vec<Option<String>> {
        (0..self.keys.len())
            .map(|at| self.titles.then(|| self.title(document, at)).flatten())
            .collect()
    }

    /// The key frame's name in the timeline: its title, or `Finished
    /// picture` for the finished picture without one.
    pub fn key_name(&self, document: &Document, at: usize) -> String {
        self.title(document, at)
            .unwrap_or_else(|| match self.keys.get(at).map(|key| key.shows) {
                Some(ShownUpTo::Finished) => "Finished picture".to_string(),
                _ => "A step that is gone".to_string(),
            })
    }
}

/// The picture `key` is drawn from, in a document whose points are
/// `points`.
fn key_picture(points: &[StepPoint], key: &StepKey) -> KeyPicture {
    let ShownUpTo::Step(step) = key.shows else {
        return KeyPicture::Whole(key.shows);
    };
    let Some(point) = points.iter().find(|point| point.steps.contains(&step)) else {
        return KeyPicture::Whole(ShownUpTo::Finished);
    };
    match (&point.place, key.view) {
        (Some(Place::Input { channel, .. }), KeyView::Edited) => KeyPicture::Place(Place::Input {
            channel: channel.clone(),
            after: Some(step),
        }),
        (Some(Place::LayerEdit { layer, .. }), KeyView::Edited) => {
            KeyPicture::Place(Place::LayerEdit {
                layer: *layer,
                after: Some(step),
            })
        }
        _ => KeyPicture::Whole(ShownUpTo::Step(point.last())),
    }
}

/// Whether a step is one the video can show: on, and not a record kept
/// for PSF Guard's color previews that draws nothing.
fn shown_in_a_video(step: &StepRecord) -> bool {
    step.enabled && ![op::FOLLOW_CHANNELS, op::OTHER].contains(&step.kind.name())
}

impl Document {
    /// The picture's steps that are on, in the order they run, each with
    /// what it applies to.
    ///
    /// The steps of the inputs come first, then each layer's own steps
    /// and the adjustment layers from the bottom layer up, then the
    /// steps on the finished picture.
    fn steps_in_run_order(&self) -> Vec<RunStep> {
        let channels = self.channels();
        let mut steps = Vec::new();
        let mut take = |step: &StepRecord, on: Option<String>, edited: Edited| {
            if shown_in_a_video(step) {
                steps.push(RunStep {
                    id: step.id,
                    name: step.kind.name().to_string(),
                    on,
                    edited,
                });
            }
        };
        for stage in [StageKind::Linear, StageKind::Stretch, StageKind::Combine] {
            for step in &self.stage(stage).steps {
                // A step of one input is listed under that input, where a
                // person selects it and sees the input.
                let input = step.band.as_deref().filter(|band| {
                    !is_input_group(band)
                        && channels.iter().any(|channel| channel == band)
                        && input_steps(self, band).iter().any(|row| row.id == step.id)
                });
                take(
                    step,
                    step.band.as_deref().map(|band| self.input_label(band)),
                    input.map_or(Edited::Picture, |input| Edited::Input(input.to_string())),
                );
            }
        }
        for layer in self.layers() {
            for step in &layer.steps {
                take(step, Some(layer.name.clone()), Edited::Layer(layer.id));
            }
            // An adjustment layer's step is on while its layer is shown.
            if let Some(step) = layer.source.adjustment_step()
                && layer.visible
            {
                take(
                    &StepRecord {
                        enabled: true,
                        ..step.clone()
                    },
                    None,
                    Edited::Picture,
                );
            }
        }
        for step in &self.stage(StageKind::Finish).steps {
            take(step, None, Edited::Picture);
        }
        steps
    }

    /// The points of the picture's processing a steps video can show, in
    /// the order they run: each step that is on. Steps of one name that
    /// run one after another are one point, unless they are steps of
    /// different inputs or layers, which a key frame shows one at a time.
    pub fn step_points(&self) -> Vec<StepPoint> {
        struct Point {
            steps: Vec<Uuid>,
            name: String,
            ons: Vec<String>,
            edited: Edited,
        }
        let mut points: Vec<Point> = Vec::new();
        for step in self.steps_in_run_order() {
            match points.last_mut() {
                Some(point) if point.name == step.name && point.edited == step.edited => {
                    point.steps.push(step.id);
                    if let Some(on) = step.on
                        && !point.ons.contains(&on)
                    {
                        point.ons.push(on);
                    }
                }
                _ => points.push(Point {
                    steps: vec![step.id],
                    name: step.name,
                    ons: step.on.into_iter().collect(),
                    edited: step.edited,
                }),
            }
        }
        let repeated = |name: &str| points.iter().filter(|other| other.name == name).count() > 1;
        points
            .iter()
            .map(|point| {
                let last = *point.steps.last().expect("a point has a step");
                StepPoint {
                    steps: point.steps.clone(),
                    name: if repeated(&point.name) && !point.ons.is_empty() {
                        format!("{} · {}", point.name, point.ons.join(", "))
                    } else {
                        point.name.clone()
                    },
                    place: match &point.edited {
                        Edited::Picture => None,
                        Edited::Input(channel) => Some(Place::Input {
                            channel: channel.clone(),
                            after: Some(last),
                        }),
                        Edited::Layer(layer) => Some(Place::LayerEdit {
                            layer: *layer,
                            after: Some(last),
                        }),
                    },
                }
            })
            .collect()
    }

    /// What the canvas shows while a person edits the step a key frame
    /// shows, when the key frame follows that and the step is one
    /// input's or one layer's. `None` is the whole picture, up to what
    /// the key frame shows.
    pub fn step_key_place(&self, key: &StepKey) -> Option<Place> {
        match key_picture(&self.step_points(), key) {
            KeyPicture::Place(place) => Some(place),
            KeyPicture::Whole(_) => None,
        }
    }

    /// Whether a key frame that shows `shows` has something of its own to
    /// follow: its step is one input's or one layer's. The view of any
    /// other key frame is the whole picture whatever it is set to.
    pub fn step_key_can_follow(&self, shows: ShownUpTo) -> bool {
        let ShownUpTo::Step(step) = shows else {
            return false;
        };
        self.step_points()
            .iter()
            .any(|point| point.steps.contains(&step) && point.place.is_some())
    }

    /// The document as it was up to a point of its processing: every step
    /// that runs after what `shows` names is turned off. Nothing else
    /// changes, so each layer still shows its input.
    ///
    /// A step the document no longer has, or one that is off, is taken as
    /// the finished picture.
    pub fn shown_up_to(&self, shows: ShownUpTo) -> Document {
        let steps = self.steps_in_run_order();
        let kept = match shows {
            ShownUpTo::Finished => return self.clone(),
            ShownUpTo::Stacks => 0,
            ShownUpTo::Step(last) => match steps.iter().position(|step| step.id == last) {
                Some(at) => at + 1,
                None => return self.clone(),
            },
        };
        let mut earlier = self.clone();
        for step in &steps[kept..] {
            earlier.set_step_enabled(step.id, false);
        }
        earlier
    }

    /// The picture's steps video: the one it keeps, or the one planned
    /// from its steps.
    pub fn steps_video_now(&self) -> StepsVideo {
        match &self.steps_video {
            // A document from a file may hold what no edit here leaves.
            Some(video) => video.clone().within_limits(),
            None => StepsVideo::planned(self),
        }
    }

    /// The picture's steps video, started from its steps when it has
    /// none.
    pub fn steps_video_or_start(&mut self) -> &mut StepsVideo {
        if self.steps_video.is_none() {
            self.steps_video = Some(StepsVideo::planned(self));
        }
        self.steps_video.as_mut().expect("the video was just made")
    }

    /// Adds a key frame after `after`, or at the end: a copy of the one
    /// before it, so a person changes only what differs. Returns its id.
    /// `None` when the video has as many key frames as it may.
    pub fn add_step_key(&mut self, after: Option<Uuid>) -> Option<Uuid> {
        let video = self.steps_video_or_start();
        if video.keys.len() >= StepsVideo::MOST_KEYS {
            return None;
        }
        let at = after
            .and_then(|id| video.position(id))
            .unwrap_or(video.keys.len() - 1);
        let key = StepKey {
            id: Uuid::new_v4(),
            title: None,
            ..video.keys[at].clone()
        };
        let id = key.id;
        video.keys.insert(at + 1, key);
        Some(id)
    }

    /// Removes a key frame. A video keeps one at least.
    pub fn remove_step_key(&mut self, id: Uuid) -> bool {
        let video = self.steps_video_or_start();
        if video.keys.len() <= 1 {
            return false;
        }
        let before = video.keys.len();
        video.keys.retain(|key| key.id != id);
        video.keys.len() != before
    }

    /// Moves a key frame one place earlier or later.
    pub fn move_step_key(&mut self, id: Uuid, earlier: bool) -> bool {
        let video = self.steps_video_or_start();
        let Some(at) = video.position(id) else {
            return false;
        };
        let to = if earlier {
            at.checked_sub(1)
        } else {
            Some(at + 1).filter(|to| *to < video.keys.len())
        };
        match to {
            Some(to) => {
                video.keys.swap(at, to);
                true
            }
            None => false,
        }
    }

    /// Changes the key frame `id` and keeps it inside its limits.
    pub fn change_step_key(&mut self, id: Uuid, change: impl FnOnce(&mut StepKey)) -> bool {
        let video = self.steps_video_or_start();
        let Some(key) = video.keys.iter_mut().find(|key| key.id == id) else {
            return false;
        };
        let mut changed = key.clone();
        change(&mut changed);
        changed.id = id;
        *key = changed.within_limits();
        true
    }

    /// What the key frame `id` can show next after what it shows, or
    /// before it: the stacks, each point in order, then the finished
    /// picture. `None` at either end.
    pub fn step_key_shows_next(&self, shows: ShownUpTo, later: bool) -> Option<ShownUpTo> {
        let mut all = vec![ShownUpTo::Stacks];
        let points = self.step_points();
        all.extend(points.iter().map(|point| ShownUpTo::Step(point.last())));
        all.push(ShownUpTo::Finished);
        let at = match shows {
            ShownUpTo::Stacks => 0,
            ShownUpTo::Finished => all.len() - 1,
            ShownUpTo::Step(step) => points
                .iter()
                .position(|point| point.steps.contains(&step))
                .map_or(all.len() - 1, |at| at + 1),
        };
        let to = if later { at + 1 } else { at.checked_sub(1)? };
        all.get(to).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_steps::Accepts;
    use crate::studio::{LayerRecord, LayerSource, StepKind};

    fn step(name: &str, band: Option<&str>) -> StepRecord {
        let step = StepRecord::new(StepKind::Operation {
            operation: name.to_string(),
            accepts: Accepts::Either,
            settings: serde_json::json!({}),
        });
        match band {
            Some(band) => step.for_band(band),
            None => step,
        }
    }

    /// A picture of two inputs with steps of every kind a video shows.
    fn picture() -> (Document, Vec<Uuid>) {
        let mut document = Document::new("Processed");
        let mut ids = Vec::new();
        let mut add = |document: &mut Document, stage, record: StepRecord| {
            ids.push(record.id);
            let at = document.stage(stage).steps.len();
            document.insert_step(stage, at, record).unwrap();
        };
        add(
            &mut document,
            StageKind::Linear,
            step(op::BACKGROUND, Some("ha")),
        );
        add(
            &mut document,
            StageKind::Linear,
            step(op::BACKGROUND, Some("oiii")),
        );
        add(
            &mut document,
            StageKind::Linear,
            step(op::NOISE_REDUCTION, None),
        );
        add(
            &mut document,
            StageKind::Stretch,
            step(op::STRETCH, Some("ha")),
        );
        add(
            &mut document,
            StageKind::Stretch,
            step(op::STRETCH, Some("oiii")),
        );
        let mut layer = LayerRecord::new(
            "Ha",
            LayerSource::Band {
                band: "ha".to_string(),
            },
        );
        let own = step("Curves", None);
        ids.push(own.id);
        layer.steps.push(own);
        document.insert_layer(0, layer).unwrap();
        let on_top = step("Saturation", None);
        ids.push(on_top.id);
        document.add_picture_step(on_top);
        (document, ids)
    }

    #[test]
    fn steps_of_one_name_that_run_together_are_one_point() {
        let (document, ids) = picture();
        let points = document.step_points();
        let names: Vec<&str> = points.iter().map(|point| point.name.as_str()).collect();
        assert_eq!(
            names,
            [
                op::BACKGROUND,
                op::NOISE_REDUCTION,
                op::STRETCH,
                "Curves",
                "Saturation"
            ]
        );
        assert_eq!(points[0].steps, ids[..2]);
        assert_eq!(points[0].last(), ids[1]);
        assert_eq!(points[2].steps, ids[3..5]);
    }

    #[test]
    fn points_of_one_name_apart_say_what_each_is_on() {
        let (mut document, _) = picture();
        // A second noise reduction, after the stretch, on one input.
        let again = step(op::NOISE_REDUCTION, Some("oiii"));
        let at = document.stage(StageKind::Stretch).steps.len();
        document.insert_step(StageKind::Stretch, at, again).unwrap();
        let names: Vec<String> = document
            .step_points()
            .into_iter()
            .map(|point| point.name)
            .collect();
        // The one for every input has nothing to say it is on.
        assert_eq!(names[1], op::NOISE_REDUCTION);
        assert!(
            names[3].starts_with(&format!("{} · ", op::NOISE_REDUCTION)),
            "{names:?}"
        );
    }

    #[test]
    fn a_step_that_is_off_and_a_record_that_draws_nothing_are_no_points() {
        let (mut document, ids) = picture();
        document.set_step_enabled(ids[2], false);
        let kept = step(op::FOLLOW_CHANNELS, None);
        document.insert_step(StageKind::Linear, 0, kept).unwrap();
        // The adjustment layer's step is off while its layer is hidden.
        document.set_step_enabled(ids[6], false);
        let names: Vec<String> = document
            .step_points()
            .into_iter()
            .map(|point| point.name)
            .collect();
        assert_eq!(names, [op::BACKGROUND, op::STRETCH, "Curves"]);
    }

    #[test]
    fn the_picture_up_to_a_step_has_every_later_step_off() {
        let (document, ids) = picture();
        let on = |document: &Document| -> Vec<bool> {
            ids.iter()
                .map(|id| match document.layer_of_adjustment(*id) {
                    Some(layer) => document
                        .layers()
                        .iter()
                        .any(|other| other.id == layer && other.visible),
                    None => document.step(*id).unwrap().1.enabled,
                })
                .collect()
        };
        assert_eq!(on(&document.shown_up_to(ShownUpTo::Stacks)), [false; 7]);
        assert_eq!(
            on(&document.shown_up_to(ShownUpTo::Step(ids[3]))),
            [true, true, true, true, false, false, false]
        );
        // A layer's own step, then the adjustment above it.
        assert_eq!(
            on(&document.shown_up_to(ShownUpTo::Step(ids[5]))),
            [true, true, true, true, true, true, false]
        );
        assert_eq!(document.shown_up_to(ShownUpTo::Finished), document);
        // A step that is gone is the finished picture.
        assert_eq!(
            document.shown_up_to(ShownUpTo::Step(Uuid::from_u128(77))),
            document
        );
        // Nothing but steps changed: the layers are as they were.
        let earlier = document.shown_up_to(ShownUpTo::Stacks);
        assert_eq!(earlier.layers().len(), document.layers().len());
        assert!(earlier.layers()[0].visible);
    }

    /// [`picture`] with its two inputs' stacks, so its steps of one input
    /// are listed under that input.
    fn picture_of_two_stacks() -> (Document, Vec<Uuid>) {
        let (mut document, ids) = picture();
        for channel in ["ha", "oiii"] {
            document
                .insert_step(
                    StageKind::Sources,
                    usize::MAX,
                    step(op::CHANNEL_STACK, Some(channel)),
                )
                .unwrap();
        }
        (document, ids)
    }

    #[test]
    fn a_key_frame_follows_the_input_or_the_layer_its_step_edits() {
        let (document, ids) = picture_of_two_stacks();
        let points = document.step_points();
        // Each input's background and stretch is a point of its own, so
        // a key frame shows one input at a time.
        let names: Vec<&str> = points.iter().map(|point| point.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Background extraction · Ha",
                "Background extraction · OIII",
                op::NOISE_REDUCTION,
                "Stretch · Ha",
                "Stretch · OIII",
                "Curves",
                "Saturation",
            ]
        );
        let input = |channel: &str, step: Uuid| {
            Some(Place::Input {
                channel: channel.to_string(),
                after: Some(step),
            })
        };
        assert_eq!(points[0].place, input("ha", ids[0]));
        assert_eq!(points[1].place, input("oiii", ids[1]));
        // A step of every input shows the whole picture.
        assert_eq!(points[2].place, None);
        assert_eq!(points[4].place, input("oiii", ids[4]));
        // A layer's own edit shows that layer alone.
        let layer = document.layers()[0].id;
        assert_eq!(
            points[5].place,
            Some(Place::LayerEdit {
                layer,
                after: Some(ids[5]),
            })
        );
        // A step on the finished picture shows the whole picture.
        assert_eq!(points[6].place, None);

        // A planned key frame follows its step. One set to the whole
        // picture does not, and neither do the stacks or the finished
        // picture.
        let video = document.steps_video_now();
        assert_eq!(video.keys.len(), 9);
        assert_eq!(video.keys[1].view, KeyView::Edited);
        assert_eq!(document.step_key_place(&video.keys[1]), input("ha", ids[0]));
        let whole = StepKey {
            view: KeyView::Picture,
            ..video.keys[1].clone()
        };
        assert_eq!(document.step_key_place(&whole), None);
        assert_eq!(document.step_key_place(&video.keys[0]), None);
        assert_eq!(document.step_key_place(&video.keys[8]), None);
        assert!(document.step_key_can_follow(video.keys[1].shows));
        assert!(!document.step_key_can_follow(video.keys[3].shows));
        assert!(!document.step_key_can_follow(ShownUpTo::Stacks));
        // What a render needs of each key frame: equal for two key frames
        // of one picture, and the finished picture for a step that is
        // gone.
        let shown = video.keys_shown(&document);
        assert_eq!(shown.titles, video.shown_titles(&document));
        assert_eq!(shown.pictures[0], KeyPicture::Whole(ShownUpTo::Stacks));
        assert_eq!(
            shown.pictures[1],
            KeyPicture::Place(Place::Input {
                channel: "ha".to_string(),
                after: Some(ids[0]),
            })
        );
        assert_eq!(
            shown.pictures[3],
            KeyPicture::Whole(ShownUpTo::Step(ids[2]))
        );
        assert_eq!(shown.pictures[8], KeyPicture::Whole(ShownUpTo::Finished));
        let gone = StepsVideo {
            keys: vec![StepKey::of(ShownUpTo::Step(Uuid::from_u128(77)))],
            ..video.clone()
        };
        assert_eq!(
            gone.keys_shown(&document).pictures,
            [KeyPicture::Whole(ShownUpTo::Finished)]
        );
        // A key frame from a file written before the view was kept
        // follows its step.
        let mut written = serde_json::to_value(&video.keys[1]).unwrap();
        written.as_object_mut().unwrap().remove("view");
        let read: StepKey = serde_json::from_value(written).unwrap();
        assert_eq!(read.view, KeyView::Edited);
        for view in KeyView::ALL {
            assert_eq!(KeyView::from_key(view.key()), Some(view));
        }
    }

    #[test]
    fn a_video_is_planned_from_the_stacks_through_each_point_to_the_picture() {
        let (document, _) = picture();
        assert!(document.steps_video.is_none());
        let video = document.steps_video_now();
        assert_eq!(video.keys.len(), 7);
        assert_eq!(video.keys[0].shows, ShownUpTo::Stacks);
        assert_eq!(video.keys[6].shows, ShownUpTo::Finished);
        // The same video each time, so nothing prepared for it is stale.
        assert_eq!(video, StepsVideo::planned(&document));
        assert_eq!(video.title(&document, 0).as_deref(), Some(STACKS_NAME));
        assert_eq!(video.title(&document, 1).as_deref(), Some(op::BACKGROUND));
        assert_eq!(video.title(&document, 6), None);
        assert_eq!(video.key_name(&document, 6), "Finished picture");
        // The titles the video shows: each step's name, none on the
        // finished picture, a key frame's own title, and none while
        // titles are off.
        let shown = video.shown_titles(&document);
        assert_eq!(shown.len(), 7);
        assert_eq!(shown[0].as_deref(), Some(STACKS_NAME));
        assert_eq!(shown[6], None);
        let mut titled = video.clone();
        titled.keys[6].title = Some("Done".to_string());
        assert_eq!(titled.shown_titles(&document)[6].as_deref(), Some("Done"));
        titled.titles = false;
        assert!(titled.shown_titles(&document).iter().all(Option::is_none));
        // Two seconds on the stacks, a second to each of six key frames,
        // a second and a half on five of them and three on the last.
        assert_eq!(video.seconds(), 2.0 + 6.0 + 5.0 * 1.5 + 3.0);
        let times = video.key_times();
        assert_eq!(times[0], (0.0, 2.0));
        assert_eq!(times[1], (3.0, 4.5));
        assert_eq!(video.frame.size((3000, 2000)), (1920, 1280));
    }

    #[test]
    fn a_key_frame_is_added_changed_moved_and_removed() {
        let (mut document, ids) = picture();
        let first = document.steps_video_now().keys[1].id;
        let added = document.add_step_key(Some(first)).unwrap();
        let video = document.steps_video.clone().unwrap();
        assert_eq!(video.keys.len(), 8);
        assert_eq!(video.position(added), Some(2));
        // It shows what the one before it shows.
        assert_eq!(video.keys[2].shows, ShownUpTo::Step(ids[1]));
        assert!(document.change_step_key(added, |key| {
            key.zoom = 40.0;
            key.aim = Some([10.0, f32::NAN]);
            key.title = Some("  Look here  ".to_string());
        }));
        let key = document.steps_video.as_ref().unwrap().key(added).unwrap();
        assert_eq!(key.zoom, StepKey::ZOOMS[1]);
        assert_eq!(key.aim, None);
        assert_eq!(key.title.as_deref(), Some("Look here"));
        assert!(document.move_step_key(added, true));
        assert_eq!(
            document.steps_video.as_ref().unwrap().position(added),
            Some(1)
        );
        assert!(document.remove_step_key(added));
        assert_eq!(document.steps_video.as_ref().unwrap().keys.len(), 7);
        assert!(!document.remove_step_key(added));
    }

    #[test]
    fn a_key_frame_steps_through_what_it_can_show() {
        let (document, ids) = picture();
        assert_eq!(document.step_key_shows_next(ShownUpTo::Stacks, false), None);
        assert_eq!(
            document.step_key_shows_next(ShownUpTo::Stacks, true),
            Some(ShownUpTo::Step(ids[1]))
        );
        // From a step inside a point to the point after it.
        assert_eq!(
            document.step_key_shows_next(ShownUpTo::Step(ids[0]), true),
            Some(ShownUpTo::Step(ids[2]))
        );
        assert_eq!(
            document.step_key_shows_next(ShownUpTo::Step(ids[6]), true),
            Some(ShownUpTo::Finished)
        );
        assert_eq!(
            document.step_key_shows_next(ShownUpTo::Finished, true),
            None
        );
    }

    #[test]
    fn a_video_is_kept_in_the_document_s_file() {
        let (mut document, _) = picture();
        document.steps_video_or_start().change = StepChange::Wipe;
        let read = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(read.steps_video, document.steps_video);
        assert_eq!(StepChange::from_key("wipe"), Some(StepChange::Wipe));
        assert_eq!(StepChange::from_key("spin"), None);
    }
}
