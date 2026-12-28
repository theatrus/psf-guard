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
use super::step_settings::{SettingChange, SettingValue};
use super::video::VideoFrame;
use super::view::{plan, PlannedStretch, ViewPlan};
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
    /// grouped Star stretch follows its star group. Other grouped or
    /// global steps show the whole picture.
    #[default]
    Edited,
    /// The whole picture.
    Picture,
    /// The default combination or a measured comparison of a linear step.
    Compare,
}

impl KeyView {
    pub const ALL: [KeyView; 3] = [KeyView::Edited, KeyView::Picture, KeyView::Compare];

    /// The name PSF Studio shows.
    pub fn label(self) -> &'static str {
        match self {
            KeyView::Edited => "What the step edits",
            KeyView::Picture => "Whole picture",
            KeyView::Compare => "Show difference",
        }
    }

    /// The name a file or a command gives it.
    pub fn key(self) -> &'static str {
        match self {
            KeyView::Edited => "edited",
            KeyView::Picture => "picture",
            KeyView::Compare => "compare",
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
    /// Studio defaults at the stacks, or a comparison card for a prepared step.
    Comparison(ShownUpTo),
    /// The group that combines the stretched star inputs, in isolation.
    Stars { layer: Uuid, up_to: ShownUpTo },
    /// What a canvas pane shows at this place: one input in gray, or one
    /// layer alone.
    Place(Place),
    /// A picture with each input that no step has stretched
    /// yet drawn as it is, without the automatic stretch. A key frame of a
    /// stretch shows this first ([`KeysShown::befores`]), so the video
    /// goes from the input as it was to the input stretched. Under the
    /// automatic stretch the input would often look brighter before its
    /// stretch than after it.
    Unstretched(Box<KeyPicture>),
    /// One of the first two, of the document with only the first `made`
    /// changes to the settings of `steps` made
    /// ([`Document::with_setting_changes`]): the picture a key frame of
    /// one changed setting shows.
    SettingsMade {
        picture: Box<KeyPicture>,
        steps: Vec<Uuid>,
        made: u32,
    },
}

/// Whether a line of a key frame's settings has its starting value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingState {
    /// The setting has the value a new step starts with.
    AsStarted,
    /// The setting was changed, in the key frame's picture too.
    Changed,
    /// The key frame makes the change: the value moves from its start to
    /// its end as the video comes to the key frame.
    Changing,
    /// The setting is changed in the document, and a later key frame
    /// makes the change. Here it has its starting value.
    NotYet,
}

/// One line of the settings a video lists at a key frame.
#[derive(Clone, Debug, PartialEq)]
pub struct KeySetting {
    pub label: String,
    /// The value a new step starts with. The same as `to` for a setting
    /// that was not changed.
    pub from: SettingValue,
    /// The value the step has.
    pub to: SettingValue,
    pub state: SettingState,
}

impl KeySetting {
    /// The value the line shows when the video is a `share` of the way to
    /// the key frame, from 0 to 1.
    pub fn value_at(&self, share: f32) -> SettingValue {
        match self.state {
            SettingState::AsStarted | SettingState::Changed => self.to.clone(),
            SettingState::Changing => self.from.toward(&self.to, share),
            SettingState::NotYet => self.from.clone(),
        }
    }
}

/// How much a key frame's steps change its picture, measured on the
/// pictures a video is drawn from: the key frame's own, and the same view
/// before its steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyMeasure {
    /// How much the picture changes, as the mean over its pixels and
    /// over their red, green and blue: 0 for no change, and 1 for black
    /// to white everywhere.
    pub change: f32,
    /// The pixel of the document at the middle of the part of the
    /// picture that changes most, of the size a frame shows at the key
    /// frame's zoom. `None` for a key frame that shows the whole picture,
    /// and when no part changes much more than the middle.
    pub detail_at: Option<[f32; 2]>,
}

/// Which settings of a key frame's steps a video lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsShown {
    /// None.
    Off,
    /// The settings that differ from a new step's.
    #[default]
    Changed,
    /// Every setting the inspector lists, the changed ones first when
    /// there are more than fit.
    All,
}

impl SettingsShown {
    pub const ALL: [Self; 3] = [Self::Off, Self::Changed, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Changed => "Changed",
            Self::All => "All",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Changed => "changed",
            Self::All => "all",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shown| shown.key() == key)
    }
}

/// What a document gives each key frame of its steps video, in the key
/// frames' order: a render needs these and no more of the document.
#[derive(Clone, Debug, PartialEq)]
pub struct KeysShown {
    /// The title the video shows at each key frame: none while titles
    /// are off.
    pub titles: Vec<Option<String>>,
    /// The picture each key frame is drawn from.
    pub pictures: Vec<KeyPicture>,
    /// The picture each key frame shows first, for the seconds its
    /// [`StepKey::before`] gives: the same view as the picture was before
    /// the key frame's steps. `None` for a key frame that shows no
    /// before.
    ///
    /// The before of a key frame whose steps stretch every input the
    /// before would draw with the automatic stretch is
    /// [`KeyPicture::Unstretched`].
    pub befores: Vec<Option<KeyPicture>>,
    /// The title the video shows over each key frame's before picture.
    pub before_titles: Vec<Option<String>>,
    /// The settings the video lists at each key frame: those of the key
    /// frame's steps that [`StepsVideo::settings`] asks for, and at most
    /// [`StepsVideo::MOST_SETTINGS`]. None over a before picture.
    pub settings: Vec<Vec<KeySetting>>,
    /// The picture before each key frame's steps, in the key frame's
    /// view, whether or not the key frame shows it: its `befores` entry
    /// when it has one. What the steps change is measured against it
    /// ([`KeyMeasure`]). None for the stacks and the finished picture.
    pub compared: Vec<Option<KeyPicture>>,
}

impl KeysShown {
    /// Every picture the key frames are drawn from, each once: the
    /// pictures a scene has to hold to film them.
    pub fn all_pictures(&self) -> Vec<KeyPicture> {
        let mut all: Vec<KeyPicture> = Vec::new();
        for picture in self
            .pictures
            .iter()
            .chain(self.befores.iter().flatten())
            .chain(self.compared.iter().flatten())
        {
            if !all.contains(picture) {
                all.push(picture.clone());
            }
        }
        all
    }

    /// How much the video magnifies each of [`Self::all_pictures`] at the
    /// most, in the same order: the largest zoom of the key frames of
    /// `keys` that show it, and 1 at least. `keys` are the key frames
    /// these were made for. A picture is rendered large enough to show
    /// its detail at this zoom.
    pub fn zooms(&self, keys: &[StepKey]) -> Vec<f32> {
        self.all_pictures()
            .iter()
            .map(|picture| {
                let shown = |at: usize| {
                    self.pictures.get(at) == Some(picture)
                        || self.befores.get(at).and_then(Option::as_ref) == Some(picture)
                        || self.compared.get(at).and_then(Option::as_ref) == Some(picture)
                };
                keys.iter()
                    .enumerate()
                    .filter(|(at, _)| shown(*at))
                    .map(|(_, key)| key.zoom)
                    .fold(1.0_f32, f32::max)
            })
            .collect()
    }
}

/// How a picture's steps are grouped into the points a key frame can
/// show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepDetail {
    /// Each step is a point. Steps of one name that run one after
    /// another on the same thing are one point.
    #[default]
    Steps,
    /// The steps of one edit are a point: an input's steps before its
    /// stretch, its stretch, its steps after the stretch, a layer's own
    /// edits, and steps on the whole picture that run one after another.
    Edits,
    /// Every step of one input is a point, and so is every edit of one
    /// layer.
    Parts,
}

impl StepDetail {
    pub const ALL: [StepDetail; 3] = [StepDetail::Steps, StepDetail::Edits, StepDetail::Parts];

    /// The name PSF Studio shows.
    pub fn label(self) -> &'static str {
        match self {
            StepDetail::Steps => "Each step",
            StepDetail::Edits => "Edits",
            StepDetail::Parts => "Inputs and layers",
        }
    }

    /// The name a file or a command gives it.
    pub fn key(self) -> &'static str {
        match self {
            StepDetail::Steps => "steps",
            StepDetail::Edits => "edits",
            StepDetail::Parts => "parts",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|detail| detail.key() == key)
    }

    /// The grouping a video of `document` is planned with: each step
    /// while the video then has few enough key frames to watch, and the
    /// finest grouping that has otherwise.
    pub fn fitting(document: &Document) -> Self {
        Self::ALL
            .into_iter()
            .find(|detail| document.step_edits(*detail).len() <= StepsVideo::PLANNED_POINTS)
            .unwrap_or(StepDetail::Parts)
    }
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
    /// Show the layer mask in its own frame, before the effect.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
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
    /// Seconds the video first shows the picture as it was before the key
    /// frame's steps, from the same place and in the same view. The
    /// picture then changes to the one with the steps over
    /// [`StepKey::CHANGE`] seconds. 0 shows no before: the picture changes
    /// on the way here. Only a key frame of a step has a before.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub before: f32,
    /// What the video says here, when titles are on. `None` is the name
    /// of what the key frame shows ([`StepsVideo::title`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// How many of the changes to the settings of the key frame's steps
    /// its picture has ([`Document::setting_changes`]): the others have
    /// the value a new step starts with. The key frame with 0 shows the
    /// steps as they were added, and the one with 2 makes the second
    /// change as the video comes to it. `None` is every change, as is a
    /// number at their count or above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_made: Option<u32>,
}

impl StepKey {
    pub const ZOOMS: [f32; 2] = [1.0, 8.0];
    pub const TRAVELS: [f32; 2] = [0.2, 30.0];
    pub const LONGEST_HOLD: f32 = 30.0;
    /// Seconds the picture takes to change from the one before a key
    /// frame's steps to the one with them.
    pub const CHANGE: f32 = 1.0;
    /// Seconds a planned key frame shows the picture before its steps.
    pub const PLANNED_BEFORE: f32 = 1.0;
    /// How much a planned key frame magnifies when its steps change fine
    /// detail only ([`FINE_DETAIL`]): at a zoom of 1 the picture before
    /// such a step and the picture after it look the same.
    pub const PLANNED_DETAIL_ZOOM: f32 = 4.0;
    /// Seconds a planned key frame takes to come from a key frame that
    /// magnifies differently, so the view has time to move.
    pub const PLANNED_ZOOM_TRAVEL: f32 = 1.5;
    /// Seconds a planned key frame stays when the picture does not show
    /// what its steps change ([`HIDDEN_BY_THE_AUTOMATIC_STRETCH`]): long
    /// enough to read its title.
    pub const PLANNED_SHORT_HOLD: f32 = 0.8;
    /// Seconds a planned key frame of one changed setting stays, when
    /// another change follows it.
    pub const PLANNED_SETTING_HOLD: f32 = 1.0;
    /// A [`KeyMeasure::change`] below this is a step that changes little:
    /// a thousandth of white on average, a quarter of one level of an
    /// 8-bit picture.
    pub const LITTLE_CHANGE: f32 = 0.001;

    /// A [`KeyMeasure::change`] below this is no change a person sees:
    /// a twentieth of [`Self::LITTLE_CHANGE`].
    pub const NO_CHANGE: f32 = 0.00005;

    /// The key frame as it is planned once what its steps change is
    /// measured.
    ///
    /// A key frame whose steps change little is planned short, without
    /// the picture before them. A magnified key frame is planned to show
    /// detail, which a small change to the whole picture can still be:
    /// it is shortened only when nothing changes, and otherwise centers
    /// the part that changes most.
    pub fn fitted(mut self, measure: KeyMeasure) -> Self {
        let magnified = self.zoom > 1.0;
        let little = match magnified {
            true => Self::NO_CHANGE,
            false => Self::LITTLE_CHANGE,
        };
        if measure.change < little {
            self.before = 0.0;
            self.hold = self.hold.min(Self::PLANNED_SHORT_HOLD);
        } else if magnified {
            self.aim = measure.detail_at.or(self.aim);
        }
        self
    }

    /// A key frame of the whole picture.
    pub fn of(shows: ShownUpTo) -> Self {
        Self {
            id: Uuid::new_v4(),
            shows,
            view: KeyView::default(),
            mask: false,
            aim: None,
            zoom: 1.0,
            travel: 1.0,
            hold: 1.5,
            before: 0.0,
            title: None,
            settings_made: None,
        }
    }

    /// Seconds the key frame shows the picture before its steps: its
    /// [`Self::before`] for a key frame of a step, and none for the
    /// stacks and the finished picture.
    pub fn before_seconds(&self) -> f32 {
        if self.mask || self.view == KeyView::Compare {
            return 0.0;
        }
        match self.shows {
            ShownUpTo::Step(_) => self.before.max(0.0),
            ShownUpTo::Stacks | ShownUpTo::Finished => 0.0,
        }
    }

    /// Seconds from when the video reaches the key frame until it shows
    /// the picture with the key frame's steps: the before, and the
    /// change from it.
    pub fn until_shown(&self) -> f32 {
        match self.before_seconds() {
            before if before > 0.0 => before + Self::CHANGE,
            _ => 0.0,
        }
    }

    /// The key frame with every value inside its limits.
    pub fn within_limits(mut self) -> Self {
        let number = |value: f32, otherwise: f32| if value.is_finite() { value } else { otherwise };
        if self.view == KeyView::Compare {
            self.zoom = 1.;
            self.aim = None;
            self.before = 0.;
            self.settings_made = None;
        }
        self.zoom = number(self.zoom, 1.0).clamp(Self::ZOOMS[0], Self::ZOOMS[1]);
        self.travel = number(self.travel, 1.0).clamp(Self::TRAVELS[0], Self::TRAVELS[1]);
        self.hold = number(self.hold, 0.0).clamp(0.0, Self::LONGEST_HOLD);
        self.before = number(self.before, 0.0).clamp(0.0, Self::LONGEST_HOLD);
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
    /// How the picture's steps are grouped into the points the key
    /// frames show.
    #[serde(default)]
    pub detail: StepDetail,
    /// Which settings of a key frame's steps the video lists beside the
    /// title.
    #[serde(default)]
    pub settings: SettingsShown,
    /// Whether planning gives each changed setting a key frame of its
    /// own, after one of the step as it was added.
    #[serde(default = "yes")]
    pub each_setting: bool,
}

fn yes() -> bool {
    true
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// When a step runs, as far as an edit gathers steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// A step of the inputs before they are stretched.
    Linear,
    /// A stretch of an input.
    Stretch,
    /// A step of the inputs after their stretch.
    Stretched,
    /// A layer's own edit, or an adjustment layer.
    Layers,
    /// A step on the finished picture.
    Finish,
}

/// What a step edits, as far as a key frame follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Edited {
    /// A group of inputs, every input, an adjustment of the layers
    /// beneath it, or the finished picture.
    Picture,
    /// Keep the selection and its effect separate from adjacent edits.
    MaskedAdjustment(Uuid),
    /// A group of stars can be viewed independently from the nebula.
    Stars(Uuid),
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
    phase: Phase,
}

/// A point in a picture's processing that a key frame can show: one step,
/// or several that a [`StepDetail`] groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepPoint {
    /// The steps the point adds to the point before it, in the order
    /// they run.
    pub steps: Vec<Uuid>,
    /// The point's name: its steps' name and, when another point has
    /// steps of that name, what these apply to. A point of steps with
    /// several names lists them after what they apply to.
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

    /// The first of the point's steps: the picture before the point is
    /// the picture before this step.
    pub fn first(&self) -> Uuid {
        *self.steps.first().expect("a point has a step")
    }
}

/// The steps that change fine detail and leave the picture as a whole as
/// it was. A planned key frame of such steps magnifies.
const FINE_DETAIL: [&str; 3] = [op::DECONVOLUTION, op::SHARPENING, op::NOISE_REDUCTION];

/// The steps that scale an input as a whole. The automatic stretch draws
/// each input from its own background and spread, so an input that no
/// step has stretched yet looks the same with such a step and without it.
/// What the step changed shows once the inputs are stretched.
const HIDDEN_BY_THE_AUTOMATIC_STRETCH: [&str; 2] = [op::COLOR_CALIBRATION, op::LINEAR_FIT];

/// The steps that stretch an input, or the layer that shows it.
const STRETCHES: [&str; 3] = [op::STRETCH, op::STAR_STRETCH, op::OUTPUT_STRETCH];

/// What a title says after a key frame's own while the video shows the
/// picture before the key frame's steps.
pub const BEFORE_WORD: &str = "before";

/// The name of the picture before any step.
pub const STACKS_NAME: &str = "Stacked";

impl StepsVideo {
    /// The frame rates a video may have, as a fly-through's.
    pub const RATES: [u32; 4] = super::video::ParallaxVideo::RATES;
    /// How many key frames a video may have.
    pub const MOST_KEYS: usize = 120;
    /// The most points a planned video shows one step at a time. A
    /// picture with more is planned with its steps grouped.
    pub const PLANNED_POINTS: usize = 14;
    /// The most settings a video lists at one key frame.
    pub const MOST_SETTINGS: usize = 6;

    /// The video a picture starts with: the stacks, then each point of
    /// `document`'s processing with its name as its title, then the
    /// finished picture without one. The same each time it is made for
    /// the same steps.
    ///
    /// The steps are grouped as [`StepDetail::fitting`] gives, so a
    /// picture of many steps has a video short enough to watch.
    pub fn planned(document: &Document) -> Self {
        Self::planned_with(document, StepDetail::fitting(document))
    }

    /// [`Self::planned_as`] with a key frame for each changed setting.
    pub fn planned_with(document: &Document, detail: StepDetail) -> Self {
        Self::planned_as(document, detail, true)
    }

    /// [`Self::planned`] with the steps grouped as `detail` says.
    ///
    /// A mask gets a key frame before its effect when space permits.
    /// With `each_setting`, a point whose steps have changed settings the
    /// picture can be drawn without ([`Document::setting_changes`]) gets
    /// one key frame of its steps as they were added, and one more for
    /// each change, in the inspector's order.
    ///
    /// A key frame shows the picture before its steps first, unless the
    /// key frame before it already shows that picture at the same zoom:
    /// the video then goes from the one to the other as it is.
    ///
    /// A key frame is planned for what its steps change:
    ///
    /// - Steps that change fine detail only ([`FINE_DETAIL`]) are shown
    ///   magnified [`StepKey::PLANNED_DETAIL_ZOOM`] times, at the middle of
    ///   the picture.
    /// - Steps the picture does not show yet
    ///   ([`HIDDEN_BY_THE_AUTOMATIC_STRETCH`], before the inputs are
    ///   stretched) get no before and a short stay.
    pub fn planned_as(document: &Document, detail: StepDetail, each_setting: bool) -> Self {
        let mut keys = vec![StepKey {
            id: Uuid::from_u128(1),
            hold: 2.0,
            ..StepKey::of(ShownUpTo::Stacks)
        }];
        let points = document.step_edits(detail);
        let run = document.steps_in_run_order();
        // Whether every step of a point is one `fits` accepts.
        let only = |point: &StepPoint, fits: &dyn Fn(&RunStep) -> bool| {
            point
                .steps
                .iter()
                .all(|id| run.iter().any(|step| step.id == *id && fits(step)))
        };
        let fine_detail = |step: &RunStep| FINE_DETAIL.contains(&step.name.as_str());
        let hidden = |step: &RunStep| {
            step.phase == Phase::Linear
                && HIDDEN_BY_THE_AUTOMATIC_STRETCH.contains(&step.name.as_str())
        };
        for (at, point) in points.iter().enumerate() {
            let mut key = StepKey {
                // The same id each time, from the step's.
                id: Uuid::from_u128(point.last().as_u128() ^ 0x5eed),
                before: StepKey::PLANNED_BEFORE,
                ..StepKey::of(ShownUpTo::Step(point.last()))
            };
            if only(point, &fine_detail) {
                key.zoom = StepKey::PLANNED_DETAIL_ZOOM;
            } else if only(point, &hidden) {
                key.before = 0.0;
                key.hold = StepKey::PLANNED_SHORT_HOLD;
            }
            let changes = match each_setting {
                true => document.setting_changes(&point.steps).len(),
                false => 0,
            };
            // Each later point and the finished picture keep a key frame:
            // a point whose changes do not fit beside them has one.
            let after = points.len() - at;
            // Leave room for the effect and every remaining point.
            if keys.len() + 1 + after < Self::MOST_KEYS
                && document.step_key_mask(key.shows).is_some()
            {
                keys.push(StepKey {
                    id: Uuid::from_u128(point.last().as_u128() ^ 0x5eed_0001),
                    mask: true,
                    before: 0.0,
                    ..key.clone()
                });
            }
            let changes = match keys.len() + 1 + changes + after <= Self::MOST_KEYS {
                true => changes,
                false => 0,
            };
            if changes == 0 {
                keys.push(key);
                continue;
            }
            // The steps as they were added, then each change.
            keys.push(StepKey {
                settings_made: Some(0),
                ..key.clone()
            });
            for made in 1..=changes {
                keys.push(StepKey {
                    // The same id each time, from the step's and the
                    // change's place.
                    id: Uuid::from_u128(key.id.as_u128() ^ ((made as u128) << 96)),
                    settings_made: Some(made as u32),
                    before: 0.0,
                    travel: 1.0,
                    hold: match made == changes {
                        true => key.hold,
                        false => StepKey::PLANNED_SETTING_HOLD,
                    },
                    ..key.clone()
                });
            }
        }
        keys.push(StepKey {
            id: Uuid::from_u128(2),
            hold: 3.0,
            ..StepKey::of(ShownUpTo::Finished)
        });
        keys.truncate(Self::MOST_KEYS);
        // A before the key frame before it already shows, at the same
        // zoom, is left out. A key frame that magnifies differently shows
        // its before, so the two pictures are compared from one place.
        // The view has more time to move there.
        let befores = keys_befores(document, &points, &keys);
        let mut shown = (KeyPicture::Whole(ShownUpTo::Stacks), 1.0);
        for (key, before) in keys.iter_mut().zip(befores).skip(1) {
            let (picture, zoom) = &shown;
            if key.zoom != *zoom {
                key.travel = StepKey::PLANNED_ZOOM_TRAVEL;
            } else if before.as_ref() == Some(picture)
                // Keep a hold for the new step's starting sliders even
                // when the previous picture already has the right pixels.
                && !(key.settings_made.is_none()
                    && key_settings(document, &points, key, SettingsShown::Changed)
                        .iter()
                        .any(|line| line.from != line.to && line.from.place().is_some()))
            {
                key.before = 0.0;
            }
            shown = (key_picture(document, &points, key), key.zoom);
        }
        Self {
            keys,
            frame: VideoFrame::Picture,
            fps: 30,
            change: StepChange::Fade,
            titles: true,
            watermark: None,
            detail,
            settings: SettingsShown::default(),
            each_setting,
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
    /// from the start. A key frame that shows a before is reached when
    /// the before shows.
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
                now += f64::from(key.until_shown()) + f64::from(key.hold);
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
        if let Some(key) = self.keys.get(at)
            && key.mask
            && let Some(id) = document.step_key_mask(key.shows)
        {
            return document
                .layers()
                .iter()
                .find(|layer| layer.id == id)
                .map_or_else(String::new, |layer| format!("Mask · {}", layer.name));
        }
        match self.keys.get(at).map(|key| key.shows) {
            Some(ShownUpTo::Stacks) => STACKS_NAME.to_string(),
            Some(ShownUpTo::Step(step)) => document
                .step_edits(self.detail)
                .into_iter()
                .find(|point| point.steps.contains(&step))
                .map_or_else(String::new, |point| {
                    // A key frame of one changed setting is named for it.
                    let made = self.keys[at].settings_made.unwrap_or(0) as usize;
                    let change = made
                        .checked_sub(1)
                        .and_then(|at| document.setting_changes(&point.steps).into_iter().nth(at));
                    match change {
                        Some(change) => format!("{} · {}", point.name, change.label),
                        None => point.name,
                    }
                }),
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
        let points = document.step_edits(self.detail);
        let titles = self.shown_titles(document);
        KeysShown {
            pictures: self
                .keys
                .iter()
                .map(|key| key_picture(document, &points, key))
                .collect(),
            befores: keys_befores(document, &points, &self.keys),
            compared: keys_compared(document, &points, &self.keys),
            settings: self
                .keys
                .iter()
                .map(|key| key_settings(document, &points, key, self.settings))
                .collect(),
            before_titles: titles
                .iter()
                .map(|title| {
                    title
                        .as_ref()
                        .map(|title| format!("{title} · {BEFORE_WORD}"))
                })
                .collect(),
            titles,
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

/// The point of `points` the key frame shows, when it shows a step the
/// document has.
fn key_point<'a>(points: &'a [StepPoint], key: &StepKey) -> Option<&'a StepPoint> {
    let ShownUpTo::Step(step) = key.shows else {
        return None;
    };
    points.iter().find(|point| point.steps.contains(&step))
}

/// `picture` of `document` with only the first `made` changes to the
/// settings of `point`'s steps made. `picture` itself when that is every
/// change.
fn with_settings_made(
    document: &Document,
    point: &StepPoint,
    picture: KeyPicture,
    made: u32,
) -> KeyPicture {
    match (made as usize) < document.setting_changes(&point.steps).len() {
        true => KeyPicture::SettingsMade {
            picture: Box::new(picture),
            steps: point.steps.clone(),
            made,
        },
        false => picture,
    }
}

/// The picture `key` is drawn from, in `document`, whose points are
/// `points`.
fn key_picture(document: &Document, points: &[StepPoint], key: &StepKey) -> KeyPicture {
    let picture = key_view(document, points, key);
    if key.mask {
        return picture;
    }
    match (key.settings_made, key_point(points, key)) {
        (Some(made), Some(point)) => with_settings_made(document, point, picture, made),
        _ => picture,
    }
}

/// The settings a video lists at `key`: those of the key frame's steps
/// that `shown` asks for, each with whether the key frame's picture has
/// its change.
///
/// Steps of one operation are listed once, as one step's settings: for
/// each setting, a step that has it changed when there is one. Steps of
/// several operations list their changed settings only, each named after
/// its step.
fn key_settings(
    document: &Document,
    points: &[StepPoint],
    key: &StepKey,
    shown: SettingsShown,
) -> Vec<KeySetting> {
    if key.view == KeyView::Compare {
        return Vec::new();
    }
    if key.mask && shown != SettingsShown::Off {
        let Some(id) = document.step_key_mask(key.shows) else {
            return Vec::new();
        };
        let Some(super::MaskRecord::Range { low, high, feather }) = document
            .layers()
            .iter()
            .find(|layer| layer.id == id)
            .and_then(|layer| layer.mask.as_ref())
        else {
            return Vec::new();
        };
        let controls = super::range_mask_controls();
        return [("low", low), ("high", high), ("feather", feather)]
            .into_iter()
            .map(|(label, value)| {
                let value =
                    SettingValue::Word(if label == "high" && *value >= super::RANGE_BRIGHTEST {
                        "the brightest".into()
                    } else {
                        format!("{value:.3}")
                    });
                KeySetting {
                    label: super::control_label(&controls, label),
                    from: value.clone(),
                    to: value,
                    state: SettingState::Changed,
                }
            })
            .collect();
    }
    let Some(point) = key_point(points, key).filter(|_| shown != SettingsShown::Off) else {
        return Vec::new();
    };
    let of_steps: Vec<_> = point
        .steps
        .iter()
        .map(|id| document.step_settings(*id))
        .collect();
    let first = of_steps.iter().flatten().next();
    let one_operation = of_steps
        .iter()
        .flatten()
        .all(|setting| Some(&setting.operation) == first.map(|first| &first.operation));
    let listed: Vec<_> = match one_operation {
        true => of_steps
            .first()
            .into_iter()
            .flatten()
            .map(|setting| {
                of_steps
                    .iter()
                    .flatten()
                    .find(|other| other.path == setting.path && other.changed)
                    .unwrap_or(setting)
                    .clone()
            })
            .collect(),
        false => of_steps
            .iter()
            .flatten()
            .filter(|setting| setting.changed)
            .map(|setting| {
                let mut named = setting.clone();
                named.label = format!("{} · {}", setting.operation, setting.label);
                named
            })
            .collect(),
    };
    let changes: Vec<SettingChange> = document.setting_changes(&point.steps);
    let made = key
        .settings_made
        .map(|made| (made as usize).min(changes.len()));
    let mut lines: Vec<KeySetting> = listed
        .into_iter()
        .map(|setting| {
            let change = changes.iter().position(|change| {
                change.operation == setting.operation
                    && change.path == setting.path
                    && change.steps.contains(&setting.step)
            });
            let state = match (change, made) {
                (Some(at), Some(made)) if at + 1 == made => SettingState::Changing,
                (Some(at), Some(made)) if at >= made => SettingState::NotYet,
                (Some(_), _) => SettingState::Changed,
                (None, _) if setting.changed => SettingState::Changed,
                (None, _) => SettingState::AsStarted,
            };
            KeySetting {
                label: setting.label,
                from: setting.started.unwrap_or_else(|| setting.value.clone()),
                to: setting.value,
                state,
            }
        })
        .filter(|line| shown == SettingsShown::All || line.state != SettingState::AsStarted)
        .collect();
    // More than fit: the settings that have their starting value go
    // first, from the last, and then the changed ones the key frame does
    // not change.
    for leaves in [
        SettingState::AsStarted,
        SettingState::NotYet,
        SettingState::Changed,
    ] {
        while lines.len() > StepsVideo::MOST_SETTINGS {
            let Some(at) = lines.iter().rposition(|line| line.state == leaves) else {
                break;
            };
            lines.remove(at);
        }
    }
    lines.truncate(StepsVideo::MOST_SETTINGS);
    lines
}

/// The view `key` shows of a document whose points are `points`: the
/// picture it is drawn from when every change to its steps' settings is
/// made.
fn key_view(document: &Document, points: &[StepPoint], key: &StepKey) -> KeyPicture {
    if key.view == KeyView::Compare && document.can_compare(key.shows) {
        return KeyPicture::Comparison(key.shows);
    }
    let ShownUpTo::Step(step) = key.shows else {
        return KeyPicture::Whole(key.shows);
    };
    let Some(point) = points.iter().find(|point| point.steps.contains(&step)) else {
        return KeyPicture::Whole(ShownUpTo::Finished);
    };
    if key.mask
        && let Some(layer) = document.step_key_mask(key.shows)
    {
        return KeyPicture::Place(Place::LayerMask(layer));
    }
    if key.view == KeyView::Edited
        && let Some(layer) = document.star_group(step)
    {
        return KeyPicture::Stars {
            layer,
            up_to: key.shows,
        };
    }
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

/// The picture `key` shows first, when it shows a before: the view
/// [`key_picture`] gives, of `document` before the first step of the key
/// frame's point. `None` for a key frame that shows no before, and for
/// one whose step is gone.
fn key_before(document: &Document, points: &[StepPoint], key: &StepKey) -> Option<KeyPicture> {
    let ShownUpTo::Step(step) = key.shows else {
        return None;
    };
    if key.before_seconds() <= 0.0 {
        return None;
    }
    let point = points.iter().find(|point| point.steps.contains(&step))?;
    // A key frame of one changed setting shows its steps without that
    // change first.
    if let Some(made) = key.settings_made.filter(|made| *made > 0) {
        let changes = document.setting_changes(&point.steps).len() as u32;
        if changes > 0 {
            let earlier = made.min(changes) - 1;
            return Some(with_settings_made(
                document,
                point,
                key_view(document, points, key),
                earlier,
            ));
        }
    }
    if key.view == KeyView::Edited
        && let Some(layer) = document.star_group(step)
    {
        let run = document.steps_in_run_order();
        let at = run.iter().position(|row| row.id == step)?;
        let up_to = at
            .checked_sub(1)
            .map_or(ShownUpTo::Stacks, |i| ShownUpTo::Step(run[i].id));
        return Some(KeyPicture::Unstretched(Box::new(KeyPicture::Stars {
            layer,
            up_to,
        })));
    }
    let first = point.first();
    let on = |id: &Uuid| document.step(*id).is_some_and(|(_, step)| step.enabled);
    Some(match (&point.place, key.view) {
        (Some(Place::Input { channel, .. }), KeyView::Edited) => KeyPicture::Place(Place::Input {
            channel: channel.clone(),
            // The last step that is on of those the input has before
            // the point.
            after: input_steps(document, channel)
                .iter()
                .map(|step| step.id)
                .take_while(|id| *id != first)
                .filter(on)
                .last(),
        }),
        (Some(Place::LayerEdit { layer, .. }), KeyView::Edited) => {
            KeyPicture::Place(Place::LayerEdit {
                layer: *layer,
                after: document
                    .layers()
                    .iter()
                    .find(|record| record.id == *layer)?
                    .steps
                    .iter()
                    .take_while(|step| step.id != first)
                    .filter(|step| step.enabled)
                    .map(|step| step.id)
                    .last(),
            })
        }
        _ => {
            let run = document.steps_in_run_order();
            let at = run.iter().position(|step| step.id == first)?;
            KeyPicture::Whole(match at.checked_sub(1) {
                Some(earlier) => ShownUpTo::Step(run[earlier].id),
                None => ShownUpTo::Stacks,
            })
        }
    })
}

/// The inputs `planned` draws with the view stretch, each once: those no
/// step of the view has stretched.
fn drawn_with_the_view_stretch(planned: &ViewPlan) -> Vec<String> {
    let mut inputs: Vec<String> = Vec::new();
    for channel in &planned.channels {
        if channel.stretch == PlannedStretch::Preview && !inputs.contains(&channel.channel) {
            inputs.push(channel.channel.clone());
        }
    }
    inputs
}

/// The picture before the steps of each of `keys`, whether or not the key
/// frame shows it: what [`keys_befores`] gives when every key frame of a
/// step shows a before.
fn keys_compared(
    document: &Document,
    points: &[StepPoint],
    keys: &[StepKey],
) -> Vec<Option<KeyPicture>> {
    let showing: Vec<StepKey> = keys
        .iter()
        .map(|key| StepKey {
            before: key.before.max(StepKey::PLANNED_BEFORE),
            ..key.clone()
        })
        .collect();
    keys_befores(document, points, &showing)
}

/// The picture each of `keys` shows first: [`key_before`], as
/// [`KeyPicture::Unstretched`] when the key frame's steps stretch every
/// input that picture would draw with the automatic stretch.
///
/// A before that would draw some inputs with the automatic stretch which
/// the key frame's steps leave unstretched stays as it is: a picture is
/// drawn with one view stretch, and those inputs would change with the
/// key frame though no step of its changes them.
fn keys_befores(
    document: &Document,
    points: &[StepPoint],
    keys: &[StepKey],
) -> Vec<Option<KeyPicture>> {
    let befores: Vec<Option<KeyPicture>> = keys
        .iter()
        .map(|key| key_before(document, points, key))
        .collect();
    let run = document.steps_in_run_order();
    // Whether the key frame's point has a step that stretches.
    let stretches = |key: &StepKey| {
        let ShownUpTo::Step(shown) = key.shows else {
            return false;
        };
        points
            .iter()
            .find(|point| point.steps.contains(&shown))
            .is_some_and(|point| {
                point.steps.iter().any(|id| {
                    run.iter()
                        .any(|step| step.id == *id && STRETCHES.contains(&step.name.as_str()))
                })
            })
    };
    // The key frames whose before may be shown unstretched, each with
    // that before and its own picture.
    let pairs: Vec<(usize, &KeyPicture, KeyPicture)> = keys
        .iter()
        .zip(&befores)
        .enumerate()
        .filter(|(_, (key, _))| stretches(key))
        .filter_map(|(at, (key, before))| {
            Some((at, before.as_ref()?, key_view(document, points, key)))
        })
        .collect();
    if pairs.is_empty() {
        return befores;
    }
    // The whole pictures among them are looked at in one pass over the
    // document's steps.
    let mut wholes: Vec<ShownUpTo> = Vec::new();
    // A picture with some settings as they started draws the same inputs
    // stretched as the picture with every change.
    let of_every_change = |picture: &KeyPicture| -> KeyPicture {
        match picture {
            KeyPicture::SettingsMade { picture, .. } => picture.as_ref().clone(),
            picture => picture.clone(),
        }
    };
    for (_, before, picture) in &pairs {
        for picture in [of_every_change(before), of_every_change(picture)] {
            if let KeyPicture::Whole(shows) = &picture
                && !wholes.contains(shows)
            {
                wholes.push(*shows);
            }
        }
    }
    let of_wholes = match wholes.is_empty() {
        true => Vec::new(),
        false => document.drawn_with_the_view_stretch_up_to(&wholes),
    };
    let inputs = |picture: &KeyPicture| -> Vec<String> {
        match &of_every_change(picture) {
            KeyPicture::Whole(shows) => wholes
                .iter()
                .position(|other| other == shows)
                .and_then(|at| of_wholes.get(at).cloned())
                .unwrap_or_default(),
            KeyPicture::Place(place) => drawn_with_the_view_stretch(&plan(document, &place.view())),
            KeyPicture::Stars { .. }
            | KeyPicture::Comparison(_)
            | KeyPicture::Unstretched(_)
            | KeyPicture::SettingsMade { .. } => Vec::new(),
        }
    };
    let unstretched: Vec<usize> = pairs
        .iter()
        .filter(|(_, before, picture)| {
            let (first, then) = (inputs(before), inputs(picture));
            !first.is_empty() && first.iter().all(|input| !then.contains(input))
        })
        .map(|(at, _, _)| *at)
        .collect();
    befores
        .into_iter()
        .enumerate()
        .map(|(at, before)| match before {
            Some(before) if unstretched.contains(&at) => {
                Some(KeyPicture::Unstretched(Box::new(before)))
            }
            before => before,
        })
        .collect()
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
        let mut take = |step: &StepRecord, on: Option<String>, edited: Edited, phase: Phase| {
            if shown_in_a_video(step) {
                steps.push(RunStep {
                    id: step.id,
                    name: step.kind.name().to_string(),
                    on,
                    edited,
                    phase,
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
                    match input {
                        Some(input) => Edited::Input(input.to_string()),
                        None if step.kind.name() == op::STAR_STRETCH => self
                            .star_group(step.id)
                            .map_or(Edited::Picture, Edited::Stars),
                        None => Edited::Picture,
                    },
                    match stage {
                        StageKind::Linear => Phase::Linear,
                        _ if STRETCHES.contains(&step.kind.name()) => Phase::Stretch,
                        _ => Phase::Stretched,
                    },
                );
            }
        }
        for layer in self.layers() {
            for step in &layer.steps {
                take(
                    step,
                    Some(layer.name.clone()),
                    Edited::Layer(layer.id),
                    Phase::Layers,
                );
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
                    layer.mask.as_ref().map(|_| layer.name.clone()),
                    if layer.mask.is_some() {
                        Edited::MaskedAdjustment(layer.id)
                    } else {
                        Edited::Picture
                    },
                    Phase::Layers,
                );
            }
        }
        for step in &self.stage(StageKind::Finish).steps {
            take(step, None, Edited::Picture, Phase::Finish);
        }
        steps
    }

    /// The points of the picture's processing a steps video can show, in
    /// the order they run: each step that is on. Steps of one name that
    /// run one after another are one point, unless they are steps of
    /// different inputs or layers, which a key frame shows one at a time.
    pub fn step_points(&self) -> Vec<StepPoint> {
        self.step_edits(StepDetail::Steps)
    }

    /// The points of the picture's processing a key frame of the
    /// picture's steps video can show: its steps grouped as that video
    /// groups them.
    pub fn video_points(&self) -> Vec<StepPoint> {
        self.step_edits(self.steps_detail())
    }

    /// How the picture's steps video groups the steps: as the video it
    /// keeps says, or as one planned from its steps would.
    pub fn steps_detail(&self) -> StepDetail {
        match &self.steps_video {
            Some(video) => video.detail,
            None => StepDetail::fitting(self),
        }
    }

    /// The points of the picture's processing, with the steps that are
    /// on grouped as `detail` says, in the order their last steps run.
    ///
    /// - [`StepDetail::Steps`]: steps of one name that run one after
    ///   another are one point, unless they are steps of different inputs
    ///   or layers, which a key frame shows one at a time.
    /// - [`StepDetail::Edits`]: the steps of one input before its
    ///   stretch are one point, its stretch another and its steps after
    ///   the stretch a third. A layer's own edits are one point. Steps on
    ///   several inputs or on the whole picture are one point while they
    ///   run one after another at the same time of the processing: before
    ///   the stretch, the stretches, after them, the layers, and the
    ///   finished picture.
    /// - [`StepDetail::Parts`]: every step of one input is one point, and
    ///   steps on several inputs or on the whole picture are one point
    ///   while they run one after another.
    ///
    /// A point of one input or one layer gathers that input's or layer's
    /// steps even when steps of something else run between them: a key
    /// frame shows the input or the layer alone. A point of the whole
    /// picture holds only steps that run one after another, so the
    /// picture before it and the picture with it differ by its steps and
    /// no others.
    pub fn step_edits(&self, detail: StepDetail) -> Vec<StepPoint> {
        struct Point {
            steps: Vec<Uuid>,
            names: Vec<String>,
            ons: Vec<String>,
            edited: Edited,
            phase: Phase,
        }
        // The time of the processing a point of the whole picture is in
        // when every step of an input is one point.
        let coarse = |phase: Phase| match phase {
            Phase::Linear | Phase::Stretch | Phase::Stretched => Phase::Linear,
            other => other,
        };
        let mut points: Vec<Point> = Vec::new();
        // The point the step before belongs to.
        let mut last: Option<usize> = None;
        for step in self.steps_in_run_order() {
            let alone = step.edited != Edited::Picture;
            let joins = |point: &Point| {
                point.edited == step.edited
                    && match detail {
                        StepDetail::Steps => point.names[0] == step.name,
                        StepDetail::Edits => point.phase == step.phase,
                        StepDetail::Parts if alone => true,
                        StepDetail::Parts => coarse(point.phase) == coarse(step.phase),
                    }
            };
            // A point of one input or layer is found wherever it is; any
            // other only as the point of the step before.
            let found = if alone && detail != StepDetail::Steps {
                points.iter().position(&joins)
            } else {
                last.filter(|at| joins(&points[*at]))
            };
            let at = match found {
                Some(at) => {
                    let point = &mut points[at];
                    point.steps.push(step.id);
                    if !point.names.contains(&step.name) {
                        point.names.push(step.name);
                    }
                    if let Some(on) = step.on
                        && !point.ons.contains(&on)
                    {
                        point.ons.push(on);
                    }
                    at
                }
                None => {
                    points.push(Point {
                        steps: vec![step.id],
                        names: vec![step.name],
                        ons: step.on.into_iter().collect(),
                        edited: step.edited,
                        phase: step.phase,
                    });
                    points.len() - 1
                }
            };
            last = Some(at);
        }
        // In the order the points' last steps run.
        let order: Vec<Uuid> = self
            .steps_in_run_order()
            .into_iter()
            .map(|step| step.id)
            .collect();
        let place = |id: &Uuid| order.iter().position(|other| other == id);
        points.sort_by_key(|point| point.steps.last().and_then(place));
        let named = |point: &Point| match point.names.as_slice() {
            [name] => name.clone(),
            names => {
                let listed = match names {
                    [first, second, rest @ ..] if rest.len() > 1 => {
                        format!("{first}, {second} and {} more", rest.len())
                    }
                    names => names.join(", "),
                };
                match point.ons.as_slice() {
                    [] => listed,
                    ons => format!("{} · {listed}", ons.join(", ")),
                }
            }
        };
        let names: Vec<String> = points.iter().map(named).collect();
        let repeated = |name: &String| names.iter().filter(|other| *other == name).count() > 1;
        points
            .iter()
            .zip(&names)
            .map(|(point, name)| {
                let last = *point.steps.last().expect("a point has a step");
                StepPoint {
                    steps: point.steps.clone(),
                    name: if point.names.len() == 1 && repeated(name) && !point.ons.is_empty() {
                        format!("{name} · {}", point.ons.join(", "))
                    } else {
                        name.clone()
                    },
                    place: match &point.edited {
                        Edited::Picture | Edited::MaskedAdjustment(_) | Edited::Stars(_) => None,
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

    /// Comparisons use the first RGB set or a stored background correction.
    pub fn can_compare(&self, shows: ShownUpTo) -> bool {
        match shows {
            ShownUpTo::Stacks => true,
            ShownUpTo::Finished => false,
            ShownUpTo::Step(id) => self.step(id).is_some_and(|(_, step)| {
                step.enabled
                    && match step.kind.name() {
                        op::BACKGROUND => true,
                        op::COLOR_CALIBRATION => ["red", "green", "blue"]
                            .iter()
                            .all(|c| self.channels().iter().any(|n| n == c)),
                        _ => false,
                    }
            }),
        }
    }

    /// What the canvas shows while a person edits the step a key frame
    /// shows, when the key frame follows that and the step is one
    /// input's or one layer's. `None` is the whole picture, up to what
    /// the key frame shows.
    pub fn step_key_place(&self, key: &StepKey) -> Option<Place> {
        match key_view(self, &self.video_points(), key) {
            KeyPicture::Stars { layer, .. } => Some(Place::Layer { layer, alone: true }),
            KeyPicture::Place(place) => Some(place),
            _ => None,
        }
    }

    /// Find the group by its actual inputs, independent of its name.
    fn star_group(&self, id: Uuid) -> Option<Uuid> {
        let (_, step) = self.step(id)?;
        if step.kind.name() != op::STAR_STRETCH {
            return None;
        }
        let band = step.band.as_deref()?;
        self.layers()
            .iter()
            .find(|layer| {
                layer.source == super::LayerSource::Group
                    && self.inputs_shown_together(layer.id).as_deref() == Some(band)
            })
            .map(|layer| layer.id)
    }

    /// The mask a key frame can show. Brightness ranges on adjustments
    /// follow the picture beneath them. Other range masks depend on the
    /// source pixels of the layer and cannot use that view.
    pub fn step_key_mask(&self, shows: ShownUpTo) -> Option<Uuid> {
        let ShownUpTo::Step(id) = shows else {
            return None;
        };
        let (at, owner) = self.layers().iter().enumerate().find(|(_, layer)| {
            layer
                .source
                .adjustment_step()
                .is_some_and(|step| step.id == id)
                || layer.steps.iter().any(|step| step.id == id)
        })?;
        let mask = super::LayerMask::of(self, owner.id)?;
        if mask.own.range
            && (!owner.source.is_adjustment() || self.view_beneath_layer(at).is_none())
        {
            return None;
        }
        Some(owner.id)
    }

    /// Whether a key frame that shows `shows` has something of its own to
    /// follow: one input, one layer or a group of stars. The view of any
    /// other key frame is the whole picture whatever it is set to.
    pub fn step_key_can_follow(&self, shows: ShownUpTo) -> bool {
        let ShownUpTo::Step(step) = shows else {
            return false;
        };
        self.video_points().iter().any(|point| {
            point.steps.contains(&step)
                && (point.place.is_some() || self.star_group(step).is_some())
        })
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

    /// For each of `shows`, the inputs the whole picture up to it draws
    /// with the view stretch: those no step up to there has stretched.
    ///
    /// The document is copied once, and its steps are turned off from the
    /// last one back, as [`Self::shown_up_to`] turns them off.
    fn drawn_with_the_view_stretch_up_to(&self, shows: &[ShownUpTo]) -> Vec<Vec<String>> {
        let steps = self.steps_in_run_order();
        // How many of the steps each picture keeps on.
        let kept: Vec<usize> = shows
            .iter()
            .map(|shows| match shows {
                ShownUpTo::Finished => steps.len(),
                ShownUpTo::Stacks => 0,
                ShownUpTo::Step(last) => steps
                    .iter()
                    .position(|step| step.id == *last)
                    .map_or(steps.len(), |at| at + 1),
            })
            .collect();
        let mut inputs = vec![Vec::new(); shows.len()];
        let mut earlier = self.clone();
        let whole = Place::Final.view();
        for count in (0..=steps.len()).rev() {
            if let Some(step) = steps.get(count) {
                earlier.set_step_enabled(step.id, false);
            }
            if kept.contains(&count) {
                let drawn = drawn_with_the_view_stretch(&plan(&earlier, &whole));
                for (at, _) in kept.iter().enumerate().filter(|(_, kept)| **kept == count) {
                    inputs[at] = drawn.clone();
                }
            }
        }
        inputs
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

    /// [`Self::steps_video_now`] with each key frame that is still as
    /// planned fitted to what its steps change ([`StepKey::fitted`]).
    /// `measure` gives that for a key frame's picture before its steps,
    /// its own picture and its zoom, when both pictures are drawn.
    ///
    /// A key frame a person changed is left as it is, and so is one this
    /// fitted before the video was kept.
    pub fn steps_video_fitted(
        &self,
        measure: &dyn Fn(&KeyPicture, &KeyPicture, f32) -> Option<KeyMeasure>,
    ) -> StepsVideo {
        let mut video = self.steps_video_now();
        let planned = match &self.steps_video {
            Some(kept) => StepsVideo::planned_as(self, kept.detail, kept.each_setting).keys,
            None => video.keys.clone(),
        };
        let points = self.step_edits(video.detail);
        let compared = keys_compared(self, &points, &video.keys);
        for (key, before) in video.keys.iter_mut().zip(compared) {
            let Some(before) = before.filter(|_| planned.contains(key)) else {
                continue;
            };
            let own = key_picture(self, &points, key);
            if let Some(measure) = measure(&before, &own, key.zoom) {
                *key = key.clone().fitted(measure);
            }
        }
        video
    }

    /// What `measure` gives each key frame of `video`, as
    /// [`Self::steps_video_fitted`] asks it. `None` for a key frame with
    /// no picture before its steps.
    pub fn step_key_measures(
        &self,
        video: &StepsVideo,
        measure: &dyn Fn(&KeyPicture, &KeyPicture, f32) -> Option<KeyMeasure>,
    ) -> Vec<Option<KeyMeasure>> {
        let points = self.step_edits(video.detail);
        let compared = keys_compared(self, &points, &video.keys);
        video
            .keys
            .iter()
            .zip(compared)
            .map(|(key, before)| measure(&before?, &key_picture(self, &points, key), key.zoom))
            .collect()
    }

    /// The picture's steps video, started from its steps when it has
    /// none.
    pub fn steps_video_or_start(&mut self) -> &mut StepsVideo {
        if self.steps_video.is_none() {
            self.steps_video = Some(StepsVideo::planned(self));
        }
        self.steps_video.as_mut().expect("the video was just made")
    }

    /// Plans the steps video's key frames again with the steps grouped as
    /// `detail` says, and with or without a key frame for each changed
    /// setting. The frame, the pace, how the picture changes, the titles'
    /// setting, which settings are listed and the watermark stay; each
    /// key frame's own place, times and title go, since the key frames
    /// are other ones.
    pub fn plan_steps_video(&mut self, detail: StepDetail, each_setting: bool) {
        let kept = self.steps_video_now();
        self.steps_video = Some(StepsVideo {
            frame: kept.frame,
            fps: kept.fps,
            change: kept.change,
            titles: kept.titles,
            watermark: kept.watermark,
            settings: kept.settings,
            ..StepsVideo::planned_as(self, detail, each_setting)
        });
    }

    /// The changes to the settings of the steps the key frame `key`
    /// shows, in the order key frames make them. None for a key frame of
    /// the stacks or the finished picture.
    pub fn step_key_setting_changes(&self, key: &StepKey) -> Vec<SettingChange> {
        key_point(&self.video_points(), key)
            .filter(|_| !key.mask)
            .map(|point| self.setting_changes(&point.steps))
            .unwrap_or_default()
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
        // The changes made are those of the steps the key frame showed.
        if changed.shows != key.shows && changed.settings_made == key.settings_made {
            changed.settings_made = None;
        }
        *key = changed.within_limits();
        true
    }

    /// What the key frame `id` can show next after what it shows, or
    /// before it: the stacks, each point in order, then the finished
    /// picture. `None` at either end.
    pub fn step_key_shows_next(&self, shows: ShownUpTo, later: bool) -> Option<ShownUpTo> {
        let mut all = vec![ShownUpTo::Stacks];
        let points = self.video_points();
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

    #[test]
    fn comparison_is_a_saved_view_with_its_own_before_and_after() {
        let (doc, ids) = picture();
        for shows in [ShownUpTo::Stacks, ShownUpTo::Step(ids[0])] {
            let mut key = StepKey::of(shows);
            key.view = KeyView::Compare;
            key.before = 3.;
            key.zoom = 4.;
            let mut video = doc.steps_video_now();
            video.keys = vec![key.within_limits()];
            let saved: StepsVideo =
                serde_json::from_str(&serde_json::to_string(&video).unwrap()).unwrap();
            let shown = saved.keys_shown(&doc);
            assert_eq!(shown.pictures, [KeyPicture::Comparison(shows)]);
            assert_eq!(shown.befores, [None]);
            assert_eq!(saved.keys[0].zoom, 1.);
            assert!(shown.settings[0].is_empty());
        }
        assert!(!doc.can_compare(ShownUpTo::Finished));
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
    fn a_mask_has_its_own_frame_before_the_adjustment_and_global_edit() {
        let (mut document, _) = picture();
        let mut masked = step("Saturation", None);
        masked.mask = Some(crate::studio::MaskRecord::Range {
            low: 0.,
            high: 0.035,
            feather: 0.085,
        });
        let mut key = StepKey::of(ShownUpTo::Step(masked.id));
        let layer = document.add_picture_step(masked);
        document.add_picture_step(step("Saturation", None));
        let points = document.step_points();
        assert_eq!(points.last().unwrap().steps.len(), 1);
        assert_eq!(document.step_key_mask(key.shows), Some(layer));
        key.before = 1.5;
        assert!(serde_json::to_value(&key).unwrap().get("mask").is_none());
        key.mask = true;
        assert_eq!(
            key_picture(&document, &points, &key),
            KeyPicture::Place(Place::LayerMask(layer))
        );
        assert_eq!(key_before(&document, &points, &key), None);
        assert!(key_settings(&document, &points, &key, SettingsShown::Off).is_empty());
        let settings = key_settings(&document, &points, &key, SettingsShown::Changed);
        assert_eq!(settings[1].label, "To");
        assert_eq!(settings[1].to.text(), "0.035");
        let planned = StepsVideo::planned_as(&document, StepDetail::Steps, false);
        let at = planned.keys.iter().position(|k| k.mask).unwrap();
        assert_eq!(planned.keys[at].shows, key.shows);
        assert_eq!(planned.keys[at + 1].shows, key.shows);
        assert!(!planned.keys[at + 1].mask);
        assert!(planned.keys[at + 1].before_seconds() > 0.);
        key.mask = false;
        assert_eq!(
            key_picture(&document, &points, &key),
            KeyPicture::Whole(key.shows)
        );
        assert!(key_before(&document, &points, &key).is_some());
    }

    #[test]
    fn a_star_stretch_follows_the_same_group_before_and_after() {
        let mut document = Document::new("Stars");
        let group = LayerRecord::new("Renamed", LayerSource::Group);
        let id = group.id;
        document.insert_layer(0, group).unwrap();
        for band in ["red@stars", "green@stars", "blue@stars"] {
            document
                .insert_step(
                    StageKind::Sources,
                    usize::MAX,
                    step(op::CHANNEL_STACK, Some(band)),
                )
                .unwrap();
            let mut member = LayerRecord::new(band, LayerSource::Band { band: band.into() });
            member.group = Some(id);
            document.insert_layer(0, member).unwrap();
        }
        let stretch = step(op::STAR_STRETCH, Some("rgb@stars"));
        let mut key = StepKey::of(ShownUpTo::Step(stretch.id));
        key.before = 1.;
        document
            .insert_step(StageKind::Stretch, 0, stretch)
            .unwrap();
        let points = document.step_points();
        assert!(document.step_key_can_follow(key.shows));
        assert_eq!(
            key_picture(&document, &points, &key),
            KeyPicture::Stars {
                layer: id,
                up_to: key.shows
            }
        );
        assert_eq!(
            key_before(&document, &points, &key),
            Some(KeyPicture::Unstretched(Box::new(KeyPicture::Stars {
                layer: id,
                up_to: ShownUpTo::Stacks
            })))
        );
        key.view = KeyView::Picture;
        assert_eq!(
            key_picture(&document, &points, &key),
            KeyPicture::Whole(key.shows)
        );
        document.ungroup(id);
        key.view = KeyView::Edited;
        assert_eq!(
            key_picture(&document, &points, &key),
            KeyPicture::Whole(key.shows)
        );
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
        // The noise reduction changes fine detail only, so its key frame
        // magnifies, and the video takes longer to come to it and to
        // leave it.
        assert_eq!(
            video.title(&document, 2).as_deref(),
            Some(op::NOISE_REDUCTION)
        );
        let zooms: Vec<f32> = video.keys.iter().map(|key| key.zoom).collect();
        let magnified = StepKey::PLANNED_DETAIL_ZOOM;
        assert_eq!(zooms, [1.0, 1.0, magnified, 1.0, 1.0, 1.0, 1.0]);
        let travels: Vec<f32> = video.keys[1..].iter().map(|key| key.travel).collect();
        let moving = StepKey::PLANNED_ZOOM_TRAVEL;
        assert_eq!(travels, [1.0, moving, moving, 1.0, 1.0, 1.0]);
        // Two seconds on the stacks, the travels, a second and a half on
        // five key frames and three on the last. Four key frames show the
        // picture before them first: the magnified one, from where it
        // magnifies; the stretch, with the input unstretched; and the
        // layer's own edit and the step after it, since the view changes
        // there.
        let befores = 4.0 * (StepKey::PLANNED_BEFORE + StepKey::CHANGE);
        let travel: f32 = travels.iter().sum();
        assert_eq!(video.seconds(), 2.0 + travel + 5.0 * 1.5 + 3.0 + befores);
        let times = video.key_times();
        assert_eq!(times[0], (0.0, 2.0));
        assert_eq!(times[1], (3.0, 4.5));
        assert_eq!(video.frame.size((3000, 2000)), (1920, 1280));
    }

    /// A picture of two inputs that are the document's own, each with two
    /// steps before its stretch, its stretch and a step after it, with a
    /// step for every input between them, and two steps on the picture.
    fn long_picture() -> (Document, Vec<Uuid>) {
        let mut document = Document::new("Long");
        for channel in ["ha", "oiii"] {
            document
                .insert_step(
                    StageKind::Sources,
                    usize::MAX,
                    step(op::CHANNEL_STACK, Some(channel)),
                )
                .unwrap();
        }
        let mut ids = Vec::new();
        let mut add = |document: &mut Document, stage, record: StepRecord| {
            ids.push(record.id);
            let at = document.stage(stage).steps.len();
            document.insert_step(stage, at, record).unwrap();
        };
        let linear = StageKind::Linear;
        add(&mut document, linear, step(op::BACKGROUND, Some("ha")));
        add(&mut document, linear, step(op::BACKGROUND, Some("oiii")));
        add(&mut document, linear, step(op::DECONVOLUTION, Some("ha")));
        add(&mut document, linear, step(op::DECONVOLUTION, Some("oiii")));
        add(&mut document, linear, step(op::NOISE_REDUCTION, None));
        let stretch = StageKind::Stretch;
        add(&mut document, stretch, step(op::STRETCH, Some("ha")));
        add(&mut document, stretch, step(op::STRETCH, Some("oiii")));
        add(&mut document, stretch, step("Curves", Some("ha")));
        add(&mut document, stretch, step("Curves", Some("oiii")));
        for name in ["Saturation", "Curves"] {
            let on_top = step(name, None);
            ids.push(on_top.id);
            document.add_picture_step(on_top);
        }
        (document, ids)
    }

    #[test]
    fn steps_are_grouped_into_edits_and_into_whole_inputs() {
        let (document, ids) = long_picture();
        let named = |detail| -> Vec<(String, Vec<Uuid>)> {
            document
                .step_edits(detail)
                .into_iter()
                .map(|point| (point.name, point.steps))
                .collect()
        };
        // Each step: nine of the inputs, one for every input and two on
        // the picture, since steps of different inputs are apart.
        let steps = named(StepDetail::Steps);
        assert_eq!(steps.len(), 11);
        // Edits: each input before its stretch, the step for every input,
        // each input's stretch and what follows it, and the picture's.
        let edits = named(StepDetail::Edits);
        let names: Vec<&str> = edits.iter().map(|(name, _)| name.as_str()).collect();
        let before = format!("{}, {}", op::BACKGROUND, op::DECONVOLUTION);
        assert_eq!(
            names,
            [
                format!("Ha · {before}").as_str(),
                format!("OIII · {before}").as_str(),
                op::NOISE_REDUCTION,
                &format!("{} · Ha", op::STRETCH),
                &format!("{} · OIII", op::STRETCH),
                "Curves · Ha",
                "Curves · OIII",
                "Saturation, Curves",
            ]
        );
        // An input's edit holds its steps though the other's run between.
        assert_eq!(edits[0].1, [ids[0], ids[2]]);
        assert_eq!(edits[1].1, [ids[1], ids[3]]);
        assert_eq!(edits[7].1, ids[9..]);
        // Whole inputs: each input once, at its last step.
        let parts = named(StepDetail::Parts);
        let names: Vec<&str> = parts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert_eq!(names[0], op::NOISE_REDUCTION);
        assert!(names[1].starts_with("Ha · "), "{names:?}");
        assert!(names[1].ends_with("and 2 more"), "{names:?}");
        assert_eq!(parts[1].1, [ids[0], ids[2], ids[5], ids[7]]);
        assert_eq!(parts[2].1, [ids[1], ids[3], ids[6], ids[8]]);
        // A coarser grouping never has more points.
        assert!(edits.len() <= steps.len() && parts.len() <= edits.len());
        // Every step is in one point, whatever the grouping.
        for detail in StepDetail::ALL {
            let mut all: Vec<Uuid> = named(detail)
                .into_iter()
                .flat_map(|(_, steps)| steps)
                .collect();
            all.sort();
            let mut every = ids.clone();
            every.sort();
            assert_eq!(all, every, "{detail:?}");
        }
    }

    #[test]
    fn a_picture_of_many_steps_is_planned_with_its_steps_grouped() {
        let (mut document, _) = long_picture();
        // Eleven points fit a video of each step.
        assert_eq!(StepDetail::fitting(&document), StepDetail::Steps);
        assert_eq!(document.steps_video_now().detail, StepDetail::Steps);
        // Four more points do not: the video shows edits.
        for name in [
            "Sharpening",
            "Green reduction",
            "Star stretch",
            "Linear fit",
        ] {
            document.add_picture_step(step(name, None));
        }
        assert_eq!(document.step_points().len(), 15);
        assert_eq!(StepDetail::fitting(&document), StepDetail::Edits);
        let video = document.steps_video_now();
        assert_eq!(video.detail, StepDetail::Edits);
        assert_eq!(video.keys.len(), 8 + 2);
        // A person's choice replaces the key frames and keeps the rest.
        document.steps_video_or_start().fps = 60;
        document.steps_video_or_start().watermark = Some("Mine".to_string());
        document.plan_steps_video(StepDetail::Parts, true);
        let video = document.steps_video_now();
        assert_eq!(video.detail, StepDetail::Parts);
        assert_eq!(video.keys.len(), 4 + 2);
        assert_eq!((video.fps, video.watermark.as_deref()), (60, Some("Mine")));
        // A key frame's name and what it can show next follow the
        // grouping.
        assert!(video.shown_name(&document, 2).starts_with("Ha · "));
        assert_eq!(
            document.step_key_shows_next(video.keys[2].shows, true),
            Some(video.keys[3].shows)
        );
        let text = serde_json::to_string(&document.steps_video).unwrap();
        assert!(text.contains("\"detail\":\"parts\""), "{text}");
    }

    #[test]
    fn a_key_frame_shows_the_picture_before_its_steps_first() {
        let (document, ids) = long_picture();
        let video = StepsVideo::planned_with(&document, StepDetail::Edits);
        let shown = video.keys_shown(&document);
        // The first input's edit: the input as it was stacked, then with
        // its steps before the stretch.
        assert_eq!(video.keys[1].before, StepKey::PLANNED_BEFORE);
        assert_eq!(
            shown.befores[1],
            Some(KeyPicture::Place(Place::Input {
                channel: "ha".to_string(),
                after: None,
            }))
        );
        assert_eq!(
            shown.pictures[1],
            KeyPicture::Place(Place::Input {
                channel: "ha".to_string(),
                after: Some(ids[2]),
            })
        );
        // Its stretch: the input after the step for every input, which
        // runs on it before the stretch. Nothing has stretched the input
        // there, and the key frame's step does, so the input is drawn
        // without the automatic stretch.
        let unstretched = |after: Uuid| {
            Some(KeyPicture::Unstretched(Box::new(KeyPicture::Place(
                Place::Input {
                    channel: "ha".to_string(),
                    after: Some(after),
                },
            ))))
        };
        assert_eq!(shown.befores[4], unstretched(ids[4]));
        // The steps after its stretch: the input stretched, as the
        // document stretches it.
        assert_eq!(
            shown.befores[6],
            Some(KeyPicture::Place(Place::Input {
                channel: "ha".to_string(),
                after: Some(ids[5]),
            }))
        );
        // The picture's steps: the picture before them. The key frame
        // before shows an input, so the video shows the picture first.
        assert_eq!(
            shown.befores[8],
            Some(KeyPicture::Whole(ShownUpTo::Step(ids[8])))
        );
        // A step that is off is not the one an input is shown after.
        let mut without = document.clone();
        without.set_step_enabled(ids[4], false);
        let video = StepsVideo::planned_with(&without, StepDetail::Edits);
        let stretch = video
            .keys
            .iter()
            .position(|key| key.shows == ShownUpTo::Step(ids[5]))
            .unwrap();
        assert_eq!(
            video.keys_shown(&without).befores[stretch],
            unstretched(ids[2])
        );
        // A key frame the one before already shows the picture before is
        // planned without a before: the video goes from one to the other.
        let (plain, plain_ids) = picture();
        let video = StepsVideo::planned(&plain);
        assert_eq!(video.keys[1].before, 0.0);
        let shown = video.keys_shown(&plain);
        assert!(shown.befores[..2].iter().all(Option::is_none));
        // A key frame that magnifies shows its before from where it
        // magnifies, though the key frame before it shows that picture.
        assert_eq!(video.keys[2].before, StepKey::PLANNED_BEFORE);
        assert_eq!(
            shown.befores[2],
            Some(KeyPicture::Whole(ShownUpTo::Step(plain_ids[1])))
        );
        // A stretch of every input the picture shows: the whole picture
        // with its inputs unstretched.
        assert_eq!(video.keys[3].before, StepKey::PLANNED_BEFORE);
        assert_eq!(
            shown.befores[3],
            Some(KeyPicture::Unstretched(Box::new(KeyPicture::Whole(
                ShownUpTo::Step(plain_ids[2])
            ))))
        );
        // A layer's own edit shows the layer before it, and the step
        // after it the whole picture again.
        assert!(matches!(
            shown.befores[4],
            Some(KeyPicture::Place(Place::LayerEdit { after: None, .. }))
        ));
        assert!(matches!(shown.befores[5], Some(KeyPicture::Whole(_))));
        // The before and the change from it are part of the key frame's
        // time, and the title says which the video shows.
        let mut video = video;
        video.keys[2].before = 2.0;
        let times = video.key_times();
        assert_eq!(times[2].0, times[1].1 + f64::from(video.keys[2].travel));
        assert_eq!(
            times[2].1,
            times[2].0 + 2.0 + f64::from(StepKey::CHANGE) + 1.5
        );
        let shown = video.keys_shown(&plain);
        assert_eq!(
            shown.befores[2],
            Some(KeyPicture::Whole(ShownUpTo::Step(video_step(&video, 1))))
        );
        assert_eq!(
            shown.before_titles[2].as_deref(),
            Some(format!("{} · before", op::NOISE_REDUCTION).as_str())
        );
        // Every picture the key frames need, each once: the seven they
        // show, the layer before its edit, the picture before the step
        // after it, and the picture with its inputs unstretched.
        let pictures = shown.all_pictures();
        assert_eq!(pictures.len(), 10);
        // Each is magnified as much as the key frame that magnifies it
        // most: the noise reduction's picture and the picture before it,
        // which the key frame of the background extraction shows too.
        let zooms = shown.zooms(&video.keys);
        let magnified: Vec<&KeyPicture> = pictures
            .iter()
            .zip(&zooms)
            .filter(|(_, zoom)| **zoom > 1.0)
            .map(|(picture, _)| picture)
            .collect();
        assert_eq!(
            magnified,
            [
                &KeyPicture::Whole(ShownUpTo::Step(plain_ids[1])),
                &KeyPicture::Whole(ShownUpTo::Step(plain_ids[2])),
            ]
        );
        assert!(zooms.iter().all(|zoom| *zoom >= 1.0));
        // The stacks and the finished picture have no before.
        video.keys[0].before = 2.0;
        assert_eq!(video.keys[0].before_seconds(), 0.0);
        assert_eq!(video.keys_shown(&plain).befores[0], None);
    }

    #[test]
    fn a_before_stays_as_it_is_when_the_steps_leave_an_input_unstretched() {
        // Two inputs, each shown by a layer, and a stretch of one of
        // them alone that the document does not list under that input.
        let mut document = Document::new("Two");
        for channel in ["ha", "oiii"] {
            document
                .insert_layer(
                    0,
                    LayerRecord::new(
                        channel,
                        LayerSource::Band {
                            band: channel.to_string(),
                        },
                    ),
                )
                .unwrap();
        }
        let first = step(op::STRETCH, Some("ha"));
        let second = step(op::STRETCH, Some("oiii"));
        let (first_id, second_id) = (first.id, second.id);
        document.insert_step(StageKind::Stretch, 0, first).unwrap();
        // A step between them, so the two stretches are two points.
        document
            .insert_step(StageKind::Stretch, 1, step("Curves", None))
            .unwrap();
        document.insert_step(StageKind::Stretch, 2, second).unwrap();
        let mut video = StepsVideo::planned(&document);
        let at = |id: Uuid| {
            video
                .keys
                .iter()
                .position(|key| key.shows == ShownUpTo::Step(id))
                .unwrap()
        };
        let (first_at, second_at) = (at(first_id), at(second_id));
        // The first stretch is planned without a before, since the key
        // frame before it shows the stacks. A person asks for one here.
        video.keys[first_at].before = 1.0;
        let shown = video.keys_shown(&document);
        // The first stretch leaves the other input unstretched. One
        // picture has one view stretch, so the before keeps the automatic
        // one: without it the other input would change with the key
        // frame, though no step of the key frame changes it.
        assert_eq!(
            shown.befores[first_at],
            Some(KeyPicture::Whole(ShownUpTo::Stacks))
        );
        // The second stretches the last input that was not.
        assert!(video.keys[second_at].before > 0.0);
        assert!(matches!(
            shown.befores[second_at],
            Some(KeyPicture::Unstretched(_))
        ));
    }

    #[test]
    fn a_step_the_automatic_stretch_hides_is_planned_short() {
        let mut document = Document::new("Calibrated");
        let add = |document: &mut Document, stage, record: StepRecord| {
            let id = record.id;
            let at = document.stage(stage).steps.len();
            document.insert_step(stage, at, record).unwrap();
            id
        };
        add(&mut document, StageKind::Linear, step(op::BACKGROUND, None));
        let calibration = add(
            &mut document,
            StageKind::Linear,
            step(op::COLOR_CALIBRATION, None),
        );
        add(&mut document, StageKind::Stretch, step(op::STRETCH, None));
        // A linear fit after the stretch shows, so its key frame is as
        // any other.
        let fit = add(
            &mut document,
            StageKind::Stretch,
            step(op::LINEAR_FIT, None),
        );
        let video = StepsVideo::planned(&document);
        let key = |id: Uuid| {
            video
                .keys
                .iter()
                .find(|key| key.shows == ShownUpTo::Step(id))
                .unwrap()
        };
        assert_eq!(key(calibration).hold, StepKey::PLANNED_SHORT_HOLD);
        assert_eq!(key(calibration).before, 0.0);
        assert_eq!(key(fit).hold, 1.5);
        // A magnified key frame of sharpening, and one of sharpening with
        // another step, which is not.
        let mut sharpened = document.clone();
        let sharpening = add(
            &mut sharpened,
            StageKind::Linear,
            step(op::SHARPENING, None),
        );
        let video = StepsVideo::planned_with(&sharpened, StepDetail::Steps);
        let zoom = |video: &StepsVideo, id: Uuid| {
            video
                .keys
                .iter()
                .find(|key| key.shows == ShownUpTo::Step(id))
                .map(|key| key.zoom)
        };
        assert_eq!(zoom(&video, sharpening), Some(StepKey::PLANNED_DETAIL_ZOOM));
        let grouped = StepsVideo::planned_with(&sharpened, StepDetail::Parts);
        assert!(grouped.keys.iter().all(|key| key.zoom == 1.0));
    }

    /// The step the key frame at `at` shows.
    fn video_step(video: &StepsVideo, at: usize) -> Uuid {
        match video.keys[at].shows {
            ShownUpTo::Step(step) => step,
            other => panic!("{other:?} is no step"),
        }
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

    /// A picture of one stretch with two of its settings changed, and the
    /// stretch's id.
    fn picture_of_a_changed_stretch() -> (Document, Uuid) {
        use crate::studio::controls::{set_control, shown_controls};
        let mut document = Document::new("Stretched");
        let mut settings =
            serde_json::json!({ "model": crate::studio::new_stretch("layered-hdr") });
        let stretch = StepRecord::new(StepKind::Operation {
            operation: op::STRETCH.to_string(),
            accepts: Accepts::Either,
            settings: settings.clone(),
        });
        let id = stretch.id;
        document
            .insert_step(StageKind::Stretch, 0, stretch)
            .unwrap();
        let context = document.control_context(id);
        for (label, value) in [("Sky floor", 0.06), ("Black point", 0.8)] {
            let control = shown_controls(op::STRETCH, &settings, &context)
                .into_iter()
                .find(|control| control.label == label)
                .unwrap();
            settings = set_control(
                op::STRETCH,
                &settings,
                &control.path,
                &value.into(),
                &context,
            )
            .unwrap();
        }
        assert!(document.set_step_settings(id, settings));
        (document, id)
    }

    #[test]
    fn a_key_frame_is_fitted_to_what_its_steps_change() {
        let measured = |change: f32| KeyMeasure {
            change,
            detail_at: Some([40.0, 30.0]),
        };
        let key = StepKey {
            before: StepKey::PLANNED_BEFORE,
            hold: 1.5,
            ..StepKey::of(ShownUpTo::Step(Uuid::from_u128(7)))
        };
        // Steps that change the picture keep their key frame, which
        // shows the whole picture and so has no part to center.
        assert_eq!(key.clone().fitted(measured(0.05)), key);
        // Steps that change little have a short key frame with no
        // picture before them.
        let short = key.clone().fitted(measured(StepKey::LITTLE_CHANGE / 2.0));
        assert_eq!(short.before, 0.0);
        assert_eq!(short.hold, StepKey::PLANNED_SHORT_HOLD);
        assert_eq!(short.aim, None);
        // A key frame already shorter is not made longer.
        let shorter = StepKey {
            hold: 0.5,
            ..key.clone()
        };
        assert_eq!(shorter.fitted(measured(0.0)).hold, 0.5);

        // A magnified key frame centers the part that changes most, and
        // keeps its time though the whole picture changes little.
        let near = StepKey {
            zoom: 4.0,
            ..key.clone()
        };
        let aimed = near.clone().fitted(measured(StepKey::LITTLE_CHANGE / 2.0));
        assert_eq!(aimed.aim, Some([40.0, 30.0]));
        assert_eq!((aimed.before, aimed.hold), (near.before, near.hold));
        // With no part that changes most, it looks where it did.
        let placed = StepKey {
            aim: Some([1.0, 2.0]),
            ..near.clone()
        };
        let nowhere = KeyMeasure {
            change: 0.05,
            detail_at: None,
        };
        assert_eq!(placed.clone().fitted(nowhere), placed);
        // Steps that change nothing have nothing to magnify.
        let nothing = near.fitted(measured(0.0));
        assert_eq!(nothing.before, 0.0);
        assert_eq!(nothing.hold, StepKey::PLANNED_SHORT_HOLD);
        assert_eq!(nothing.aim, None);
    }

    #[test]
    fn a_video_is_fitted_where_its_key_frames_are_still_as_planned() {
        let (document, _) = picture_of_a_changed_stretch();
        let planned = document.steps_video_now();
        let shown = planned.keys_shown(&document);
        let last = planned.keys.len() - 1;
        // The stacks and the finished picture have no steps of their
        // own. Each other key frame is compared with the picture before
        // its steps, though it shows none.
        assert_eq!(shown.compared[0], None);
        assert_eq!(shown.compared[last], None);
        assert!(shown.compared[1..last].iter().all(Option::is_some));
        assert_eq!(shown.befores[2], None);
        assert_eq!(shown.compared[2].as_ref(), Some(&shown.pictures[1]));
        assert_eq!(shown.compared[3].as_ref(), Some(&shown.pictures[2]));

        let asked = std::cell::RefCell::new(Vec::new());
        let little = |before: &KeyPicture, own: &KeyPicture, _zoom: f32| {
            asked.borrow_mut().push((before.clone(), own.clone()));
            Some(KeyMeasure {
                change: 0.0,
                detail_at: None,
            })
        };
        let fitted = document.steps_video_fitted(&little);
        let wanted: Vec<_> = (1..last)
            .map(|at| {
                (
                    shown.compared[at].clone().unwrap(),
                    shown.pictures[at].clone(),
                )
            })
            .collect();
        assert_eq!(*asked.borrow(), wanted);
        assert_eq!(fitted.keys[0], planned.keys[0]);
        assert_eq!(fitted.keys[last], planned.keys[last]);
        assert!(fitted.keys[1..last]
            .iter()
            .all(|key| key.before == 0.0 && key.hold == StepKey::PLANNED_SHORT_HOLD));
        // The key frames are the same ones, and the document keeps none.
        let ids = |video: &StepsVideo| video.keys.iter().map(|key| key.id).collect::<Vec<_>>();
        assert_eq!(ids(&fitted), ids(&planned));
        assert_eq!(document.steps_video, None);
        // Pictures that are not drawn yet leave the video as planned.
        assert_eq!(document.steps_video_fitted(&|_, _, _| None), planned);
        let measures = document.step_key_measures(&planned, &little);
        assert_eq!(measures.len(), planned.keys.len());
        assert!(measures[0].is_none() && measures[last].is_none());
        assert!(measures[1..last].iter().all(Option::is_some));

        // A key frame a person changed is left as it is. The others of
        // the video the document then keeps are still fitted.
        let mut kept = document.clone();
        kept.steps_video_or_start();
        assert!(kept.change_step_key(planned.keys[1].id, |key| key.hold = 4.0));
        let fitted = kept.steps_video_fitted(&little);
        assert_eq!(fitted.keys[1].hold, 4.0);
        assert_eq!(fitted.keys[2].hold, StepKey::PLANNED_SHORT_HOLD);
        // A video kept as it was fitted is that video.
        kept.steps_video = Some(fitted.clone());
        assert_eq!(
            kept.steps_video_fitted(&|_, _, _| panic!("measured")).keys[2],
            fitted.keys[2]
        );
    }

    #[test]
    fn a_scene_holds_the_picture_a_key_frame_is_compared_with() {
        let (document, _) = picture_of_a_changed_stretch();
        let planned = document.steps_video_now();
        // The key frame with both changes and the finished picture: the
        // picture with one change is in neither.
        let video = StepsVideo {
            keys: vec![planned.keys[3].clone(), planned.keys[4].clone()],
            ..planned.clone()
        };
        let shown = video.keys_shown(&document);
        let before = shown.compared[0]
            .clone()
            .expect("the picture with one change");
        assert_eq!(shown.befores[0], None);
        assert!(!shown.pictures.contains(&before));
        let all = shown.all_pictures();
        assert!(all.contains(&before));
        assert_eq!(shown.zooms(&video.keys).len(), all.len());
    }

    #[test]
    fn a_grouped_adjustment_keeps_a_hold_for_its_starting_sliders() {
        let mut doc = Document::new("Tone");
        doc.add_picture_step(StepRecord::new(StepKind::Operation {
            operation: "Tone and color".into(),
            accepts: Accepts::Display,
            settings: serde_json::json!({"shadows":0.6,"highlights":-0.4}),
        }));
        let video = StepsVideo::planned_as(&doc, StepDetail::Steps, false);
        let shown = video.keys_shown(&doc);
        assert_eq!(shown.befores[1], Some(shown.pictures[0].clone()));
        assert_eq!(video.keys[1].before, StepKey::PLANNED_BEFORE);
    }

    #[test]
    fn each_changed_setting_is_planned_a_key_frame() {
        let (document, id) = picture_of_a_changed_stretch();
        let video = StepsVideo::planned(&document);
        assert!(video.each_setting);
        // The stacks, the stretch as it was added, each change, and the
        // finished picture.
        let made: Vec<_> = video.keys.iter().map(|key| key.settings_made).collect();
        assert_eq!(made, [None, Some(0), Some(1), Some(2), None]);
        assert!(video.keys[1..4]
            .iter()
            .all(|key| key.shows == ShownUpTo::Step(id)));
        let ids: Vec<Uuid> = video.keys.iter().map(|key| key.id).collect();
        assert!(ids
            .iter()
            .all(|id| ids.iter().filter(|other| *other == id).count() == 1));
        // Planned again, the key frames are the same ones.
        assert_eq!(StepsVideo::planned(&document).keys, video.keys);
        // Each change comes from the key frame before it, which shows
        // the picture without the change.
        assert_eq!(video.keys[2].before, 0.0);
        assert_eq!(video.keys[3].before, 0.0);
        assert_eq!(video.keys[2].hold, StepKey::PLANNED_SETTING_HOLD);
        assert_eq!(video.keys[3].hold, video.keys[1].hold);

        let names: Vec<String> = (0..video.keys.len())
            .map(|at| video.key_name(&document, at))
            .collect();
        assert_eq!(
            names,
            [
                STACKS_NAME,
                "Stretch",
                "Stretch · Black point",
                "Stretch · Sky floor",
                "Finished picture"
            ]
        );

        let shown = video.keys_shown(&document);
        let whole = KeyPicture::Whole(ShownUpTo::Step(id));
        let with = |made| KeyPicture::SettingsMade {
            picture: Box::new(whole.clone()),
            steps: vec![id],
            made,
        };
        assert_eq!(shown.pictures[1..4], [with(0), with(1), whole.clone()]);
        // A change's own before, when a person gives it one, is the
        // picture without that change.
        assert_eq!(shown.befores[2], None);
        let mut slower = video.clone();
        slower.keys[3].before = 1.0;
        slower.keys[2].before = 1.0;
        let befores = slower.keys_shown(&document).befores;
        assert_eq!(befores[3], Some(with(1)));
        assert_eq!(befores[2], Some(with(0)));

        // Without a key frame for each, the step has one, as it is.
        let plain = StepsVideo::planned_as(&document, StepDetail::fitting(&document), false);
        assert_eq!(plain.keys.len(), 3);
        assert_eq!(plain.keys[1].settings_made, None);
        assert_eq!(plain.keys_shown(&document).pictures[1], whole);
    }

    #[test]
    fn changes_that_do_not_fit_leave_their_step_one_key_frame() {
        use crate::studio::controls::{set_control, shown_controls};
        let mut document = Document::new("Long");
        // Stretches with two changed settings each, with another step
        // between them so each is a point of its own.
        for at in 0..45 {
            let band = format!("band{at}");
            let settings =
                serde_json::json!({ "model": crate::studio::new_stretch("layered-hdr") });
            let stretch = StepRecord::new(StepKind::Operation {
                operation: op::STRETCH.to_string(),
                accepts: Accepts::Either,
                settings: settings.clone(),
            })
            .for_band(&band);
            let id = stretch.id;
            document
                .insert_step(StageKind::Stretch, usize::MAX, stretch)
                .unwrap();
            document
                .insert_step(StageKind::Stretch, usize::MAX, step("Curves", Some(&band)))
                .unwrap();
            let context = document.control_context(id);
            let mut changed = settings;
            for (label, value) in [("Sky floor", 0.06), ("Black point", 0.8)] {
                let control = shown_controls(op::STRETCH, &changed, &context)
                    .into_iter()
                    .find(|control| control.label == label)
                    .unwrap();
                changed = set_control(
                    op::STRETCH,
                    &changed,
                    &control.path,
                    &value.into(),
                    &context,
                )
                .unwrap();
            }
            assert!(document.set_step_settings(id, changed));
        }
        let video = StepsVideo::planned_as(&document, StepDetail::Steps, true);
        assert!(video.keys.len() <= StepsVideo::MOST_KEYS);
        assert_eq!(video.keys.last().unwrap().shows, ShownUpTo::Finished);
        // Every point still has a key frame, and some have their changes.
        let points = document.step_edits(StepDetail::Steps);
        for point in &points {
            assert!(video
                .keys
                .iter()
                .any(|key| key.shows == ShownUpTo::Step(point.last())));
        }
        assert!(video.keys.iter().any(|key| key.settings_made == Some(1)));
        let wanted: usize = points
            .iter()
            .map(|point| 1 + document.setting_changes(&point.steps).len())
            .sum();
        assert!(wanted + 2 > StepsVideo::MOST_KEYS, "{wanted}");
    }

    #[test]
    fn a_key_frame_lists_its_step_s_settings() {
        let (mut document, id) = picture_of_a_changed_stretch();
        let video = StepsVideo::planned(&document);
        assert_eq!(video.settings, SettingsShown::Changed);
        let lines = |video: &StepsVideo, document: &Document| -> Vec<Vec<(String, SettingState)>> {
            video
                .keys_shown(document)
                .settings
                .into_iter()
                .map(|lines| {
                    lines
                        .into_iter()
                        .map(|line| (line.label, line.state))
                        .collect()
                })
                .collect()
        };
        let line = |label: &str, state| (label.to_string(), state);
        use SettingState::{AsStarted, Changed, Changing, NotYet};
        assert_eq!(
            lines(&video, &document),
            [
                vec![],
                vec![line("Black point", NotYet), line("Sky floor", NotYet)],
                vec![line("Black point", Changing), line("Sky floor", NotYet)],
                vec![line("Black point", Changed), line("Sky floor", Changing)],
                vec![],
            ]
        );
        // A change that is made has its end, one that is not yet its
        // start, and the one a key frame makes moves between them.
        let shown = video.keys_shown(&document);
        let sky = &shown.settings[3][1];
        assert_eq!(sky.value_at(0.0).text(), "0.00");
        assert_eq!(sky.value_at(0.5).text(), "0.03");
        assert_eq!(sky.value_at(1.0).text(), "0.06");
        assert_eq!(shown.settings[2][1].value_at(1.0).text(), "0.00");
        assert_eq!(shown.settings[3][0].value_at(0.0).text(), "0.80");

        // Every setting, with the changed ones kept when there are more
        // than fit.
        let mut all = video.clone();
        all.settings = SettingsShown::All;
        let listed = lines(&all, &document);
        assert_eq!(listed[2].len(), StepsVideo::MOST_SETTINGS);
        assert!(listed[2].contains(&line("Black point", Changing)));
        assert!(listed[2].contains(&line("Sky floor", NotYet)));
        assert!(listed[2].contains(&line("Stretch", AsStarted)));
        let mut off = video.clone();
        off.settings = SettingsShown::Off;
        assert!(lines(&off, &document).iter().all(Vec::is_empty));

        // A key frame with no count has every change.
        let mut plain = video.clone();
        plain.keys[1].settings_made = None;
        assert_eq!(
            lines(&plain, &document)[1],
            [line("Black point", Changed), line("Sky floor", Changed)]
        );

        // What a key frame shows next is another step's, so its count of
        // changes goes.
        let other = StepRecord::new(StepKind::Operation {
            operation: op::STAR_STRETCH.to_string(),
            accepts: Accepts::Either,
            settings: serde_json::json!({}),
        });
        let other_id = other.id;
        document
            .insert_step(StageKind::Stretch, usize::MAX, other)
            .unwrap();
        document.steps_video = Some(video.clone());
        let key = video.keys[2].id;
        assert!(document.change_step_key(key, |key| key.shows = ShownUpTo::Step(other_id)));
        assert_eq!(
            document.steps_video_now().key(key).unwrap().settings_made,
            None
        );
        assert_eq!(id, video_step(&video, 1));
    }

    #[test]
    fn a_video_saved_before_it_listed_settings_lists_the_changed_ones() {
        let (mut document, _) = picture_of_a_changed_stretch();
        let video = document.steps_video_or_start().clone();
        let mut written = serde_json::to_value(&video).unwrap();
        // A key frame with every change writes no count.
        assert!(written["keys"][0].get("settings_made").is_none());
        assert_eq!(written["keys"][2]["settings_made"], 1);
        assert_eq!(written["settings"], "changed");
        let saved = written.as_object_mut().unwrap();
        saved.remove("settings");
        saved.remove("each_setting");
        let read: StepsVideo = serde_json::from_value(written).unwrap();
        assert_eq!(read, video);
        assert_eq!(SettingsShown::from_key("all"), Some(SettingsShown::All));
        assert_eq!(SettingsShown::from_key("some"), None);

        // Planning again keeps which settings are listed.
        document.steps_video_or_start().settings = SettingsShown::All;
        document.plan_steps_video(StepDetail::Steps, false);
        let planned = document.steps_video_now();
        assert_eq!(planned.settings, SettingsShown::All);
        assert!(!planned.each_setting);
        assert!(planned.keys.iter().all(|key| key.settings_made.is_none()));
    }
}
