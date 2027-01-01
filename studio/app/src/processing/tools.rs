//! Processing tools in the app: which tools this computer has, choosing
//! them for an input, their settings, and running them.
//!
//! The tools are the ones PSF Guard has: sharpening, noise reduction and
//! star removal, each by a provider, such as an RC-Astro tool or one of
//! Seiza's models. PSF Studio alone runs Seiza's star removal model. The
//! app runs them itself, through
//! `psf_studio_core::tools`: it reads which tools this computer has, keeps
//! a person's choice in the document as PSF Guard's own settings, and
//! prepares the store again on a thread of its own when a person runs them.
//! The canvas then draws the new store.

use super::panes::operation;
use super::{Options, SliderId, Studio};
use crate::image_steps::Accepts;
use crate::studio_model::InputName;
use crate::studio_model::{
    flow_operations, BlendMode, LayerRecord, LayerSource, Row, StageKind, StepKind, StepRecord,
};
use gpui::{div, prelude::*, Context};
use psf_studio_core::color::ColorContinuum;
use psf_studio_core::tools::host::LocalHost;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The most tool settings one input shows sliders for.
pub(super) const MAX_TOOL_SETTINGS: usize = 24;

/// What a tool does, in the order a chain runs them: PSF Guard's name for
/// it, and the name a person reads.
const CATEGORIES: [(&str, &str); 3] = [
    ("sharpen", "Sharpen"),
    ("denoise", "Denoise"),
    (STARS, "Stars"),
];

/// The kind of tool that removes stars.
const STARS: &str = "star_removal";

/// One tool this computer's tools list.
#[derive(Clone, Debug, Deserialize)]
struct ToolInfo {
    key: String,
    category: String,
    name: String,
    schema: Option<Schema>,
    /// Why this computer cannot run the tool, when it cannot.
    unavailable: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Schema {
    #[serde(default)]
    parameters: Vec<Setting>,
}

/// One setting of a tool.
#[derive(Clone, Debug, Deserialize)]
struct Setting {
    name: String,
    /// The flag the tool takes it by. A setting without one is for the
    /// tool's own window only.
    flag: Option<String>,
    label: String,
    kind: SettingKind,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SettingKind {
    Float {
        default: f64,
        min: f64,
        max: f64,
    },
    Bool {
        default: bool,
    },
    Int {
        default: i64,
        min: i64,
        max: i64,
    },
    /// A kind this build does not know. The tool's default is kept.
    #[serde(other)]
    Other,
}

/// The list of tools once it has been read, or why it could not be.
type Listed = Option<Result<Vec<ToolInfo>, String>>;

/// A run of the tools or a picture's preparation, as the thread that does
/// it reports it.
pub(super) struct Run {
    /// What the run is doing.
    line: String,
    /// How it ended, once it has.
    done: Option<Result<(), String>>,
    /// For a run that prepares a picture to open: its store and document.
    opens: Option<(PathBuf, PathBuf)>,
    /// For a run of the tools: each input's tools as the run was given
    /// them, which the store holds once it ends.
    chains: Option<serde_json::Value>,
    /// When the run started.
    started: std::time::Instant,
    /// Whether a person stopped the run.
    stopped: bool,
    /// Whether the run is of tool steps on a layer or the picture, which
    /// leaves the store as it is.
    late: bool,
    /// The store the picture open when the run started draws: the one a
    /// run of the tools prepares again.
    store: Option<PathBuf>,
}

impl Run {
    /// A run with nothing done yet and no picture to open, for a test of
    /// what a job does.
    #[cfg(test)]
    pub(super) fn for_test() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            line: String::new(),
            done: None,
            opens: None,
            chains: None,
            started: std::time::Instant::now(),
            stopped: false,
            late: false,
            store: None,
        }))
    }
}

/// Which picture a piece of work was started for: its store and the file
/// its document is saved to. Work that ends after another picture opened
/// is not taken in by the picture open then.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PictureId {
    pub(super) store: Option<PathBuf>,
    pub(super) document: Option<PathBuf>,
}

/// How long quitting waits for a stopped run or export to end before the
/// programs a run started are ended at once.
const QUIT_STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// How many tasks work out planes from the whole image at once: the stars
/// of red, green and blue together. Each reads the whole store.
const DERIVE_SLOTS: usize = 3;

/// How much memory the planes no scene reads now may take: they are kept
/// so a row selected again soon draws at once, rather than waiting for its
/// planes to be worked out again ([`kept_unread`]).
const KEEP_UNREAD_BYTES: usize = 1 << 30;

/// How long a plane no scene reads is kept after it was last read.
const KEEP_UNREAD_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The processing tools of the app.
pub(super) struct Tools {
    /// The tools on this computer: what lists them and runs them.
    host: Arc<LocalHost>,
    /// The store the canvas draws, which a run prepares again.
    store: Option<PathBuf>,
    /// Where the document is saved for a run to read.
    document: Option<PathBuf>,
    /// The tools, once they have been listed, or why they could not be.
    listing: Arc<Mutex<Listed>>,
    tools: Vec<ToolInfo>,
    /// The run in hand.
    run: Option<Arc<Mutex<Run>>>,
    /// What the last run said, or why it failed.
    status: String,
    /// The document as it was last saved, to save it again only when it
    /// changed.
    saved: String,
    /// Each input's tools as they were when the store was prepared, to say
    /// when the document has moved on.
    prepared: Option<serde_json::Value>,
    /// How the store's sums of lines were made, by the sum's name, as the
    /// run that prepared the store reported it: each line's weight and
    /// what was measured of it.
    line_sums: std::collections::BTreeMap<String, String>,
    /// The share of each stack that is empty edge, by input, as the store
    /// the canvas draws was prepared: the stacks that have any. `None`
    /// when the store was prepared before empty edges were looked for,
    /// and while there is no store.
    empty_edges: Option<std::collections::BTreeMap<String, f64>>,
    /// How the store's stacks had their saturated parts filled, by input.
    short_exposures: std::collections::BTreeMap<String, String>,
    /// Whether Run tools was asked for while a run was under way: one more
    /// run starts with the document as it is then, once the store the run
    /// prepared is open.
    queued: bool,
    /// Whether the tool steps on layers and the picture run once the store
    /// a run prepares is open.
    late_after: bool,
    /// Planes worked out from the whole image whose task failed, with the
    /// reason. A failed plane is not worked out again until the store
    /// changes or the scenes stop asking for it and ask again.
    derive_failed: Vec<(crate::derived::DerivedKey, String)>,
    /// Tasks that work out planes, stopped but still reading the store
    /// until they notice: each keeps its slot until it ends.
    derive_stopping: Vec<crate::derived::DeriveTask>,
    /// Whether Studio is quitting: the run and the export were stopped, and
    /// no new run starts.
    quitting: bool,
}

/// Reads the tools `host` has on a thread of its own, and leaves the
/// answer in `listing`. Reading them starts rc-astro once per tool, which
/// takes a moment.
fn start_listing(host: Arc<LocalHost>, listing: Arc<Mutex<Listed>>) {
    std::thread::spawn(move || {
        let listed = psf_studio_core::tools::host::list_tools(&*host);
        let listed = serde_json::from_value(serde_json::Value::Array(listed))
            .map_err(|error| format!("the list of tools was not read: {error}"));
        *listing.lock().expect("tool listing") = Some(listed);
    });
}

impl Tools {
    /// Starts reading this computer's tools, without waiting for the
    /// answer.
    pub(super) fn new(options: &Options) -> Self {
        let listing = Arc::new(Mutex::new(None));
        let host = super::local_tools::host();
        start_listing(host.clone(), listing.clone());
        Self {
            host,
            store: options.open.clone(),
            document: options
                .document
                .clone()
                .or_else(|| Some(options.open.as_ref()?.with_extension("json"))),
            listing,
            tools: Vec::new(),
            run: None,
            status: String::new(),
            saved: String::new(),
            prepared: None,
            line_sums: Default::default(),
            empty_edges: None,
            short_exposures: Default::default(),
            queued: false,
            late_after: false,
            derive_failed: Vec::new(),
            derive_stopping: Vec::new(),
            quitting: false,
        }
    }
}

/// The planes the canvas's scenes wait for and read, with those its
/// probes read. The scene worker lists them for the scenes it built last
/// ([`Studio::scene_planes`]).
#[derive(Debug, Default)]
pub(super) struct ScenePlanes {
    /// The request each of the canvas's scenes was built for.
    pub versions: Vec<u64>,
    /// The planes the canvas's scenes wait for, each once.
    pub missing: Vec<crate::derived::DerivedKey>,
    /// The planes the canvas's scenes and its probes read.
    pub read: Vec<crate::derived::DerivedKey>,
}

impl ScenePlanes {
    /// Lists the planes of `scenes`, and those `probes` read. This
    /// resolves every band's stretch, which is slow on a picture with many
    /// inputs, so the scene worker does it.
    pub fn list<'a>(
        scenes: &[super::Scene],
        probes: impl IntoIterator<Item = &'a super::Scene>,
    ) -> Self {
        let mut missing: Vec<crate::derived::DerivedKey> = Vec::new();
        let mut read = Vec::new();
        for scene in scenes {
            let used = scene.plane_use();
            for key in used.missing {
                if !missing.contains(&key) {
                    missing.push(key);
                }
            }
            read.extend(used.read);
        }
        for scene in probes {
            read.extend(scene.planes_read());
        }
        Self {
            versions: scenes.iter().map(|scene| scene.version).collect(),
            missing,
            read,
        }
    }
}

impl Studio {
    // ---- the document's tools -------------------------------------------

    /// The tool steps of an input or of a color group, in the document's
    /// order.
    fn tool_steps(&self, band: &str) -> Vec<&StepRecord> {
        self.document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .filter(|step| {
                crate::studio_model::is_tool_step(step) && step.band.as_deref() == Some(band)
            })
            .collect()
    }

    /// The tools of an input or of a color group in order: each provider
    /// with its settings, one per tool step.
    fn chain(&self, band: &str) -> Vec<serde_json::Value> {
        self.tool_steps(band)
            .into_iter()
            .filter_map(crate::studio_model::tool_of)
            .cloned()
            .collect()
    }

    fn provider_of(step: &serde_json::Value) -> &str {
        step["provider"]
            .as_str()
            .or(step["tool"].as_str())
            .unwrap_or_default()
    }

    /// Every input's Linear steps that preparing a store runs, and the
    /// continuum subtraction, to tell whether the store was prepared for
    /// them. A record of this form says `"format": 2`.
    /// Every input's tools as a run would be given them, as text: what
    /// tells one run of the tools from another.
    pub(super) fn tools_signature(&self) -> String {
        self.all_chains().to_string()
    }

    fn all_chains(&self) -> serde_json::Value {
        let mut chains = self
            .document
            .channels()
            .into_iter()
            .map(|channel| {
                let program = crate::studio_model::input_program(&self.document, &channel);
                (channel, serde_json::Value::Array(program))
            })
            .collect::<serde_json::Map<_, _>>();
        chains.insert("format".to_string(), 2.into());
        // What a person painted over the stars measured as saturated
        // changes the continuum fit as its settings do. A picture without
        // any touch-ups compares as it did before they counted.
        let touch_ups = self.document.saturated_star_touch_ups();
        chains.insert(
            "continuum".to_string(),
            self.continuum_step()
                .map_or(serde_json::Value::Null, |(_, mut settings)| {
                    if !touch_ups.is_empty() {
                        settings["saturated_star_touch_ups"] = serde_json::json!(touch_ups);
                    }
                    settings
                }),
        );
        chains.insert(
            CALIBRATION_KEY.to_string(),
            crate::studio_model::calibration_settings(&self.document),
        );
        chains.into()
    }

    /// The document's continuum subtraction step and its settings, if it
    /// has one that is on.
    pub(super) fn continuum_step(&self) -> Option<(uuid::Uuid, serde_json::Value)> {
        self.document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .filter(|step| step.enabled)
            .find_map(|step| match &step.kind {
                StepKind::Operation {
                    operation,
                    settings,
                    ..
                } if operation == flow_operations::EMISSION => Some((step.id, settings.clone())),
                _ => None,
            })
    }

    /// How the continuum follows color, or `None` with one scale for each
    /// line or with no subtraction.
    pub(super) fn continuum_color(&self) -> Option<ColorContinuum> {
        let (_, settings) = self.continuum_step()?;
        serde_json::from_value(settings["color"].clone()).ok()
    }

    /// Sets how the continuum follows color; with `None`, each line has one
    /// scale. It takes effect when the store is prepared again.
    pub(super) fn set_continuum_color(&mut self, color: Option<ColorContinuum>) {
        let Some((id, settings)) = self.continuum_step() else {
            return;
        };
        let mut settings =
            crate::studio_model::filled_settings(flow_operations::EMISSION, &settings);
        let Some(held) = settings.as_object_mut() else {
            return;
        };
        match color.and_then(|color| serde_json::to_value(color).ok()) {
            Some(color) => {
                held.insert("color".to_string(), color);
            }
            None => {
                held.remove("color");
            }
        }
        self.document.set_step_settings(id, settings);
    }

    /// Turns continuum subtraction on, by star colors, or off. It takes
    /// effect when the store is prepared again.
    pub(super) fn set_continuum(&mut self, on: bool) {
        match (on, self.continuum_step()) {
            (true, None) => {
                let step = StepRecord::new(StepKind::Operation {
                    operation: flow_operations::EMISSION.to_string(),
                    accepts: Accepts::Linear,
                    // Every setting written out, as the run reads a step
                    // with none.
                    settings: crate::studio_model::starting_settings(flow_operations::EMISSION),
                });
                if self
                    .document
                    .insert_step(StageKind::Linear, usize::MAX, step)
                    .is_ok()
                {
                    self.set_continuum_color(Some(ColorContinuum::default()));
                }
            }
            (false, Some((id, _))) => {
                self.document.remove_step(id);
            }
            _ => {}
        }
    }

    /// The saturation level set for the input `channel` in the continuum
    /// subtraction's settings, if any.
    pub(super) fn saturation_set(&self, channel: &str) -> Option<f64> {
        let (_, settings) = self.continuum_step()?;
        settings["saturation"][channel].as_f64()
    }

    /// Sets the saturation level of the input `channel` for continuum
    /// subtraction, or with `None` takes it from the stack's file again.
    /// A level of zero or less is no level: every star would be left out.
    /// It takes effect when the store is prepared again.
    pub(super) fn set_saturation(&mut self, channel: &str, level: Option<f64>) {
        let level = level.filter(|level| level.is_finite() && *level > 0.0);
        let Some((id, settings)) = self.continuum_step() else {
            return;
        };
        let mut settings =
            crate::studio_model::filled_settings(flow_operations::EMISSION, &settings);
        if !settings["saturation"].is_object() {
            settings["saturation"] = serde_json::json!({});
        }
        let levels = settings["saturation"]
            .as_object_mut()
            .expect("an object of levels");
        match level {
            Some(level) => {
                levels.insert(channel.to_string(), level.into());
            }
            None => {
                levels.remove(channel);
            }
        }
        self.document.set_step_settings(id, settings);
    }

    /// Records which tools the store the canvas draws was prepared with:
    /// `ran`, the tools a run that just prepared it was given; else the
    /// record kept beside the store, when it is of the store as it is now;
    /// else the document's tools as they are. The record is written beside
    /// the store, so a later session knows which changes the store lacks.
    pub(super) fn tools_are_prepared(&mut self, ran: Option<serde_json::Value>) {
        let store = self.tools.store.clone();
        let now = self.all_chains();
        // A record from before each tool was a step lists chains, not
        // steps, and is not read; the store's own record of the steps it
        // was prepared with is, with continuum subtraction as it is now.
        let recorded = |record: serde_json::Value| (record["format"] == 2).then_some(record);
        let just_ran = ran.is_some();
        let in_camera_colors = !just_ran
            && store
                .as_deref()
                .is_some_and(|store| self.in_camera_colors(store));
        let prepared = ran
            .or_else(|| {
                store
                    .as_deref()
                    .and_then(prepared_record::read)
                    .and_then(recorded)
            })
            .or_else(|| {
                let record = psf_studio_core::prepare::read_prepared_record(store.as_deref()?)?;
                let mut program = record["program"].as_object()?.clone();
                program.insert("format".to_string(), 2.into());
                program.insert("continuum".to_string(), now["continuum"].clone());
                program.insert(CALIBRATION_KEY.to_string(), now[CALIBRATION_KEY].clone());
                Some(serde_json::Value::Object(program))
            })
            .unwrap_or(now);
        // A store prepared before empty edges were left out read a
        // stack's zero-filled edges as dark sky. Its stacks are marked as
        // changed, so the picture is prepared again; the tools' results
        // are kept where the stack has no such edge.
        let mut prepared = match store.as_deref() {
            Some(store)
                if !just_ran && psf_studio_core::prepare::zero_edges_were_read_as_sky(store) =>
            {
                marked_as_read_with_edges(prepared, &self.document.channels())
            }
            _ => prepared,
        };
        if in_camera_colors {
            // No document asks for this, so Run tools lists red, green and
            // blue until the store is prepared again.
            prepared[CALIBRATION_KEY] = "camera colors".into();
        }
        if let Some(store) = &store {
            prepared_record::write(store, &prepared);
        }
        self.tools.prepared = Some(prepared);
        self.tools.line_sums = store
            .as_deref()
            .map(psf_studio_core::prepare::read_line_sums)
            .unwrap_or_default();
        self.tools.empty_edges = store
            .as_deref()
            .and_then(psf_studio_core::prepare::read_empty_edges);
        self.tools.short_exposures = store
            .as_deref()
            .map(psf_studio_core::prepare::read_short_exposures)
            .unwrap_or_default();
    }

    /// How the saturated parts of the stack of the input `channel` were
    /// filled when the store was prepared, or why they were not. `None`
    /// when no stack was chosen for it then.
    pub(super) fn short_exposures_as_made(&self, channel: &str) -> Option<&str> {
        self.tools.short_exposures.get(channel).map(String::as_str)
    }

    /// The share of the stack of the input `channel` that is empty edge,
    /// from 0 to 1, as the store was prepared: `Some(None)` for a stack
    /// with none, and `None` when the store was prepared before empty
    /// edges were looked for or there is no store.
    pub(super) fn empty_edges_found(&self, channel: &str) -> Option<Option<f64>> {
        self.tools
            .empty_edges
            .as_ref()
            .map(|found| found.get(channel).copied())
    }

    /// How the sum of lines `sum` was made when the store was prepared:
    /// each line's weight and its measured signal over noise. `None` when
    /// the store has no such sum yet.
    pub(super) fn line_sum_as_made(&self, sum: &str) -> Option<&str> {
        self.tools.line_sums.get(sum).map(String::as_str)
    }

    /// Whether the store holds red, green and blue in the camera's colors,
    /// which preparing it again now converts into the picture's.
    fn in_camera_colors(&self, store: &std::path::Path) -> bool {
        use psf_studio_core::calibration::{prepared_in_camera_colors, FirstStack};
        let folder = store.with_extension("sources");
        psf_studio_core::prepare::read_prepared_record(store)
            .zip(FirstStack::read(&folder).ok())
            .is_some_and(|(record, first)| {
                prepared_in_camera_colors(&record, &self.document, &folder, &first.identity)
            })
    }

    /// The inputs whose tools changed since the store was prepared, which
    /// Run tools would bring up to date, in the document's order. A color
    /// group's tools count for each of its inputs, and continuum
    /// subtraction for each line.
    pub(super) fn inputs_to_run(&self) -> Vec<String> {
        match &self.tools.prepared {
            Some(prepared) => {
                changed_inputs(prepared, &self.all_chains(), &self.document.channels())
            }
            None => Vec::new(),
        }
    }

    /// Writes the tools of an input or of a color group into its tool
    /// steps, one kind of tool at a time: a kind the chain lacks loses its
    /// steps, a kind it has updates the first step of that kind, and a new
    /// kind gets a step where [`crate::studio_model::new_tool_step_index`]
    /// puts it. Steps keep their places, so an order a person chose holds.
    fn set_chain(&mut self, band: &str, chain: Vec<serde_json::Value>) {
        let kind =
            |tool: &serde_json::Value| crate::studio_model::tool_operation(Self::provider_of(tool));
        for operation in flow_operations::TOOLS {
            let wanted = chain.iter().find(|tool| kind(tool) == operation);
            let existing: Vec<uuid::Uuid> = self
                .tool_steps(band)
                .into_iter()
                .filter(|step| step.kind.name() == operation)
                .map(|step| step.id)
                .collect();
            match (wanted, existing.first()) {
                (None, _) => {
                    for id in existing {
                        self.document.remove_step(id);
                        if self.selected_step() == Some(id)
                            && let Row::InputStep { channel, .. } = &self.selected
                        {
                            self.selected = Row::Input(channel.clone());
                        }
                    }
                }
                (Some(tool), Some(id)) => {
                    let changed = self
                        .document
                        .step(*id)
                        .and_then(|(_, step)| crate::studio_model::tool_of(step))
                        != Some(tool);
                    if changed {
                        self.document.set_step_settings(*id, tool.clone());
                    }
                }
                (Some(tool), None) => {
                    let at =
                        crate::studio_model::new_tool_step_index(&self.document, band, operation);
                    let step = crate::studio_model::tool_step(tool.clone()).for_band(band);
                    let _ = self.document.insert_step(StageKind::Linear, at, step);
                }
            }
        }
    }

    /// Whether a tool is of one kind, such as star removal.
    fn is_of(&self, key: &str, category: &str) -> bool {
        self.tools
            .tools
            .iter()
            .any(|tool| tool.key == key && tool.category == category)
    }

    /// Chooses the provider of one kind of tool for an input, or none.
    /// When the input's stars are removed with its group, the choice is
    /// the group's.
    pub(super) fn set_tool(&mut self, channel: &str, category: &str, provider: Option<&str>) {
        let together = (category == STARS)
            .then(|| self.stars_together(channel))
            .flatten();
        let chain = match together.as_deref() {
            Some(band) => self.group_chain(band),
            None => self.chain(channel),
        };
        let mut chain: Vec<serde_json::Value> = chain
            .into_iter()
            .filter(|step| !self.is_of(Self::provider_of(step), category))
            .collect();
        if let Some(provider) = provider {
            chain.push(serde_json::json!({ "provider": provider, "parameters": {} }));
        }
        match together.as_deref() {
            Some(band) => self.set_group_chain(band, chain),
            None => self.set_chain(channel, chain),
        }
    }

    // ---- separating the stars a picture shows ----------------------------

    /// The inputs the picture's layers show, each read as the stacks it
    /// comes from ([`stacks_shown`]).
    fn shown_inputs(&self) -> Vec<String> {
        let channels = self.document.channels();
        let mut inputs: Vec<String> = Vec::new();
        for layer in self.document.layers() {
            if let LayerSource::Band { band } = &layer.source {
                for input in stacks_shown(band, &channels) {
                    if !inputs.contains(&input) {
                        inputs.push(input);
                    }
                }
            }
        }
        inputs
    }

    /// Whether a layer shows stars that the store does not hold: their
    /// input's stars have not been separated.
    pub(super) fn stars_missing(&self) -> bool {
        self.document
            .layers()
            .iter()
            .any(|layer| match &layer.source {
                LayerSource::Band { band } => {
                    band.is_stars() && self.band_info.band_of(band).is_none()
                }
                _ => false,
            })
    }

    /// Whether an input's stars are removed by its tools, its own or its
    /// color group's.
    fn removes_stars(&self, channel: &str) -> bool {
        self.chain(channel)
            .iter()
            .any(|step| self.is_of(Self::provider_of(step), STARS))
            || self.stars_together(channel).is_some()
    }

    /// When the picture shows stars apart from its other layers, as the
    /// RGB stars and Stars parts do, removes the stars of every input it
    /// shows, with the first star removal tool this computer has, and has
    /// the store prepared again: the other layers then show the
    /// inputs without their stars, and the stars layers show the stars.
    /// The inputs of a color group, such as red, green and blue, lose their
    /// stars together, so the stars keep their colors.
    pub(super) fn separate_stars(&mut self) {
        let shows_stars =
            self.document.layers().iter().any(
                |layer| matches!(&layer.source, LayerSource::Band { band } if band.is_stars()),
            );
        if !shows_stars {
            return;
        }
        // The first star removal tool that can run here. With none that
        // can, the first listed, whose run gives the reason.
        let removers = || {
            self.tools
                .tools
                .iter()
                .filter(|tool| tool.category == STARS)
        };
        let Some(provider) = removers()
            .find(|tool| tool.unavailable.is_none())
            .or_else(|| removers().next())
            .map(|tool| tool.key.clone())
        else {
            self.tools.status = "Not separated: the stars layers need a star removal tool, such as RC-Astro StarXTerminator or the Seiza star removal model, and this computer has none.".to_string();
            return;
        };
        for input in self.shown_inputs() {
            if self.removes_stars(&input) {
                continue;
            }
            self.set_tool(&input, STARS, Some(&provider));
            if self.group_of(&input).is_some() {
                self.set_stars_together(&input, true);
            }
        }
        if self.stars_missing() && self.cannot_run().is_none() {
            self.run_tools();
        }
    }

    /// Separates the stars of a picture that shows stars apart and has no
    /// star removal on any input it shows: a new picture whose recipe has
    /// a stars part. A picture with star removal already set is left as it
    /// is, so opening it starts no run.
    pub(super) fn separate_stars_never_separated(&mut self) {
        if stars_await_separation(
            self.stars_missing(),
            self.shown_inputs()
                .iter()
                .any(|input| self.removes_stars(input)),
        ) {
            self.separate_stars();
        }
    }

    // ---- star removal on a color group ----------------------------------

    /// The group an input belongs to, when the document has at least two of
    /// the group's inputs: its band and those inputs.
    fn group_of(&self, channel: &str) -> Option<(String, Vec<String>)> {
        crate::studio_model::nesting_group(&self.document, channel)
    }

    /// The inputs a group's step applies to, as a person reads them: "Ha,
    /// OIII, SII together" for a color group's tool. `None` for a step of
    /// one input or of every input.
    pub(super) fn group_applies_to(&self, step: &StepRecord) -> Option<String> {
        crate::studio_model::group_applies_to(&self.document, step)
    }

    /// A color group's tools in order.
    fn group_chain(&self, band: &str) -> Vec<serde_json::Value> {
        self.chain(band)
    }

    /// Writes a color group's tools into its tool steps.
    fn set_group_chain(&mut self, band: &str, chain: Vec<serde_json::Value>) {
        self.set_chain(band, chain);
    }

    /// The band of the group an input's stars are removed with, when they
    /// are removed with its group rather than on the input alone.
    fn stars_together(&self, channel: &str) -> Option<String> {
        let (band, _) = self.group_of(channel)?;
        self.group_chain(&band)
            .iter()
            .any(|step| self.is_of(Self::provider_of(step), STARS))
            .then_some(band)
    }

    /// Moves star removal between each input of a group and the group
    /// together. The tool and its settings move with it.
    fn set_stars_together(&mut self, channel: &str, together: bool) {
        let Some((band, inputs)) = self.group_of(channel) else {
            return;
        };
        let is_stars =
            |this: &Self, step: &serde_json::Value| this.is_of(Self::provider_of(step), STARS);
        if together {
            // This input's star tool, or the first another input has.
            let tool = std::iter::once(channel.to_string())
                .chain(inputs.iter().cloned())
                .find_map(|input| {
                    self.chain(&input)
                        .into_iter()
                        .find(|step| is_stars(self, step))
                });
            let Some(tool) = tool else {
                return;
            };
            for input in &inputs {
                let chain: Vec<_> = self
                    .chain(input)
                    .into_iter()
                    .filter(|step| !is_stars(self, step))
                    .collect();
                self.set_chain(input, chain);
            }
            let mut chain: Vec<_> = self
                .group_chain(&band)
                .into_iter()
                .filter(|step| !is_stars(self, step))
                .collect();
            chain.push(tool);
            self.set_group_chain(&band, chain);
        } else {
            let (tools, rest): (Vec<_>, Vec<_>) = self
                .group_chain(&band)
                .into_iter()
                .partition(|step| is_stars(self, step));
            let Some(tool) = tools.into_iter().next() else {
                return;
            };
            self.set_group_chain(&band, rest);
            for input in &inputs {
                let mut chain: Vec<_> = self
                    .chain(input)
                    .into_iter()
                    .filter(|step| !is_stars(self, step))
                    .collect();
                chain.push(tool.clone());
                self.set_chain(input, chain);
            }
        }
    }

    /// The tools an input's Tools block shows: its own, and its group's
    /// star removal when its stars are removed with the group.
    fn shown_chain(&self, channel: &str) -> Vec<serde_json::Value> {
        let mut chain = self.chain(channel);
        if let Some(band) = self.stars_together(channel) {
            chain.extend(
                self.group_chain(&band)
                    .into_iter()
                    .filter(|step| self.is_of(Self::provider_of(step), STARS)),
            );
        }
        chain
    }

    /// Sets one setting of one of an input's tools.
    fn set_tool_value(
        &mut self,
        channel: &str,
        provider: &str,
        name: &str,
        value: serde_json::Value,
    ) {
        let together = self
            .stars_together(channel)
            .filter(|_| self.is_of(provider, STARS));
        let mut chain = match together.as_deref() {
            Some(band) => self.group_chain(band),
            None => self.chain(channel),
        };
        for step in &mut chain {
            if Self::provider_of(step) == provider {
                if !step["parameters"].is_object() {
                    step["parameters"] = serde_json::json!({});
                }
                step["parameters"][name] = value.clone();
            }
        }
        match together.as_deref() {
            Some(band) => self.set_group_chain(band, chain),
            None => self.set_chain(channel, chain),
        }
    }

    /// Turns a tool's shifted second pass on or off, for one input's tool
    /// or its group's.
    fn set_shifted_pass(&mut self, channel: &str, provider: &str, on: bool) {
        let mut chain = self.chain(channel);
        for step in &mut chain {
            if Self::provider_of(step) == provider {
                step[crate::studio_model::SHIFTED_PASS_KEY] = on.into();
            }
        }
        self.set_chain(channel, chain);
    }

    /// The settings of an input's tools that a person can set, in the
    /// order they are listed: the tool, the setting, and its value now.
    /// The kind of tool the selected row is a step of, when it is a tool
    /// step: its Tools block shows that kind alone.
    fn selected_tool_kind(&self) -> Option<&'static str> {
        let (_, step) = self.document.step(self.selected_step()?)?;
        let provider = Self::provider_of(crate::studio_model::tool_of(step)?).to_string();
        let category = self
            .tools
            .tools
            .iter()
            .find(|tool| tool.key == provider)
            .map(|tool| tool.category.clone())?;
        CATEGORIES
            .iter()
            .find(|(key, _)| *key == category)
            .map(|(key, _)| *key)
    }

    fn tool_settings(&self, channel: &str) -> Vec<(String, Setting, serde_json::Value)> {
        let kind = self.selected_tool_kind();
        let mut listed: Vec<_> = self
            .shown_chain(channel)
            .iter()
            .filter(|step| kind.is_none_or(|kind| self.is_of(Self::provider_of(step), kind)))
            .flat_map(|step| self.settings_of_tool(step, true))
            .collect();
        listed.truncate(MAX_TOOL_SETTINGS);
        listed
    }

    /// The settings of one tool, as a tool step keeps it, that a person can
    /// set: the tool, the setting, and its value now. On one channel
    /// (`mono`), NoiseXTerminator's intensity and color settings are left
    /// out: an image of one channel has no color, and its intensity is the
    /// whole of it, so the tool reads them as its Denoise setting
    /// ([`psf_studio_core::tools::chain::tool_setting_applies`]).
    fn settings_of_tool(
        &self,
        step: &serde_json::Value,
        mono: bool,
    ) -> Vec<(String, Setting, serde_json::Value)> {
        let mut listed = Vec::new();
        {
            let provider = Self::provider_of(step).to_string();
            let Some(schema) = self
                .tools
                .tools
                .iter()
                .find(|tool| tool.key == provider)
                .and_then(|tool| tool.schema.as_ref())
            else {
                return listed;
            };
            // A star removal always keeps its stars, linear, for the stars
            // layers; the run sets those two settings itself.
            let removes_stars = self.is_of(&provider, STARS);
            for setting in &schema.parameters {
                if setting.flag.is_none()
                    || matches!(setting.kind, SettingKind::Other)
                    || (removes_stars
                        && matches!(setting.name.as_str(), "stars" | "difference" | "unscreen"))
                    || !psf_studio_core::tools::chain::tool_setting_applies(
                        &provider,
                        &setting.name,
                        if mono { 1 } else { 3 },
                    )
                {
                    continue;
                }
                let value = step["parameters"]
                    .get(&setting.name)
                    .cloned()
                    .unwrap_or_else(|| match setting.kind {
                        SettingKind::Float { default, .. } => default.into(),
                        SettingKind::Int { default, .. } => default.into(),
                        SettingKind::Bool { default } => default.into(),
                        SettingKind::Other => serde_json::Value::Null,
                    });
                listed.push((provider.clone(), setting.clone(), value));
            }
        }
        listed
    }

    /// The selected step and its tool, when it is a tool step on a layer or
    /// the picture.
    fn selected_late_tool(&self) -> Option<(uuid::Uuid, serde_json::Value)> {
        let id = self.selected_step()?;
        let (stage, step) = self.document.step(id)?;
        if stage == StageKind::Linear {
            return None;
        }
        Some((id, crate::studio_model::tool_of(step)?.clone()))
    }

    /// The input the selected row belongs to.
    fn selected_input(&self) -> Option<String> {
        self.selected.input().map(str::to_string)
    }

    /// Applies a tool setting's slider, from 0 to 1.
    pub(super) fn tool_slider_moved(&mut self, index: usize, position: f32) {
        // A tool step on a layer or the picture keeps its own settings.
        if let Some((id, mut tool)) = self.selected_late_tool() {
            let Some((_, setting, _)) = self.settings_of_tool(&tool, false).into_iter().nth(index)
            else {
                return;
            };
            let Some(value) = slider_value(&setting, position) else {
                return;
            };
            if !tool["parameters"].is_object() {
                tool["parameters"] = serde_json::json!({});
            }
            tool["parameters"][setting.name.as_str()] = value;
            self.document.set_step_settings(id, tool);
            return;
        }
        let Some(channel) = self.selected_input() else {
            return;
        };
        let Some((provider, setting, _)) = self.tool_settings(&channel).into_iter().nth(index)
        else {
            return;
        };
        let Some(value) = slider_value(&setting, position) else {
            return;
        };
        self.set_tool_value(&channel, &provider, &setting.name, value);
    }

    // ---- running the tools ----------------------------------------------

    /// Whether the tools can be run from here, and why not when they
    /// cannot.
    pub(super) fn cannot_run(&self) -> Option<&'static str> {
        if self.tools.store.is_none() || self.tools.document.is_none() {
            Some("Tools run on a store of channel stacks. This document has none.")
        } else if self.other_picture_opening() {
            // The store and document a run would read are those of the
            // picture shown until the one opening is ready.
            Some("The picture is still opening. Run tools once the canvas shows it.")
        } else {
            None
        }
    }

    /// The document's tool steps that are on but whose tool this computer
    /// cannot run, each with its words and why. Empty until the tools are
    /// listed.
    pub(super) fn unavailable_tools(&self) -> Vec<(String, String)> {
        if self.tools.tools.is_empty() {
            return Vec::new();
        }
        let mut steps: Vec<(&crate::studio_model::StepRecord, String)> = Vec::new();
        for stage in [
            crate::studio_model::StageKind::Linear,
            crate::studio_model::StageKind::Stretch,
        ] {
            for step in &self.document.stage(stage).steps {
                let on = step
                    .band
                    .as_deref()
                    .map(|band| format!(" on {}", self.document.input_label(band)))
                    .unwrap_or_default();
                steps.push((step, on));
            }
        }
        for layer in self.document.layers() {
            for step in &layer.steps {
                steps.push((step, format!(" on {}", layer.name)));
            }
        }
        steps
            .into_iter()
            .filter(|(step, _)| step.enabled && crate::studio_model::is_tool_step(step))
            .filter_map(|(step, on)| {
                let provider = crate::studio_model::tool_of(step)?["provider"].as_str()?;
                let why = match self.tools.tools.iter().find(|tool| tool.key == provider) {
                    None => format!("{provider} is not on this computer"),
                    Some(tool) => tool.unavailable.clone()?,
                };
                Some((format!("{}{on}", step.kind.name()), why))
            })
            .collect()
    }

    /// Whether the run under way prepares a picture other than the one
    /// shown, which it opens when it ends.
    pub(super) fn run_opens_another_picture(&self) -> bool {
        let Some(run) = &self.tools.run else {
            return false;
        };
        let opens = run.lock().expect("tool run").opens.clone();
        opens.is_some_and(|(store, document)| {
            !opens_same_picture(&store, Some(&document), &self.picture_id())
        })
    }

    /// Whether a picture other than the one shown is opening. The store of
    /// the picture shown opens again after every run, and a run asked for
    /// then waits for it.
    pub(super) fn other_picture_opening(&self) -> bool {
        self.store_opening.as_ref().is_some_and(|opening| {
            !opens_same_picture(
                &opening.path,
                opening.document.as_ref().map(|(path, _)| path),
                &self.picture_id(),
            )
        })
    }

    /// Saves the document and prepares the store again for it, with its
    /// tools run on this computer. The canvas takes the new store when the
    /// run ends.
    pub(super) fn run_tools(&mut self) {
        self.run_tools_of(false);
    }

    /// [`Self::run_tools`]. With `whole`, the store is prepared again even
    /// when only tool steps on layers or the picture are left to run: for
    /// a change outside the document, such as a catalog installed, that
    /// the preparation reads.
    pub(super) fn run_tools_of(&mut self, whole: bool) {
        let (Some(store), Some(document)) = (self.tools.store.clone(), self.tools.document.clone())
        else {
            return;
        };
        if self.tools.quitting {
            return;
        }
        if self.tools.run.is_some() {
            self.tools.queued = true;
            return;
        }
        if let Some(why) = self.cannot_run() {
            self.tools.status = format!("Not run: {why}");
            return;
        }
        // The picture's store opening again, after a run: the run starts
        // once the store is open.
        if self.store_opening.is_some() {
            self.tools.queued = true;
            return;
        }
        // With the store prepared for the document, only the tool steps on
        // layers and the picture are left to run.
        if !whole && self.inputs_to_run().is_empty() && !self.late_to_run().is_empty() {
            self.save_document();
            self.run_late_tools();
            return;
        }
        // The run reads the document from its file, so it must be saved.
        if let Err(error) = self.save_document_now() {
            self.tools.status = format!("Not run: the document could not be saved ({error})");
            return;
        }
        self.tools.late_after = true;
        let host = self.tools.host.clone();
        let chains = self.all_chains();
        let started = self.start_run_of(None, false, move |run| {
            super::local_tools::prepare_again(&host, &store, &document, run)
        });
        if !started {
            self.tools.late_after = false;
            return;
        }
        if let Some(run) = &self.tools.run {
            run.lock().expect("tool run").chains = Some(chains);
        }
    }

    /// Saves the document where the picture keeps it, when it changed
    /// since it was last saved. The file is written beside its place and
    /// renamed over it, so a crash never leaves half a document.
    pub(super) fn save_document(&mut self) {
        if let Err(error) = self.save_document_now() {
            self.tools.status = format!("Not saved: {error}");
        }
    }

    /// [`Self::save_document`], with why the document could not be saved.
    pub(super) fn save_document_now(&mut self) -> Result<(), String> {
        let Some(path) = self.tools.document.clone() else {
            return Ok(());
        };
        let text = self.document.to_json();
        if text == self.tools.saved {
            return Ok(());
        }
        let temporary = path.with_extension("json.saving");
        std::fs::write(&temporary, &text)
            .and_then(|()| std::fs::rename(&temporary, &path))
            .map_err(|error| {
                let _ = std::fs::remove_file(&temporary);
                error.to_string()
            })?;
        self.tools.saved = text;
        Ok(())
    }

    /// The document as it was last saved, as text.
    pub(super) fn saved_document(&self) -> &str {
        &self.tools.saved
    }

    /// The picture open now, for work that must end on the picture it
    /// started for.
    pub(super) fn picture_id(&self) -> PictureId {
        PictureId {
            store: self.tools.store.clone(),
            document: self.tools.document.clone(),
        }
    }

    /// Stops saving the document, and says why: the file on disk could not
    /// be read, and is left as it is.
    pub(super) fn keep_document_unsaved(&mut self, why: String) {
        self.tools.document = None;
        self.tools.status = why;
    }

    /// Takes the document as saved on disk: what a picture opened with.
    /// A document that reading upgraded from an older form differs from
    /// its file, so it is left to be saved at once.
    pub(super) fn document_is_saved(&mut self) {
        self.tools.saved = if std::mem::take(&mut self.document.upgraded).0 {
            String::new()
        } else {
            self.document.to_json()
        };
    }

    /// The open picture's store, if any.
    /// The document file the picture is saved to, if it has one.
    pub(super) fn document_path(&self) -> Option<&std::path::Path> {
        self.tools.document.as_deref()
    }

    /// Why this computer cannot run the tool whose key is `key`, when it
    /// cannot. `None` for a tool that can run, and while the tools are
    /// still being listed.
    pub(super) fn tool_problem(&self, key: &str) -> Option<String> {
        self.tools
            .tools
            .iter()
            .find(|tool| tool.key == key)?
            .unavailable
            .clone()
    }

    pub(super) fn store_path(&self) -> Option<&std::path::Path> {
        self.tools.store.as_deref()
    }

    /// Whether no run can start now: one is under way, or Studio is
    /// quitting. Unlike [`Self::may_start_run`], this changes no status.
    pub(super) fn run_under_way(&self) -> bool {
        self.tools.run.is_some() || self.tools.quitting
    }

    /// Whether one more run is to start when the run under way ends.
    pub(super) fn run_is_queued(&self) -> bool {
        self.tools.queued
    }

    /// Whether the document's steps changed since the run under way
    /// started, so its result will not show them.
    pub(super) fn changed_during_run(&self) -> bool {
        self.tools.run.as_ref().is_some_and(|run| {
            run.lock()
                .expect("tool run")
                .chains
                .as_ref()
                .is_some_and(|chains| {
                    !changed_inputs(chains, &self.all_chains(), &self.document.channels())
                        .is_empty()
                })
        })
    }

    /// Reads this computer's tools again, after Settings installed a Seiza
    /// model, ONNX Runtime or a catalog, or began to read them in another
    /// folder. The star removal model reads the star catalog and the
    /// object catalog. A run under way keeps the tools it started with.
    pub(super) fn read_tools_again(&mut self) {
        self.tools.host = super::local_tools::host();
        start_listing(self.tools.host.clone(), self.tools.listing.clone());
    }

    /// Shows a message in the top bar.
    pub(super) fn say(&mut self, message: &str) {
        self.tools.status = message.to_string();
    }

    /// Stops the run in hand. The store and the picture stay as they were
    /// before it; what its tools finished is kept in the cache for the next
    /// run.
    pub(super) fn stop_run(&mut self) {
        let Some(run) = &self.tools.run else {
            return;
        };
        // The job on the run's thread sees this between steps, and the
        // tool in hand is ended through the signal made from it.
        run.lock().expect("tool run").stopped = true;
    }

    /// Stops the work Studio has under way when it quits: the run and the
    /// tool it started, the export, the installs, and the tasks that work
    /// out planes. Waits up to [`QUIT_STOP_WAIT`] for the run, the export,
    /// the installs and a workspace being written or read to end.
    /// Removes the partial files the run left beside the store it was
    /// writing, the control socket and its captures. Only the first call
    /// does anything.
    pub(super) fn stop_work_for_quit(&mut self) {
        if self.tools.quitting {
            return;
        }
        self.tools.quitting = true;
        self.tools.queued = false;
        self.tools.late_after = false;
        self.stop_run();
        // An install that is stopped removes its partial files.
        self.stop_install(None);
        if let Some(export) = &self.export {
            export.stop();
        }
        // A workspace that is stopped removes the temporary file it was
        // writing, or the folder it was importing into.
        self.stop_workspace();
        for task in &self.derive_tasks {
            task.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(task) = &self.whole_samples {
            task.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // The run has ended once its outcome is set.
        let run_ended = |tools: &Tools| {
            tools
                .run
                .as_ref()
                .is_none_or(|run| run.lock().map_or(true, |run| run.done.is_some()))
        };
        let deadline = std::time::Instant::now() + QUIT_STOP_WAIT;
        while std::time::Instant::now() < deadline {
            let exporting = self.export.as_ref().is_some_and(|export| !export.ended());
            if run_ended(&self.tools)
                && !exporting
                && !self.installs_running()
                && !self.workspace_running()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let written = self.tools.run.as_ref().and_then(|run| {
            let run = run.lock().ok()?;
            store_written(run.opens.as_ref(), run.late, run.store.as_ref())
        });
        if let Some(store) = written {
            remove_partial_stores(&store);
        }
        if let Some(control) = &mut self.control {
            control.remove_files();
        }
    }

    /// Starts sampling every band over the whole image, for the stretches,
    /// in place of the patches read when the store was opened.
    pub(super) fn start_whole_samples(&mut self) {
        if let Some(task) = self.whole_samples.take() {
            task.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let covered = self.base_bands.automatic_crop;
        self.whole_samples = self
            .base_bands
            .store
            .clone()
            .map(|store| super::WholeSampling::start(store, covered));
    }

    /// Takes in the planes worked out from the whole image that are done,
    /// and starts tasks for the ones the canvas's stretches wait for:
    /// [`DERIVE_SLOTS`] at a time, as each reads the whole store. Once the
    /// scenes are built, a plane no scene reads is dropped, and a task for
    /// a plane no scene waits for is stopped, so a slider dragged through
    /// many amounts keeps neither their planes nor their tasks. A plane a
    /// scene's layers looked for counts as read while a tool's result is
    /// drawn in place of those layers: dropped, the scene would ask for it
    /// again. A plane whose task failed is not worked out again while the
    /// scenes still ask for it.
    /// Measures, one at a time, the result of each Pixel math step that
    /// rescales and has no range yet: the picture up to the step, every
    /// pixel of the part every input covers. The render thread measures on
    /// the GPU, reading the picture back a few patches at a time; a range
    /// the GPU cannot give, since it would draw the picture otherwise than
    /// the CPU does, is measured on the CPU on a thread of its own. The
    /// canvas draws the step as computed until then, and is drawn again
    /// when the range is known.
    fn follow_math_ranges(&mut self) {
        use std::sync::atomic::Ordering;
        if let Some(task) = self.range_task.clone() {
            if task.on_gpu {
                // The canvas draws other scenes now, whose inputs may be
                // numbered otherwise than the picture's: the measuring
                // starts again from the scenes it has.
                let drawn = self.canvas.read(|shared| {
                    shared
                        .canvas
                        .scenes
                        .iter()
                        .any(|scene| scene.version == task.version)
                });
                if !drawn {
                    self.canvas.edit(|canvas| canvas.range_probe = None);
                    self.range_task = None;
                    return;
                }
                let (measured, (read, of)) = self.canvas.read_mut(|shared| {
                    let measured = shared.range_measured.take_if(|(key, _)| *key == task.key);
                    (measured, shared.range_progress)
                });
                task.progress
                    .store((1000 * read / of.max(1)) as u32, Ordering::Relaxed);
                let Some((key, range)) = measured else {
                    return;
                };
                self.canvas.edit(|canvas| canvas.range_probe = None);
                match range {
                    Some(range) => {
                        self.band_info
                            .math_ranges
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .insert(key, range);
                    }
                    None => self.range_not_on_gpu = Some(key),
                }
            } else if !task.done.load(Ordering::Relaxed) {
                return;
            }
            self.range_task = None;
            self.refresh_canvas();
        }
        let Some(store) = self.band_info.store.clone() else {
            return;
        };
        let scenes = self.canvas.read(|shared| shared.canvas.scenes.clone());
        let Some((version, key, picture)) = scenes
            .iter()
            .filter(|scene| scene.rescales())
            .flat_map(|scene| {
                scene
                    .ranges_wanted()
                    .into_iter()
                    .map(|(key, picture)| (scene.version, key, picture))
            })
            .next()
        else {
            return;
        };
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        let region =
            psf_studio_scene::math_range::measured_region(self.band_info.automatic_crop, size);
        if self.range_not_on_gpu != Some(key) {
            self.range_task = Some(Arc::new(super::RangeTask {
                key,
                version,
                on_gpu: true,
                ..Default::default()
            }));
            self.canvas.edit(|canvas| {
                canvas.range_probe = Some(Arc::new(super::RangeRequest {
                    key,
                    version,
                    picture,
                    region,
                }));
            });
            return;
        }
        let ranges = self.band_info.math_ranges.clone();
        let planes = self.derived.clone();
        let task = Arc::new(super::RangeTask {
            key,
            ..Default::default()
        });
        self.range_task = Some(task.clone());
        let spawned = std::thread::Builder::new()
            .name("pixel math range".into())
            .spawn(move || {
                let source = crate::store_tiles::StoreSource::of(store).with_planes(planes);
                let [x, y, width, height] = region;
                let region = seiza_compose::ReferenceRegion {
                    x: x as usize,
                    y: y as usize,
                    width: width as usize,
                    height: height as usize,
                };
                let progress = |share: f32| {
                    task.progress
                        .store((share.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
                };
                // A picture with no pixel, or one that cannot be read, is
                // given a range that rescales nothing, so it is not
                // measured again at every tick.
                let range = psf_studio_scene::math_range::extremes(
                    &picture,
                    &source,
                    region,
                    &seiza_compose::render::RenderOptions {
                        progress: Some(&progress),
                        ..seiza_compose::render::RenderOptions::default()
                    },
                )
                .ok()
                .flatten()
                .unwrap_or([0.0, 0.0]);
                ranges
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(key, range);
                task.done.store(true, Ordering::Relaxed);
            });
        if spawned.is_err() {
            self.range_task = None;
        }
    }

    pub(super) fn follow_derived(&mut self) {
        self.follow_math_ranges();
        // The stretches resolved again from the whole image's samples.
        let sampled = self
            .whole_samples
            .as_ref()
            .and_then(|task| task.done.lock().expect("whole-image samples").take());
        if let Some(result) = sampled {
            self.whole_samples = None;
            match result {
                Ok(channels) => {
                    self.base_bands = Arc::new(self.base_bands.with_whole_samples(&channels));
                    self.band_info = Arc::new(self.base_bands.with_derived(&self.derived));
                    self.analysed.clear();
                    self.bands_generation += 1;
                    self.refresh_canvas();
                }
                Err(error) => {
                    self.tools.status = format!("Not sampled over the whole image: {error}");
                }
            }
        }
        // A layered stretch's white measured from the whole store since the
        // scenes were built: they are built again, with that white.
        if let Some(store) = &self.base_bands.store {
            let measured = store.highlights_measured();
            if measured != self.whites_measured {
                self.whites_measured = measured;
                self.refresh_canvas();
            }
        }
        let mut finished = false;
        let mut running = Vec::new();
        for task in std::mem::take(&mut self.derive_tasks) {
            let done = task.done.lock().expect("derived plane").take();
            match done {
                None => running.push(task),
                Some(Ok(plane)) => {
                    self.derived.retain(|known| known.key != plane.key);
                    self.derived.push(Arc::new(plane));
                    finished = true;
                }
                Some(Err(error)) => {
                    self.tools.status = format!("{} stopped: {error}", task.describe());
                    self.tools.derive_failed.push((task.key.clone(), error));
                }
            }
        }
        self.derive_tasks = running;
        // A stopped task's outcome is of no use; its slot is free once it
        // has ended.
        self.tools
            .derive_stopping
            .retain(|task| task.done.lock().expect("derived plane").is_none());
        let Some(store) = self.base_bands.store.clone() else {
            if finished {
                self.show_derived();
            }
            return;
        };
        self.derived_unshown |= finished;
        let listed = self.scene_planes();
        let missing = listed.missing.clone();
        // Scenes being built may read planes the scenes drawn now do not,
        // so nothing is dropped or stopped until the canvas has the scenes
        // of the latest request.
        let settled = !listed.versions.is_empty()
            && listed
                .versions
                .iter()
                .all(|version| *version == self.scene_version);
        // The pictures sampled for the output stretches and the histogram
        // read planes too.
        let judged = settled && self.derived.iter().any(|plane| worked_out_here(&plane.key));
        let mut read: Vec<crate::derived::DerivedKey> = if judged {
            listed.read.clone()
        } else {
            Vec::new()
        };
        if settled {
            let now = std::time::Instant::now();
            for key in listed.read.iter().chain(&missing) {
                match self.plane_reads.iter_mut().find(|(known, _)| known == key) {
                    Some((_, at)) => *at = now,
                    None => self.plane_reads.push((key.clone(), now)),
                }
            }
            // Planes read a moment ago stay a while, so a row selected
            // again soon does not wait for them.
            if judged {
                let held: Vec<_> = self
                    .derived
                    .iter()
                    .map(|plane| (&plane.key, plane.bytes()))
                    .collect();
                read.extend(kept_unread(&held, &self.plane_reads, &read, &missing, now));
            }
            self.plane_reads.retain(|(key, _)| {
                read.contains(key)
                    || missing.contains(key)
                    || self.derived.iter().any(|plane| plane.key == *key)
            });
        }
        if settled {
            // A failed plane the scenes no longer ask for may be tried
            // again when they ask for it again.
            self.tools
                .derive_failed
                .retain(|(key, _)| missing.contains(key));
        }
        let plan = {
            let planes: Vec<_> = self.derived.iter().map(|plane| &plane.key).collect();
            let tasks: Vec<_> = self.derive_tasks.iter().map(|task| &task.key).collect();
            let failed: Vec<_> = self
                .tools
                .derive_failed
                .iter()
                .map(|(key, _)| key)
                .collect();
            plan_derived(&DerivedState {
                planes: &planes,
                tasks: &tasks,
                stopping: self.tools.derive_stopping.len(),
                failed: &failed,
                read: &read,
                missing: &missing,
                settled,
            })
        };
        for at in plan.stop_tasks.iter().rev() {
            let task = self.derive_tasks.remove(*at);
            task.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.tools.derive_stopping.push(task);
        }
        if !plan.drop_planes.is_empty() {
            for at in plan.drop_planes.iter().rev() {
                self.derived.remove(*at);
            }
            self.derived_unshown = true;
        }
        // The planes are shown together, once no task is under way and none
        // is about to start: each showing loads every tile again, and the
        // stars of red, green and blue shown one after another would draw
        // the stars in one color, then two, then three.
        if self.derived_unshown && self.derive_tasks.is_empty() && plan.start.is_empty() {
            self.derived_unshown = false;
            self.show_derived();
        }
        for key in plan.start {
            let reads = key
                .bands
                .iter()
                .zip(&key.states)
                .map(|(band, state)| self.base_bands.band_read(*band, *state))
                .collect::<Vec<_>>();
            // Kept beside the picture's tool results, by the store's key.
            let kept = self.store_path().and_then(|path| {
                psf_studio_scene::derived::kept_path(
                    &psf_studio_scene::late_tools::folder(path),
                    &self.late_store_key(path),
                    &key,
                    &reads,
                )
            });
            self.derive_tasks.push(crate::derived::DeriveTask::start(
                store.clone(),
                key,
                reads,
                kept,
                self.canvas.read(|shared| shared.tick_wake.clone()),
            ));
        }
    }

    /// The status line, as the window shows it.
    pub(super) fn status_line(&self) -> &str {
        &self.tools.status
    }

    /// The planes the canvas's scenes wait for and read, with those its
    /// probes read, as the scene worker last listed them.
    pub(super) fn scene_planes(&self) -> Arc<ScenePlanes> {
        self.scene_planes.clone()
    }

    /// Whether a plane the scenes wait for failed to be worked out, so
    /// nothing is working it out.
    pub(super) fn derive_failed(&self, key: &crate::derived::DerivedKey) -> bool {
        self.tools
            .derive_failed
            .iter()
            .any(|(failed, _)| failed == key)
    }

    /// Draws the store with the planes worked out from it, which load again
    /// tile by tile.
    pub(super) fn show_derived_planes(&mut self) {
        self.show_derived();
    }

    /// Draws the store with the planes worked out from it, which load again
    /// tile by tile.
    fn show_derived(&mut self) {
        let Some(store) = self.base_bands.store.clone() else {
            return;
        };
        self.band_info = Arc::new(self.base_bands.with_derived(&self.derived));
        let source = Arc::new(crate::derived::DerivedSource {
            store,
            planes: self.derived.clone(),
        });
        // A plane removed from the middle renumbers the planes after it, so
        // the canvas draws from the new source only with scenes built for
        // it: those of the version the refresh below sends, or later.
        let first_version = self.scene_version + 1;
        self.canvas.read_mut(|shared| {
            shared.held_sources.push((
                first_version,
                super::HeldSource {
                    source,
                    inputs: Arc::new(self.band_info.gpu_inputs()),
                },
            ))
        });
        self.refresh_canvas();
    }

    /// Whether a run is in hand.
    pub(super) fn is_running(&self) -> bool {
        self.tools.run.is_some()
    }

    /// How far the run in hand has got: what it is doing, the share of
    /// that done when the run reports one, and the time since it started.
    /// With no run, the same of an export, of a store being opened, or of
    /// a plane being worked out.
    /// A tool's progress is a line such as
    /// `ha: RC-Astro StarXTerminator (40%)`.
    pub(super) fn run_progress(&self) -> Option<(String, Option<f32>, std::time::Duration)> {
        let Some(run) = self.tools.run.as_ref() else {
            // An export is shown as a run is: its file, the share of the
            // picture rendered, and the time since it started.
            if let Some(export) = self.export.as_ref().filter(|export| !export.ended()) {
                let name = export
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Some((
                    format!("Exporting {name}"),
                    Some(export.share().clamp(0.0, 1.0)),
                    export.elapsed(),
                ));
            }
            if let Some(task) = &self.store_opening {
                return Some((
                    "Opening the store".to_string(),
                    None,
                    task.started.elapsed(),
                ));
            }
            if let Some(task) = &self.whole_samples {
                return Some((
                    "Sampling each band over the whole image".to_string(),
                    None,
                    task.started.elapsed(),
                ));
            }
            // A plane being worked out from the whole image.
            let task = self.derive_tasks.first()?;
            let what = match self.derive_tasks.len() {
                1 => task.describe().to_string(),
                more => format!("{} and {} more", task.describe(), more - 1),
            };
            return Some((what, Some(task.share()), task.started.elapsed()));
        };
        let run = run.lock().expect("tool run");
        let line = run.line.trim();
        let share = line
            .strip_suffix("%)")
            .and_then(|head| head.rsplit_once(" ("))
            .and_then(|(what, percent)| Some((what, percent.trim().parse::<f32>().ok()?)));
        let (what, share) = match share {
            Some((what, percent)) => (what.to_string(), Some((percent / 100.0).clamp(0.0, 1.0))),
            None => (line.to_string(), None),
        };
        Some((what, share, run.started.elapsed()))
    }

    /// What the run in hand, or the last one, said.
    pub(super) fn run_status(&self) -> &str {
        &self.tools.status
    }

    /// The tools on this computer.
    pub(super) fn tool_host(&self) -> Arc<LocalHost> {
        self.tools.host.clone()
    }

    /// What the control socket's `tools` answers: each tool as the Tools
    /// controls list it, with why it cannot run when it cannot, whether
    /// the list has been read yet, and where rc-astro was found. The
    /// control socket is on macOS only.
    pub(super) fn control_tools(&self) -> serde_json::Value {
        let tools: Vec<serde_json::Value> = self
            .tools
            .tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "key": tool.key,
                    "category": tool.category,
                    "name": tool.name,
                    "settings": tool
                        .schema
                        .as_ref()
                        .map(|schema| schema.parameters.len()),
                    "unavailable": tool.unavailable,
                })
            })
            .collect();
        serde_json::json!({
            "listed": !tools.is_empty(),
            "rc_astro": self.tools.host.rc_astro(),
            "tools": tools,
        })
    }

    /// Whether a new run may start; when it may not, the top bar says why.
    pub(super) fn may_start_run(&mut self) -> bool {
        if self.tools.quitting {
            return false;
        }
        if self.tools.run.is_some() {
            self.tools.status =
                "Not started: a run is under way. Stop it, or wait for it to end.".to_string();
            return false;
        }
        true
    }

    /// Starts `job` on a thread of its own as the run in hand: it shows on
    /// the progress line, and Stop stops it. With `opens`, the job prepares
    /// a picture, and its store and document are opened when it ends;
    /// without, the store is not opened again. Returns whether the job
    /// started: none starts while a run is under way.
    pub(super) fn start_job(
        &mut self,
        opens: Option<(PathBuf, PathBuf)>,
        job: impl FnOnce(&Arc<Mutex<Run>>) -> Result<(), String> + Send + 'static,
    ) -> bool {
        let late = opens.is_none();
        self.start_run_of(opens, late, job)
    }

    /// [`Self::start_job`], saying whether the job leaves the store as it
    /// is (`late`), as tool steps on a layer or the picture do. A job that
    /// prepares the open picture's store again opens nothing and is not
    /// late: the store is drawn again when it ends.
    fn start_run_of(
        &mut self,
        opens: Option<(PathBuf, PathBuf)>,
        late: bool,
        job: impl FnOnce(&Arc<Mutex<Run>>) -> Result<(), String> + Send + 'static,
    ) -> bool {
        if !self.may_start_run() {
            return false;
        }
        let run = Arc::new(Mutex::new(Run {
            line: "Starting…".to_string(),
            done: None,
            late,
            opens,
            chains: None,
            stopped: false,
            started: std::time::Instant::now(),
            store: self.tools.store.clone(),
        }));
        self.tools.run = Some(run.clone());
        std::thread::spawn(move || {
            // A job that panics ends with an error, so the run ends and the
            // next one can start.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&run)))
                .unwrap_or_else(|panic| {
                    let reason = panic
                        .downcast_ref::<&str>()
                        .map(|text| text.to_string())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "it stopped unexpectedly".to_string());
                    Err(format!("it failed: {reason}"))
                });
            let stopped = is_stopped(&run);
            run.lock().expect("tool run").done = Some(if stopped {
                Err(psf_studio_core::tools::host::STOPPED.to_string())
            } else {
                outcome
            });
        });
        true
    }

    pub(super) fn follow_tools(&mut self) {
        if let Some(listed) = self.tools.listing.lock().expect("tool listing").take() {
            match listed {
                Ok(tools) => self.tools.tools = tools,
                Err(error) => self.tools.status = format!("The tools were not listed: {error}"),
            }
        }
        let Some(run) = self.tools.run.clone() else {
            // A run asked for during the last one starts once the store
            // that run prepared is open; then the tool steps on layers and
            // the picture run on it.
            if self.tools.queued && self.store_opening.is_none() {
                self.tools.queued = false;
                self.run_tools();
            } else if self.tools.late_after && self.store_opening.is_none() {
                self.tools.late_after = false;
                self.run_late_tools();
            }
            return;
        };
        let (line, done, opens, chains, late, ran_on) = {
            let mut run = run.lock().expect("tool run");
            (
                run.line.clone(),
                run.done.take(),
                run.opens.clone(),
                run.chains.clone(),
                run.late,
                run.store.clone(),
            )
        };
        self.tools.status = line;
        match done {
            None => {}
            // Tool steps on a layer or the picture leave the store as it
            // is: their results are read as they are found.
            Some(Ok(())) if late => {
                self.tools.run = None;
                if ran_on.is_some() && ran_on == self.tools.store {
                    self.tools.status = "The tools ran. The canvas shows their result.".to_string();
                    self.follow_late();
                } else {
                    self.tools.queued = false;
                    self.tools.late_after = false;
                    self.tools.status =
                        "The tools ran on the picture open before this one.".to_string();
                }
            }
            Some(Ok(())) => {
                self.tools.run = None;
                match opens {
                    Some((store, document)) => self.show_picture(store, document),
                    // The store the run prepared is drawn again only while
                    // its picture is the one open, and no other is opening.
                    None if ran_on.is_some()
                        && ran_on == self.tools.store
                        && self.store_opening.is_none() =>
                    {
                        self.tools.status =
                            "The tools ran. The canvas shows their result.".to_string();
                        // The store holds the tools the run was given, not
                        // any changed while it ran.
                        self.reload_store(chains);
                    }
                    None => {
                        self.tools.queued = false;
                        self.tools.late_after = false;
                        self.tools.status =
                            "The tools ran on the picture open before this one.".to_string();
                    }
                }
            }
            Some(Err(error)) => {
                self.tools.run = None;
                self.tools.queued = false;
                self.tools.late_after = false;
                // A stopped run leaves the store it was writing behind.
                if error == psf_studio_core::tools::host::STOPPED
                    && let Some(store) = store_written(opens.as_ref(), late, ran_on.as_ref())
                {
                    remove_partial_stores(&store);
                }
                self.tools.status = format!("Not finished: {error}");
            }
        }
    }

    /// Shows a picture a run prepared: its document, then its store, once
    /// the store is open.
    pub(super) fn show_picture(&mut self, store: PathBuf, document: PathBuf) {
        let opened = std::fs::read_to_string(&document)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                crate::studio_model::Document::from_json(&text).map_err(|error| error.to_string())
            });
        match opened {
            Ok(mut opened) => {
                super::adopt(&mut opened);
                self.open_store(store, Some((document, opened)), None)
            }
            Err(error) => {
                self.tools.status = format!("Not opened: the document could not be read ({error})");
            }
        }
    }

    /// Draws the store again from its file, after a run prepared it with
    /// the tools `ran`.
    fn reload_store(&mut self, ran: Option<serde_json::Value>) {
        if let Some(path) = self.tools.store.clone() {
            self.open_store(path, None, ran);
        }
    }

    /// Opens the store at `path` on a thread of its own, with `document`
    /// to show with it. The canvas keeps the picture it shows until the
    /// store is open; an opening started later replaces this one.
    pub(super) fn open_store(
        &mut self,
        path: PathBuf,
        document: Option<(PathBuf, crate::studio_model::Document)>,
        ran: Option<serde_json::Value>,
    ) {
        // The picture on screen opened again, with its document as it is
        // shown: edits made while its store opens are kept.
        let shown = document.as_ref().is_some_and(|(document_path, opened)| {
            Some(document_path) == self.tools.document.as_ref()
                && Some(&path) == self.tools.store.as_ref()
                && opened.to_json() == self.document.to_json()
        });
        let mut opening = StoreOpening::start(path, document, ran);
        opening.shown = shown;
        self.store_opening = Some(opening);
    }

    /// Shows the store the opening task opened, once it is open.
    pub(super) fn follow_store_opening(&mut self) {
        let opened = self
            .store_opening
            .as_ref()
            .and_then(|task| task.done.lock().expect("store opening").take());
        let Some(opened) = opened else {
            return;
        };
        let task = self.store_opening.take().expect("an opening");
        if super::timing() {
            eprintln!(
                "store: opened in {:.1} ms off the UI thread",
                task.started.elapsed().as_secs_f64() * 1e3
            );
        }
        // A store that cannot be opened leaves the picture on screen as it
        // was.
        let (source, bands) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                self.tools.status = format!("Not opened: the store could not be read ({error})");
                return;
            }
        };
        let Some((document_path, document)) = task.document else {
            self.show_source(source, bands, task.ran);
            return;
        };
        // The picture on screen keeps its last edits.
        self.save_document();
        let opened = PictureId {
            store: Some(task.path.clone()),
            document: Some(document_path.clone()),
        };
        // The picture on screen, opened again with the document it showed:
        // the edits made while its store opened are kept, and Undo still
        // reaches back past them.
        if task.shown && opened == self.picture_id() {
            self.tools.status = String::new();
            self.show_source(source, bands, None);
            self.fit_new_picture();
            return;
        }
        // Work started for the picture before does not carry over to this
        // one: an export, the editor's file, and a run asked for next.
        if opened != self.picture_id() {
            self.forget_picture_work();
            // The list of MCP edits is of the picture before. A picture
            // that is prepared again keeps its list.
            self.mcp_feed.clear();
            // Highlights point at the picture before.
            self.highlights.clear();
            self.highlight_from = None;
            self.highlight_edge = None;
        }
        self.document = document;
        self.document_is_saved();
        self.tools.store = Some(task.path);
        self.tools.document = Some(document_path);
        self.tools.status = String::new();
        self.selected = crate::studio_model::Row::Final;
        self.pins.clear();
        self.open_menu = None;
        self.stroke = None;
        self.drag = None;
        self.alone = false;
        self.mask_shown = false;
        // Undo goes back no further than the document as it opened, with
        // the inputs the store brings, which `show_source` takes in.
        self.history.reset(self.document.to_json());
        self.show_source(source, bands, None);
        // The edits of earlier sessions, kept beside the document.
        self.restore_history();
        self.restore_snapshots();
        self.fit_new_picture();
        // A picture that starts with its stars apart, as one of red, green
        // and blue with narrowband lines does, has them separated as it
        // opens: Studio's change, which Undo does not take back.
        self.studio_change(Self::separate_stars_never_separated);
    }

    /// Fits the picture just opened to its pane, now and again once the
    /// canvas has drawn with the picture's size and the pane's: a picture
    /// opened while Setup or another page covers the canvas would
    /// otherwise keep the place of the picture before it.
    fn fit_new_picture(&mut self) {
        self.canvas.edit(|canvas| {
            canvas.fit();
            canvas.fitted = false;
        });
    }

    /// Forgets the work started for the picture open before another: a
    /// run asked for next, the tool steps to run after the store opens,
    /// the editor's file being read, and the export, which writes its file
    /// but records nothing in the new picture.
    fn forget_picture_work(&mut self) {
        self.tools.queued = false;
        self.tools.late_after = false;
        self.forget_file_layer_work();
    }

    /// Draws a store's tiles from now on.
    /// `ran` is the tools a run that just prepared the store was given.
    fn show_source(
        &mut self,
        source: Arc<dyn psf_studio_render::TileSource>,
        bands: crate::store_tiles::Bands,
        ran: Option<serde_json::Value>,
    ) {
        let pyramid = source.pyramid();
        self.note_opening();
        self.band_info = Arc::new(bands);
        self.base_bands = self.band_info.clone();
        let bands = self.base_bands.clone();
        self.measure_noise(&bands);
        // A picture that keeps the trimmed crop, on a store prepared
        // before that crop was recorded: it is measured as the store is
        // shown. Choosing Trimmed measures it, so this is a store that
        // was fetched or prepared elsewhere.
        if self.document.crop == crate::studio_model::CropRecord::Trimmed {
            self.measure_trimmed_crop_now();
        }
        // Planes of the store before are of no use now, the tools' results
        // among them: they are read again for this store.
        self.late = super::late_tools::Late::default();
        for task in std::mem::take(&mut self.derive_tasks) {
            task.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.tools.derive_stopping.push(task);
        }
        self.derived.clear();
        self.file_layer_planes_dropped();
        self.tools.derive_failed.clear();
        self.analysed.clear();
        self.bands_generation += 1;
        self.start_whole_samples();
        self.source_generation += 1;
        self.levels = pyramid.levels;
        {
            let mut shared = self.canvas.0 .0.lock().expect("canvas state");
            shared.canvas.document_size = (pyramid.width, pyramid.height);
            shared.canvas.band_count = self.band_info.len();
            shared.canvas.inputs = Arc::new(self.band_info.gpu_inputs());
            shared.new_source = Some(source);
            // Sources with planes of the store before are not drawn.
            shared.held_sources.clear();
        }
        // The inputs the store brings, such as the stars a run took out,
        // are Studio's change, not an edit for Undo to take back.
        self.studio_change(Self::take_in_new_inputs);
        self.studio_change(Self::take_in_stack_notes);
        self.studio_change(Self::take_in_saturated_stars);
        self.tools_are_prepared(ran);
        self.refresh_canvas();
    }

    /// Shows the stars the run that prepared the store measured as
    /// saturated, each input's as its mask of saturated stars under Masks,
    /// where a person can paint stars in or out of it.
    pub(super) fn take_in_saturated_stars(&mut self) {
        let Some(store) = self.tools.store.clone() else {
            return;
        };
        let measured = psf_studio_core::prepare::read_saturated_stars(&store);
        self.document.show_saturated_stars(&measured);
    }

    /// Names each of a channel's several stacks for the exposure length of
    /// its frames, as the picture's sources folder records them:
    /// "Ha 300 s" where the stack read "Ha 2". A picture whose folder has
    /// no list of stacks keeps the names it has. See
    /// [`psf_studio_core::prepare::stack_notes`].
    pub(super) fn take_in_stack_notes(&mut self) {
        let Some(store) = self.tools.store.clone() else {
            return;
        };
        let folder = psf_studio_core::tools::host::sources_folder(&store);
        if let Some(notes) = psf_studio_core::prepare::stack_notes(&folder, self.document.comet_set)
        {
            self.document.set_stack_notes(notes);
        }
    }

    /// Gives the document the inputs the store has that it lacks; see
    /// [`take_in_inputs`].
    pub(super) fn take_in_new_inputs(&mut self) {
        take_in_inputs(&mut self.document, &self.band_info.names);
    }

    // ---- the controls ---------------------------------------------------

    /// An input's tools: one choice per kind of tool, each chosen tool's
    /// settings, and the button that runs them.
    pub(super) fn tools_block(&self, channel: &str, cx: &mut Context<Self>) -> gpui::Div {
        let label = self.document.input_label(channel);
        let chain = self.shown_chain(channel);
        let chosen: Vec<&str> = chain.iter().map(Self::provider_of).collect();
        let mut block = super::widgets::column();
        let _ = label;
        if let Some(why) = self.cannot_run() {
            block = block.child(Self::note(why));
        } else if self.tools.tools.is_empty() {
            block = block.child(Self::note("Looking for the tools this computer has…"));
        }
        let kind = self.selected_tool_kind();
        for (at, (category, title)) in CATEGORIES
            .iter()
            .enumerate()
            .filter(|(_, (category, _))| kind.is_none_or(|kind| kind == *category))
        {
            let offered: Vec<&ToolInfo> = self
                .tools
                .tools
                .iter()
                .filter(|tool| tool.category == *category)
                .collect();
            if offered.is_empty() {
                continue;
            }
            let none_chosen = !offered
                .iter()
                .any(|tool| chosen.contains(&tool.key.as_str()));
            let mut picks = vec![{
                let channel = channel.to_string();
                Self::pick("None", ("tool-none", at), none_chosen, cx, move |this| {
                    this.set_tool(&channel, category, None)
                })
            }];
            let mut problems = Vec::new();
            for (index, tool) in offered.iter().enumerate() {
                let on = chosen.contains(&tool.key.as_str());
                if let Some(why) = &tool.unavailable {
                    problems.push(format!("{}: {why}", tool.name));
                    continue;
                }
                let (channel, key) = (channel.to_string(), tool.key.clone());
                picks.push(Self::pick(
                    tool.name.clone(),
                    ("tool", at * 1000 + index),
                    on,
                    cx,
                    move |this| this.set_tool(&channel, category, Some(&key)),
                ));
            }
            block = block
                .child(Self::field(
                    *title,
                    self.menu(format!("tool-{channel}-{category}"), "None", picks, cx),
                ))
                // Why a tool is not in the menu is help, except a tool that
                // Settings installs: that is said outright, with the way
                // there.
                .children(problems.iter().filter_map(|problem| {
                    if super::settings::settings_installs(problem) {
                        Some(Self::note(problem.clone()))
                    } else {
                        Self::help(problem.clone())
                    }
                }));
            if problems
                .iter()
                .any(|problem| super::settings::settings_installs(problem))
            {
                block = block.child(
                    Self::actions().child(Self::open_settings_button(("tool-settings", at), cx)),
                );
            }
            // Star removal runs on this input alone or on its color group.
            if *category == STARS
                && !none_chosen
                && let Some((_, inputs)) = self.group_of(channel)
            {
                let together = self.stars_together(channel).is_some();
                let group = inputs
                    .iter()
                    .map(|input| self.document.input_label(input))
                    .collect::<Vec<_>>()
                    .join(", ");
                let picks = vec![
                    {
                        let channel = channel.to_string();
                        Self::pick("This input", "stars-alone", !together, cx, move |this| {
                            this.set_stars_together(&channel, false)
                        })
                    },
                    {
                        let channel = channel.to_string();
                        Self::pick(
                            format!("{group} together"),
                            "stars-together",
                            together,
                            cx,
                            move |this| this.set_stars_together(&channel, true),
                        )
                    },
                ];
                block = block
                    .child(Self::field(
                        "Run on",
                        self.menu(format!("stars-on-{channel}"), "This input", picks, cx),
                    ))
                    .children(Self::help(
                        "On this input alone, after its own tools, or on the group's registered inputs combined into one color image, as PSF Guard's color tools run.",
                    ));
            }
            if *category == STARS && !none_chosen {
                block = block.children(Self::help(
                    "The stars it removes are kept, linear, as an input of their own, such as Ha stars, for a stars layer to add back.",
                ));
            }
        }
        // The chosen tools' settings.
        for (index, (provider, setting, value)) in
            self.tool_settings(channel).into_iter().enumerate()
        {
            let tool = self
                .tools
                .tools
                .iter()
                .find(|tool| tool.key == provider)
                .map_or(provider.clone(), |tool| tool.name.clone());
            // The tool's name goes before its first setting.
            let first = index == 0
                || self
                    .tool_settings(channel)
                    .get(index - 1)
                    .is_none_or(|(before, ..)| *before != provider);
            if first {
                block = block.child(Self::heading(tool));
                // BlurXTerminator can run twice, the second time on the
                // input shifted by half a tile, against the seams between
                // its tiles. Seiza's sharpen model blends its own tiles.
                let own = self.chain(channel);
                let step = own.iter().find(|step| Self::provider_of(step) == provider);
                let seams = self.is_of(&provider, "sharpen")
                    && psf_studio_core::tools::steps::is_rc_astro(&provider);
                if let Some(step) = step.filter(|_| seams) {
                    let on = crate::studio_model::shifted_pass(step);
                    let (channel, key) = (channel.to_string(), provider.clone());
                    block = block
                        .child(Self::field("Second pass, shifted", Self::on_off(("tool-shifted", index), on, cx, move |this, on| this.set_shifted_pass(&channel, &key, on))))
                        .children(Self::help(
                            "Runs the tool a second time on the input moved by half a tile, and averages the two, so the seams between BlurXTerminator's tiles fall in different places. On the Cat's Eye it took about 80% of the seams' pattern out. It doubles the tool's time.",
                        ));
                }
            }
            block = match setting.kind {
                SettingKind::Float { min, max, .. } => {
                    let now = value.as_f64().unwrap_or(min);
                    block.child(self.labelled_slider(
                        format!("{} {now:.2}", setting.label),
                        SliderId::ToolParam(index),
                        ((now - min) / (max - min).max(f64::EPSILON)) as f32,
                        cx,
                    ))
                }
                SettingKind::Int { min, max, .. } => {
                    let now = value.as_i64().unwrap_or(min);
                    block.child(self.labelled_slider(
                        format!("{} {now}", setting.label),
                        SliderId::ToolParam(index),
                        (now as f64 - min as f64) as f32
                            / (max as f64 - min as f64).max(1.0) as f32,
                        cx,
                    ))
                }
                SettingKind::Bool { .. } => {
                    let now = value.as_bool().unwrap_or(false);
                    let (channel, name) = (channel.to_string(), setting.name.clone());
                    block.child(Self::field(
                        setting.label.clone(),
                        Self::on_off(("tool-switch", index), now, cx, move |this, on| {
                            this.set_tool_value(&channel, &provider, &name, on.into())
                        }),
                    ))
                }
                SettingKind::Other => block,
            };
        }
        // A star removal that can keep parts apart from the stars.
        let separates = self.tool_settings(channel).iter().any(|(_, setting, _)| {
            crate::studio_model::Made::PARTS
                .iter()
                .any(|made| setting.name == crate::studio_model::separate_setting(*made))
        });
        if separates {
            block = block.children(Self::help(
                "Each part you separate is an input of its own, such as Ha halos, with a layer that adds it back.",
            ));
        }
        // Running them.
        let running = self.tools.run.is_some();
        let changed = !self.inputs_to_run().is_empty();
        if self.cannot_run().is_none() {
            let label = match (running, self.tools.queued) {
                (false, false) => "Run tools",
                (false, true) => "Runs once the picture is open",
                (true, false) => "Run again after this run",
                (true, true) => "Runs again after this run",
            };
            block = block
                .child(Self::actions().child(Self::act(
                    label,
                    "tools-run",
                    self.tools.queued,
                    cx,
                    |this| this.run_tools(),
                )))
                .children(Self::help(
                    "Runs every input's tools and prepares the store again. A tool that ran with these settings before is not run again. During a run, it runs once more when the run ends, with the steps as they are then.",
                ));
            let automatic = self.auto_run.on;
            block = block
                .child(Self::field(
                    "Runs",
                    Self::choice_row()
                        .child(Self::act(
                            "Automatically",
                            "tools-run-automatic",
                            automatic,
                            cx,
                            |this| this.auto_run.on = true,
                        ))
                        .child(Self::act(
                            "When I click",
                            "tools-run-manual",
                            !automatic,
                            cx,
                            |this| this.auto_run.on = false,
                        )),
                ))
                .children(Self::help(
                    "Automatically: the tools run a moment after a change that needs them, such as a tool's setting or how the stars are stretched. A run you stop, or one that fails, is not started again until the tools change; Run tools starts it.",
                ));
            if changed && !running {
                let needed = self.run_needed();
                let waits = !automatic || self.auto_run.gave_up(needed);
                block = block.child(div().text_xs().child(if automatic && needed.is_none() {
                    "No layer uses the inputs whose tools changed, so they have not run: a run prepares every input again. Run tools runs them now, and they run when a layer uses one."
                } else if waits {
                    "The store was prepared with other tools. Run tools to update the picture."
                } else if self.editing_by_hand() {
                    "The store was prepared with other tools. The tools run when you finish with the brush or select another row."
                } else {
                    "The store was prepared with other tools. They run in a moment."
                }));
            }
        }
        if !self.tools.status.is_empty() {
            block = block.child(div().text_xs().child(self.tools.status.clone()));
        }
        block
    }
}

/// A tool setting's value at a slider's position, from 0 to 1. A switch
/// has none.
fn slider_value(setting: &Setting, position: f32) -> Option<serde_json::Value> {
    Some(match setting.kind {
        SettingKind::Float { min, max, .. } => {
            // Two decimals are as fine as the tools' own sliders.
            let value = min + (max - min) * f64::from(position);
            ((value * 100.0).round() / 100.0).into()
        }
        SettingKind::Int { min, max, .. } => {
            ((min as f64 + (max as f64 - min as f64) * f64::from(position)).round() as i64).into()
        }
        SettingKind::Bool { .. } | SettingKind::Other => return None,
    })
}

/// Sets the line a run shows.
/// Whether a person stopped the run.
pub(super) fn is_stopped(run: &Arc<Mutex<Run>>) -> bool {
    run.lock().map_or(true, |run| run.stopped)
}

pub(super) fn set_line(run: &Arc<Mutex<Run>>, line: &str) {
    run.lock().expect("tool run").line = line.to_string();
}

impl Studio {
    /// A new tool step of one kind for a layer or the picture, with the
    /// first tool of that kind this computer has that runs after the
    /// stretch.
    pub(super) fn new_tool_step(&self, operation: &str) -> StepRecord {
        let category = match operation {
            flow_operations::SHARPENING => "sharpen",
            flow_operations::NOISE_REDUCTION => "denoise",
            _ => STARS,
        };
        let fallback = match category {
            "sharpen" => "bxt",
            "denoise" => "nxt",
            _ => "sxt",
        };
        let provider = self
            .tools
            .tools
            .iter()
            .find(|tool| {
                tool.category == category
                    && tool.unavailable.is_none()
                    && !psf_studio_core::tools::steps::before_stretch_only(&tool.key)
            })
            .map_or(fallback.to_string(), |tool| tool.key.clone());
        crate::studio_model::tool_step(serde_json::json!({ "provider": provider }))
    }

    /// A menu of the three kinds of tool, which adds one with `add`.
    pub(super) fn tool_menu(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        add: impl Fn(&mut Self, StepRecord) + Clone + 'static,
    ) -> gpui::Div {
        let picks = Self::tool_picks(id, cx, add);
        self.menu(id, label, picks, cx)
    }

    /// The three kinds of tool as a menu's choices; each adds one with
    /// `add`.
    pub(super) fn tool_picks(
        id: &'static str,
        cx: &mut Context<Self>,
        add: impl Fn(&mut Self, StepRecord) + Clone + 'static,
    ) -> Vec<super::widgets::Pick> {
        [
            flow_operations::SHARPENING,
            flow_operations::NOISE_REDUCTION,
            flow_operations::STAR_REMOVAL,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, operation)| {
            let add = add.clone();
            Self::pick(operation, (id, index), false, cx, move |this| {
                let step = this.new_tool_step(operation);
                add(this, step);
            })
        })
        .collect()
    }

    /// The controls of a tool step on a layer or the picture: its tool and
    /// settings, whether it has run for the document as it is, and for a
    /// star removal whether its stars go back right after it. `on` is what
    /// it runs on, in words.
    pub(super) fn late_tool_block(
        &self,
        step: &StepRecord,
        on: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = step.id;
        let tool = crate::studio_model::tool_of(step)
            .cloned()
            .unwrap_or_default();
        let provider = Self::provider_of(&tool).to_string();
        let operation = step.kind.name();
        let category = match operation {
            flow_operations::SHARPENING => "sharpen",
            flow_operations::NOISE_REDUCTION => "denoise",
            flow_operations::STAR_REMOVAL => STARS,
            _ => "",
        };
        let mut block = super::widgets::column();
        if let Some(why) = self.cannot_run() {
            block = block.child(Self::note(why));
        }
        // The tool: any of this kind this computer has that runs after
        // the stretch.
        let before_stretch_only = psf_studio_core::tools::steps::before_stretch_only;
        let picks: Vec<_> = self
            .tools
            .tools
            .iter()
            .filter(|offered| {
                offered.category == category
                    && offered.unavailable.is_none()
                    && !before_stretch_only(&offered.key)
            })
            .enumerate()
            .map(|(index, offered)| {
                let key = offered.key.clone();
                Self::pick(
                    offered.name.clone(),
                    ("late-tool", index),
                    offered.key == provider,
                    cx,
                    move |this| {
                        let Some((_, step)) = this.document.step(id) else {
                            return;
                        };
                        let mut tool = crate::studio_model::tool_of(step)
                            .cloned()
                            .unwrap_or_default();
                        if tool["provider"] != key.as_str() {
                            tool["provider"] = key.clone().into();
                            tool["parameters"] = serde_json::json!({});
                            // The second, shifted pass is BlurXTerminator's:
                            // another tool has no control to turn it off.
                            if !psf_studio_core::tools::steps::is_rc_astro(&key)
                                && let Some(settings) = tool.as_object_mut()
                            {
                                settings.remove(crate::studio_model::SHIFTED_PASS_KEY);
                            }
                            this.document.set_step_settings(id, tool);
                        }
                    },
                )
            })
            .collect();
        let shown_name = self
            .tools
            .tools
            .iter()
            .find(|offered| offered.key == provider)
            .map_or(provider.clone(), |offered| offered.name.clone());
        block = block.child(Self::field(
            operation.to_string(),
            self.menu(format!("late-tool-{id}"), &shown_name, picks, cx),
        ));
        // A tool of this kind that cannot run here is not in the menu: why
        // not is under it.
        for missing in self.tools.tools.iter().filter(|offered| {
            offered.category == category
                && offered.key != provider
                && !before_stretch_only(&offered.key)
        }) {
            if let Some(why) = &missing.unavailable {
                block = block.child(Self::note(why.clone()));
            }
        }
        // A step saved with a tool for linear images does not run here.
        if before_stretch_only(&provider) {
            block = block.child(Self::note(
                psf_studio_scene::late_tools::BEFORE_STRETCH_ONLY,
            ));
        }
        block = block.child(Self::note(if self.late.has(id) {
            format!("Drawn from its result: the tool ran on {on} as the steps before it leave it.")
        } else {
            format!(
                "Not run for these edits. Run tools renders {on} at full resolution as the steps before it leave it, runs the tool on it, and draws the result here."
            )
        }));
        // Its settings.
        let toggle = |name: String, now: bool| {
            move |this: &mut Self| {
                let Some((_, step)) = this.document.step(id) else {
                    return;
                };
                let mut tool = crate::studio_model::tool_of(step)
                    .cloned()
                    .unwrap_or_default();
                if !tool["parameters"].is_object() {
                    tool["parameters"] = serde_json::json!({});
                }
                tool["parameters"][name.as_str()] = (!now).into();
                this.document.set_step_settings(id, tool);
            }
        };
        for (index, (_, setting, value)) in self
            .settings_of_tool(&tool, false)
            .into_iter()
            .take(MAX_TOOL_SETTINGS)
            .enumerate()
        {
            block = match setting.kind {
                SettingKind::Float { min, max, .. } => {
                    let now = value.as_f64().unwrap_or(min);
                    block.child(self.labelled_slider(
                        format!("{} {now:.2}", setting.label),
                        SliderId::ToolParam(index),
                        ((now - min) / (max - min).max(f64::EPSILON)) as f32,
                        cx,
                    ))
                }
                SettingKind::Int { min, max, .. } => {
                    let now = value.as_i64().unwrap_or(min);
                    block.child(self.labelled_slider(
                        format!("{} {now}", setting.label),
                        SliderId::ToolParam(index),
                        (now as f64 - min as f64) as f32
                            / (max as f64 - min as f64).max(1.0) as f32,
                        cx,
                    ))
                }
                SettingKind::Bool { .. } => {
                    let now = value.as_bool().unwrap_or(false);
                    block.child(Self::field(
                        setting.label.clone(),
                        Self::act(
                            if now { "On" } else { "Off" },
                            ("late-switch", index),
                            now,
                            cx,
                            toggle(setting.name.clone(), now),
                        ),
                    ))
                }
                SettingKind::Other => block,
            };
        }
        let flag = |key: &'static str, now: bool| {
            move |this: &mut Self| {
                let Some((_, step)) = this.document.step(id) else {
                    return;
                };
                let mut tool = crate::studio_model::tool_of(step)
                    .cloned()
                    .unwrap_or_default();
                tool[key] = (!now).into();
                this.document.set_step_settings(id, tool);
            }
        };
        // BlurXTerminator's seams: Seiza's sharpen model has none.
        if category == "sharpen" && psf_studio_core::tools::steps::is_rc_astro(&provider) {
            let on = crate::studio_model::shifted_pass(&tool);
            block = block
                .child(Self::field("Second pass, shifted", Self::act(
                    if on { "On" } else { "Off" },
                    "late-shifted",
                    on,
                    cx,
                    flag(crate::studio_model::SHIFTED_PASS_KEY, on),
                )))
                .children(Self::help(
                    "Runs the tool a second time on the image moved, and averages the two, so the seams between BlurXTerminator's tiles fall in different places. Studio measures how far apart the seams are from the two passes, and when the move was not half that, runs once more moved by half of it.",
                ));
        }
        // A tool layer's stars are a layer of their own, which is shown,
        // faded or moved as any layer is.
        let stars_layer = self.document.layer_of_adjustment(id).is_some();
        if category == STARS && stars_layer {
            block = block.children(Self::help(
                "The stars it takes out are the layer Stars it took out, screened over the picture. Hide, fade or move that layer to change where they go back.",
            ));
        }
        if category == STARS && !stars_layer {
            let shown = super::late_tools::stars_shown(step);
            block = block
                .child(Self::heading("Stars"))
                .child(Self::act(
                    if shown {
                        "Added back after this step"
                    } else {
                        "Left out"
                    },
                    "late-stars",
                    shown,
                    cx,
                    flag(crate::studio_model::STARS_SHOWN_KEY, shown),
                ))
                .children(Self::help(
                    "The stars it takes out are kept beside its result, and screened back over it right after this step, so the steps after it work on the picture with its stars. Left out, the picture stays starless from here on.",
                ));
        }
        if self.cannot_run().is_none() {
            let running = self.is_running();
            block = block.child(Self::actions().child(Self::act(
                if running { "Running…" } else { "Run tools" },
                "late-run",
                running,
                cx,
                |this| this.run_tools(),
            )));
        }
        block
    }
}

/// Whether a store opening at `path`, with the document at `document` or
/// with the document shown, is the picture `shown`.
fn opens_same_picture(
    path: &std::path::Path,
    document: Option<&PathBuf>,
    shown: &PictureId,
) -> bool {
    shown.store.as_deref() == Some(path)
        && document.is_none_or(|document| shown.document.as_ref() == Some(document))
}

/// The store a run writes: the one it prepares a picture in, or the store
/// of the picture it ran on. A run of tool steps on a layer or the picture
/// writes none.
fn store_written(
    opens: Option<&(PathBuf, PathBuf)>,
    late: bool,
    ran_on: Option<&PathBuf>,
) -> Option<PathBuf> {
    match opens {
        Some((store, _)) => Some(store.clone()),
        None if late => None,
        None => ran_on.cloned(),
    }
}

/// Removes the partial files a stopped run left beside a store: a store
/// `picture.pgtiles` is written to `picture.partial-<id>` and renamed when
/// it is complete.
fn remove_partial_stores(store: &std::path::Path) {
    let (Some(folder), Some(name)) = (store.parent(), store.file_stem()) else {
        return;
    };
    let prefix = format!("{}.partial-", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What opening a store gives: the canvas's tile source and its bands.
type Opened = Result<
    (
        Arc<dyn psf_studio_render::TileSource>,
        crate::store_tiles::Bands,
    ),
    String,
>;

/// A store being opened and analysed on a thread of its own.
pub(super) struct StoreOpening {
    path: PathBuf,
    /// The document to show with the store, and where it is saved.
    document: Option<(PathBuf, crate::studio_model::Document)>,
    /// The tools the run that prepared the store was given.
    ran: Option<serde_json::Value>,
    /// Whether `document` is the picture on screen as it was shown when the
    /// opening started, so the document on screen is kept when it opens.
    shown: bool,
    done: Arc<Mutex<Option<Opened>>>,
    started: std::time::Instant,
}

impl StoreOpening {
    fn start(
        path: PathBuf,
        document: Option<(PathBuf, crate::studio_model::Document)>,
        ran: Option<serde_json::Value>,
    ) -> Self {
        let done = Arc::new(Mutex::new(None));
        let (result, at) = (done.clone(), path.clone());
        std::thread::Builder::new()
            .name("open store".into())
            .spawn(move || {
                let opened =
                    crate::store_tiles::source(Some(&at), super::settings::photometry_source());
                *result.lock().expect("store opening") = Some(opened);
            })
            .expect("spawning a task");
        Self {
            path,
            document,
            ran,
            shown: false,
            done,
            started: std::time::Instant::now(),
        }
    }
}

/// Whether a plane is worked out here from the store by a task, as opposed
/// to read from a file an editor or a tool wrote, which other code keeps.
fn worked_out_here(key: &crate::derived::DerivedKey) -> bool {
    !matches!(
        key.kind,
        crate::derived::DerivedKind::File { .. } | crate::derived::DerivedKind::Tool { .. }
    )
}

/// The planes no scene reads that are kept anyway, read most recently
/// first: each read in the last [`KEEP_UNREAD_FOR`], together taking no
/// more than [`KEEP_UNREAD_BYTES`]. `held` is each plane worked out and
/// its size, `reads` when each plane was last read, and `read` and
/// `missing` the planes the scenes read and wait for.
fn kept_unread(
    held: &[(&crate::derived::DerivedKey, usize)],
    reads: &[(crate::derived::DerivedKey, std::time::Instant)],
    read: &[crate::derived::DerivedKey],
    missing: &[crate::derived::DerivedKey],
    now: std::time::Instant,
) -> Vec<crate::derived::DerivedKey> {
    let mut unread: Vec<_> = held
        .iter()
        .filter(|(key, _)| worked_out_here(key) && !read.contains(key) && !missing.contains(key))
        .filter_map(|(key, bytes)| {
            let (_, at) = reads.iter().find(|(known, _)| known == *key)?;
            (now.saturating_duration_since(*at) <= KEEP_UNREAD_FOR).then_some((*key, *bytes, *at))
        })
        .collect();
    unread.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
    let mut total = 0;
    let mut kept = Vec::new();
    for (key, bytes, _) in unread {
        total += bytes;
        if total > KEEP_UNREAD_BYTES {
            break;
        }
        kept.push(key.clone());
    }
    kept
}

/// The planes worked out from the whole image and their tasks, as
/// [`plan_derived`] reads them.
struct DerivedState<'a> {
    /// The planes the canvas has.
    planes: &'a [&'a crate::derived::DerivedKey],
    /// The planes being worked out.
    tasks: &'a [&'a crate::derived::DerivedKey],
    /// How many stopped tasks have not ended yet: each still reads the
    /// store, so each keeps a slot.
    stopping: usize,
    /// The planes whose task failed.
    failed: &'a [&'a crate::derived::DerivedKey],
    /// The planes the scenes keep, done or not: those they draw from, and
    /// those their layers looked for, which a tool's result may cover.
    read: &'a [crate::derived::DerivedKey],
    /// The planes the scenes wait for.
    missing: &'a [crate::derived::DerivedKey],
    /// Whether the scenes drawn are the latest: until they are, nothing is
    /// dropped or stopped.
    settled: bool,
}

/// What to do with the planes worked out from the whole image.
#[derive(Debug, Default, PartialEq)]
struct DerivedPlan {
    /// The places, in order, of the planes no scene reads, to drop.
    drop_planes: Vec<usize>,
    /// The places, in order, of the tasks for planes no scene waits for, to
    /// stop.
    stop_tasks: Vec<usize>,
    /// The planes to start working out, in the order the scenes wait for
    /// them, as many as the free slots allow.
    start: Vec<crate::derived::DerivedKey>,
}

/// Plans the planes worked out from the whole image: drops those no scene
/// reads, stops the tasks for those no scene waits for, and starts tasks
/// for those the scenes wait for that are neither done, under way, nor
/// failed, up to [`DERIVE_SLOTS`] tasks at once, stopped tasks that have
/// not ended among them. Planes read from a file are left alone.
fn plan_derived(state: &DerivedState) -> DerivedPlan {
    let mut plan = DerivedPlan::default();
    if state.settled {
        plan.drop_planes = state
            .planes
            .iter()
            .enumerate()
            .filter(|(_, key)| {
                worked_out_here(key) && !state.read.contains(key) && !state.missing.contains(key)
            })
            .map(|(at, _)| at)
            .collect();
        plan.stop_tasks = state
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, key)| !state.missing.contains(key))
            .map(|(at, _)| at)
            .collect();
    }
    // A task stopped now keeps reading until it notices, so it keeps its
    // slot, as the tasks stopped before that have not ended do.
    let mut running = state.tasks.len() + state.stopping;
    for key in state.missing {
        if running >= DERIVE_SLOTS {
            break;
        }
        let known = state.planes.contains(&key)
            || state.tasks.contains(&key)
            || state.failed.contains(&key)
            || plan.start.contains(key);
        if known || !worked_out_here(key) {
            continue;
        }
        plan.start.push(key.clone());
        running += 1;
    }
    plan
}

/// `prepared`, a record of the steps a store was prepared with, with each
/// of `channels` that is a stack marked as read with its empty edges as
/// sky, so it compares as changed with the document
/// ([`changed_inputs`]).
fn marked_as_read_with_edges(
    mut prepared: serde_json::Value,
    channels: &[String],
) -> serde_json::Value {
    let mark = serde_json::json!({
        "operation": flow_operations::CHANNEL_STACK,
        "settings": "read before empty edges were left out",
    });
    for channel in channels.iter().filter(|channel| channel.is_stack()) {
        let mut program = match prepared.get(channel) {
            Some(serde_json::Value::Array(program)) => program.clone(),
            _ => Vec::new(),
        };
        if program.first() != Some(&mark) {
            program.insert(0, mark.clone());
        }
        prepared[channel] = serde_json::Value::Array(program);
    }
    prepared
}

/// The entry of a store's record of its steps that holds what color
/// calibration was asked to do ([`crate::studio_model::calibration_settings`]).
const CALIBRATION_KEY: &str = "calibration";

/// One number of [`ColorContinuum`], as its slider shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ContinuumSetting {
    /// In percent.
    Strength,
    /// In percent.
    CoreStrength,
    Edge,
}

impl ContinuumSetting {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Strength => "Strength %",
            Self::CoreStrength => "Core strength %",
            Self::Edge => "Color cutoff",
        }
    }

    pub(super) fn range(self) -> [f64; 2] {
        match self {
            Self::Strength | Self::CoreStrength => {
                ColorContinuum::STRENGTHS.map(|strength| strength * 100.0)
            }
            Self::Edge => ColorContinuum::EDGES,
        }
    }

    pub(super) fn get(self, color: &ColorContinuum) -> f64 {
        match self {
            Self::Strength => color.strength * 100.0,
            Self::CoreStrength => color.core_strength * 100.0,
            Self::Edge => color.edge,
        }
    }

    /// Sets the number, within its range and to a whole step.
    pub(super) fn set(self, color: &mut ColorContinuum, value: f64) {
        let [low, high] = self.range();
        let value = value.clamp(low, high).round();
        match self {
            Self::Strength => color.strength = value / 100.0,
            Self::CoreStrength => color.core_strength = value / 100.0,
            Self::Edge => color.edge = value,
        }
    }
}

/// Which of `channels` have Linear steps in `now` other than those in
/// `prepared`, both as [`Studio::all_chains`] lists them: by input,
/// continuum subtraction, which counts for each line, and color
/// calibration, which counts for red, green and blue.
fn changed_inputs(
    prepared: &serde_json::Value,
    now: &serde_json::Value,
    channels: &[String],
) -> Vec<String> {
    let (Some(prepared), Some(now)) = (prepared.as_object(), now.as_object()) else {
        return Vec::new();
    };
    // An input with no steps has no entry, an empty list or null alike: a
    // stars input a run added has none, as the store it came from.
    let empty = |value: Option<&serde_json::Value>| match value {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Array(steps)) => steps.is_empty(),
        Some(_) => false,
    };
    let lines = ["sii", "ha", "oiii"];
    let mut changed: Vec<&str> = Vec::new();
    // The inputs whose own Linear steps changed.
    let mut own: Vec<&str> = Vec::new();
    for key in now.keys().chain(prepared.keys()) {
        let (now, prepared) = (now.get(key), prepared.get(key));
        if key == "format" || now == prepared || (empty(now) && empty(prepared)) {
            continue;
        }
        if key == "continuum" {
            changed.extend(lines);
        } else if key == CALIBRATION_KEY {
            // Calibration balances red, green and blue, and the lines
            // when either side asks for them too.
            changed.extend(["red", "green", "blue"]);
            let lines_asked = |value: Option<&serde_json::Value>| {
                value.is_some_and(|value| match value["narrowband_filters"].as_str() {
                    Some(filters) => filters != "none",
                    None => value["narrowband"] == true,
                })
            };
            if lines_asked(now) || lines_asked(prepared) {
                changed.extend(lines);
            }
        } else {
            changed.push(key);
            own.push(key);
        }
    }
    // A sum is made from each input it adds after that input's steps, so
    // a change to the steps of one of them changes the sum. Continuum
    // subtraction and calibration leave what the sum adds as it was.
    let of_changed_line = |channel: &String| {
        channel.is_sum()
            && crate::studio_model::sum_inputs(channel, channels)
                .is_some_and(|lines| lines.iter().any(|line| own.contains(&line.as_str())))
    };
    channels
        .iter()
        .filter(|channel| changed.contains(&channel.as_str()) || of_changed_line(channel))
        .cloned()
        .collect()
}

/// Gives `document` an input for each of `names` it lacks, such as the
/// stars a star removal took out, and a layer for new stars to show them.
/// The stars go on top with the screen blend, which puts stars back onto a
/// starless picture, and are stretched as their input is. A part the
/// removal kept apart from the stars, such as their halos, gets a layer
/// the same way, in the color its input is shown in. When several inputs
/// bring a part of one kind, their layers go in a group named for the
/// kind, such as Halos.
///
/// A channel a layer already reads gets no other layer. Nor do new stars
/// when the picture already has a stars layer: its parts, such as RGB
/// stars, say which stars it shows, and more would add the stars twice. A
/// sum of lines is shown by the part that added it. A
/// line with its continuum subtracted is an input to add to a part, with no
/// layer of its own.
fn take_in_inputs(document: &mut crate::studio_model::Document, names: &[String]) {
    let known = document.channels();
    let read: Vec<String> = document
        .layers()
        .iter()
        .filter_map(|layer| match &layer.source {
            LayerSource::Band { band } => Some(band.clone()),
            _ => None,
        })
        .collect();
    let shows_stars = read.iter().any(|band| band.is_stars());
    let new: Vec<&String> = names.iter().filter(|name| !known.contains(name)).collect();
    // The parts of one kind that several inputs bring go in a group
    // together, so a removal of three inputs adds three groups and not
    // nine layers.
    let part_of = |name: &str| {
        name.made()
            .map(|(_, made)| made)
            .filter(|_| name.is_star_part())
    };
    let brought = |made| {
        new.iter()
            .filter(|name| part_of(name) == Some(made) && !read.contains(name))
            .count()
    };
    for name in new.iter().copied() {
        let source = operation(flow_operations::CHANNEL_STACK, Accepts::Linear).for_band(name);
        let _ = document.insert_step(StageKind::Sources, usize::MAX, source);
        let stars = name.is_stars();
        if name.is_line() || name.is_sum() || read.contains(name) || (stars && shows_stars) {
            continue;
        }
        let mut layer = LayerRecord::new(
            &document.input_label(name),
            LayerSource::Band { band: name.clone() },
        );
        layer.blend = BlendMode::Screen;
        // A part kept apart from the stars, such as the halos, takes the
        // color its input is shown in, so the picture reads as it did
        // with the part still in the input. Stars are white.
        let shown_in = name.is_star_part().then(|| {
            document
                .layers()
                .iter()
                .find_map(|other| match &other.source {
                    LayerSource::Band { band } if band == name.stack() => other.color,
                    _ => None,
                })
        });
        layer.color = Some(shown_in.flatten().unwrap_or([1.0; 3]));
        // The group the part joins: one the picture has for its kind, or
        // a new one when the run brings the kind for several inputs. Its
        // members add up, and the group is screened over the picture.
        let group = part_of(name).and_then(|made| {
            part_group(document, made).or_else(|| {
                (brought(made) > 1).then(|| document.add_group(made.title(), BlendMode::Screen))
            })
        });
        if group.is_some() {
            layer.blend = BlendMode::Add;
        }
        let id = layer.id;
        let _ = document.insert_layer(usize::MAX, layer);
        // A group's members are directly beneath it, so the group's own
        // place is the top of its members.
        if let Some(group) = group
            && let Some(at) = document.layers().iter().position(|layer| layer.id == group)
        {
            document.place_layer(id, at, Some(group));
        }
    }
}

/// The group, in no other group, whose layers all show parts of the kind
/// `made` that star removals kept apart from the stars: the group new
/// parts of that kind join.
fn part_group(
    document: &crate::studio_model::Document,
    made: crate::studio_model::Made,
) -> Option<uuid::Uuid> {
    document
        .layers()
        .iter()
        .filter(|layer| layer.source == LayerSource::Group && layer.group.is_none())
        .find(|group| {
            let mut members = document.group_members(group.id).peekable();
            members.peek().is_some()
                && members.all(|member| {
                    matches!(&member.source, LayerSource::Band { band }
                        if band.made().is_some_and(|(_, kind)| kind == made))
                })
        })
        .map(|group| group.id)
}

/// The inputs a layer that shows `band` takes its light from, which are
/// the inputs a tool runs on: a layer of stars, or of a part a star removal
/// kept apart from them, shows the input they came from, a line with its
/// continuum subtracted shows its line, and a sum shows each input it adds.
/// Any other input is itself.
fn stacks_shown(band: &str, channels: &[String]) -> Vec<String> {
    if let Some(lines) = crate::studio_model::sum_inputs(band, channels) {
        return lines;
    }
    if band.is_sum() {
        return Vec::new();
    }
    let input = band
        .taken_out_of()
        .or_else(|| band.line_of())
        .unwrap_or(band);
    vec![input.to_string()]
}

/// Whether an opening picture's stars are separated for it: its layers
/// show stars the store does not have, and no input it shows has a star
/// removal yet.
fn stars_await_separation(stars_missing: bool, any_removal: bool) -> bool {
    stars_missing && !any_removal
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each continuum slider sets its own number, in percent for the
    /// strengths, and no value it can be given is refused by the run.
    #[test]
    fn a_continuum_slider_stays_within_what_a_run_takes() {
        for setting in [
            ContinuumSetting::Strength,
            ContinuumSetting::CoreStrength,
            ContinuumSetting::Edge,
        ] {
            let [low, high] = setting.range();
            for (value, kept) in [(low - 9.0, low), (high + 9.0, high), (42.3, 42.3)] {
                let mut color = ColorContinuum::default();
                setting.set(&mut color, value);
                assert_eq!(color.validate(), Ok(()), "{setting:?} {value}");
                let kept = kept.clamp(low, high).round();
                assert!(
                    (setting.get(&color) - kept).abs() < 1e-9,
                    "{setting:?} {value}"
                );
            }
        }
    }

    /// A plane no scene reads stays while it was read recently and the
    /// planes kept fit in memory, the most recently read first.
    #[test]
    fn planes_read_a_moment_ago_are_kept_for_a_while() {
        let now = std::time::Instant::now();
        let ago = |seconds| now - std::time::Duration::from_secs(seconds);
        let (shown, recent, older, stale, waited) = (
            stars_at(100),
            stars_at(200),
            stars_at(300),
            stars_at(400),
            stars_at(500),
        );
        let reads = vec![
            (shown.clone(), now),
            (recent.clone(), ago(5)),
            (older.clone(), ago(60)),
            (stale.clone(), ago(3600)),
        ];
        let small = 1 << 20;
        let held = [
            (&shown, small),
            (&recent, small),
            (&older, small),
            (&stale, small),
            (&waited, small),
        ];
        let read = [shown.clone()];
        let missing = [waited.clone()];
        assert_eq!(
            kept_unread(&held, &reads, &read, &missing, now),
            [recent.clone(), older.clone()]
        );
        // Over the budget, the plane read longest ago goes first.
        let large = KEEP_UNREAD_BYTES / 2 + 1;
        let held = [(&recent, large), (&older, large)];
        assert_eq!(kept_unread(&held, &reads, &read, &missing, now), [recent]);
    }

    /// Stars are separated as a picture opens only the first time: once an
    /// input has a star removal, opening the picture starts nothing, even
    /// while its stars have not been made yet.
    #[test]
    fn a_picture_s_stars_are_separated_as_it_opens_only_the_first_time() {
        // A layer shows the stacks its input comes from: star removal goes
        // on those, never on a sum of lines or on a subtracted line.
        let channels: Vec<String> = ["ha", "oiii", "ha@sum", "ha@line", "red@stars"]
            .map(String::from)
            .to_vec();
        assert_eq!(stacks_shown("ha@sum", &channels), ["ha", "oiii"]);
        assert_eq!(stacks_shown("ha@line", &channels), ["ha"]);
        assert_eq!(stacks_shown("red@stars", &channels), ["red"]);
        assert_eq!(stacks_shown("oiii", &channels), ["oiii"]);
        assert!(stacks_shown("ha@sum", &["ha@sum".to_string()]).is_empty());
        assert!(stars_await_separation(true, false));
        assert!(!stars_await_separation(true, true));
        assert!(!stars_await_separation(false, false));
    }

    #[test]
    fn a_source_with_renumbered_planes_waits_for_its_scenes() {
        use super::super::take_held;
        // Sources held for scenes of versions 4 and 6.
        let mut held = vec![(4, "planes a, c"), (6, "planes c")];
        // Scenes of version 3 read the numbering drawn now.
        assert_eq!(take_held(&mut held, 3), None);
        assert_eq!(held.len(), 2);
        // Scenes of version 4 take the first source.
        assert_eq!(take_held(&mut held, 4), Some("planes a, c"));
        assert_eq!(held, [(6, "planes c")]);
        // Scenes of version 7 take the newest, and nothing older is left.
        let mut held = vec![(4, "planes a, c"), (6, "planes c")];
        assert_eq!(take_held(&mut held, 7), Some("planes c"));
        assert!(held.is_empty());
    }

    #[test]
    fn tools_run_while_the_picture_shown_opens_again() {
        let shown = PictureId {
            store: Some(PathBuf::from("/pictures/m31.pgtiles")),
            document: Some(PathBuf::from("/pictures/m31.json")),
        };
        // The store opening again after a run, with the document shown.
        assert!(opens_same_picture(
            std::path::Path::new("/pictures/m31.pgtiles"),
            None,
            &shown
        ));
        assert!(opens_same_picture(
            std::path::Path::new("/pictures/m31.pgtiles"),
            Some(&PathBuf::from("/pictures/m31.json")),
            &shown
        ));
        // Another picture, or another document on the same store.
        assert!(!opens_same_picture(
            std::path::Path::new("/pictures/m42.pgtiles"),
            None,
            &shown
        ));
        assert!(!opens_same_picture(
            std::path::Path::new("/pictures/m31.pgtiles"),
            Some(&PathBuf::from("/pictures/m31 copy.json")),
            &shown
        ));
        assert!(!opens_same_picture(
            std::path::Path::new("/pictures/m31.pgtiles"),
            None,
            &PictureId::default()
        ));
    }

    #[test]
    fn a_run_stopped_by_quitting_leaves_no_partial_store() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        let prepared = folder.path().join("prepared.pgtiles");
        let document = folder.path().join("prepared.json");
        // A run that prepares a picture writes the picture's store; a run
        // of the tools writes the store of the picture it ran on; a run of
        // tool steps on a layer writes none.
        let opens = (prepared.clone(), document);
        assert_eq!(
            store_written(Some(&opens), false, Some(&store)),
            Some(prepared)
        );
        assert_eq!(
            store_written(None, false, Some(&store)),
            Some(store.clone())
        );
        assert_eq!(store_written(None, true, Some(&store)), None);
        std::fs::write(&store, b"store").unwrap();
        std::fs::write(folder.path().join("picture.partial-1a2b"), b"half").unwrap();
        std::fs::write(folder.path().join("other.partial-1a2b"), b"other").unwrap();
        remove_partial_stores(&store);
        let mut left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["other.partial-1a2b", "picture.pgtiles"]);
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn layer_bands(document: &crate::studio_model::Document) -> Vec<String> {
        document
            .layers()
            .iter()
            .filter_map(|layer| match &layer.source {
                LayerSource::Band { band } => Some(band.clone()),
                _ => None,
            })
            .collect()
    }

    fn stars_at(amount_milli: u32) -> crate::derived::DerivedKey {
        crate::derived::DerivedKey {
            kind: crate::derived::DerivedKind::StretchedStars {
                pick: 0,
                amount_milli,
                preserve_milli: 0,
                keep_color: false,
                reduced_milli: 0,
                hdr: None,
                under_white: false,
            },
            bands: vec![0, 1, 2],
            states: Vec::new(),
            range: (0.0, 1.0),
        }
    }

    #[test]
    fn planes_no_scene_reads_go_and_their_tasks_stop() {
        let edited = crate::derived::DerivedKey {
            kind: crate::derived::DerivedKind::File {
                layer: uuid::Uuid::nil(),
                channel: 0,
            },
            bands: Vec::new(),
            states: Vec::new(),
            range: (0.0, 1.0),
        };
        // A star stretch dragged from 100 to 400 thousandths: the planes
        // of 100 and 200 are done, 300 is under way, and the scenes now
        // read 400 alone.
        let (done_100, done_200, running_300, wanted_400) =
            (stars_at(100), stars_at(200), stars_at(300), stars_at(400));
        let planes = [&done_100, &edited, &done_200];
        let tasks = [&running_300];
        let state = DerivedState {
            planes: &planes,
            tasks: &tasks,
            stopping: 0,
            failed: &[],
            read: std::slice::from_ref(&wanted_400),
            missing: std::slice::from_ref(&wanted_400),
            settled: true,
        };
        assert_eq!(
            plan_derived(&state),
            DerivedPlan {
                // The edited file's plane is the editor's to keep.
                drop_planes: vec![0, 2],
                stop_tasks: vec![0],
                start: vec![wanted_400.clone()],
            }
        );
        // While new scenes are built, nothing goes and nothing stops; the
        // slots stay full.
        let building = DerivedState {
            settled: false,
            ..state
        };
        let tasks = [&running_300, &done_100, &done_200];
        let full = DerivedState {
            tasks: &tasks,
            ..building
        };
        assert_eq!(plan_derived(&building).drop_planes, Vec::<usize>::new());
        assert_eq!(plan_derived(&building).start, vec![wanted_400.clone()]);
        assert_eq!(plan_derived(&full), DerivedPlan::default());
        // A plane a scene reads stays.
        let planes = [&wanted_400];
        let kept = DerivedState {
            planes: &planes,
            tasks: &[],
            stopping: 0,
            failed: &[],
            read: std::slice::from_ref(&wanted_400),
            missing: &[],
            settled: true,
        };
        assert_eq!(plan_derived(&kept), DerivedPlan::default());
        // Every slot holds a task no scene waits for: they stop, and keep
        // their slots until they end, so nothing starts yet.
        let tasks = [&done_100, &done_200, &running_300];
        let both_stop = DerivedState {
            planes: &[],
            tasks: &tasks,
            stopping: 0,
            failed: &[],
            read: std::slice::from_ref(&wanted_400),
            missing: std::slice::from_ref(&wanted_400),
            settled: true,
        };
        assert_eq!(
            plan_derived(&both_stop),
            DerivedPlan {
                drop_planes: Vec::new(),
                stop_tasks: vec![0, 1, 2],
                start: Vec::new(),
            }
        );
        let winding_down = DerivedState {
            tasks: &[],
            stopping: DERIVE_SLOTS,
            ..both_stop
        };
        assert!(plan_derived(&winding_down).start.is_empty());
        let one_ended = DerivedState {
            stopping: DERIVE_SLOTS - 1,
            ..winding_down
        };
        assert_eq!(plan_derived(&one_ended).start, vec![wanted_400.clone()]);
    }

    /// Follows the planes of `document` over a store of `inputs` as
    /// [`Studio::follow_derived`] does, with every task done by the next
    /// round, until a round plans nothing. The tool step `tool` has no
    /// result at first; once the plan is at rest its result is read, as
    /// after a run, and the rounds go on. Returns the star planes worked
    /// out before the result was read, those worked out after it, and the
    /// planes kept at the end.
    fn planes_settled(
        document: &crate::studio_model::Document,
        inputs: &[String],
        tool: uuid::Uuid,
    ) -> (usize, usize, Vec<crate::derived::DerivedKey>) {
        use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
        let mut base = crate::store_tiles::Bands::default();
        base.names = inputs.to_vec();
        base.tile_band = (0..inputs.len()).collect();
        base.steps = vec![Vec::new(); inputs.len()];
        let plane =
            |key: DerivedKey| Arc::new(DerivedPlane::of_samples(key, 4, 4, vec![0.5; 16], 1));
        let mut planes: Vec<Arc<DerivedPlane>> = Vec::new();
        let (mut before, mut after) = (0, 0);
        let mut ran = false;
        for _ in 0..24 {
            let bands = base.with_derived(&planes);
            let (scene, _) = super::super::panes::scene(
                document,
                &bands,
                &crate::studio_model::Place::Final.view(),
                0,
                None,
                &mut crate::output_stretch::ResolvedChains::default(),
                &[],
            );
            let mut missing: Vec<DerivedKey> = Vec::new();
            for key in scene.missing_planes() {
                if !missing.contains(&key) {
                    missing.push(key);
                }
            }
            let read = scene.planes_read();
            let keys: Vec<&DerivedKey> = planes.iter().map(|plane| &plane.key).collect();
            let plan = plan_derived(&DerivedState {
                planes: &keys,
                tasks: &[],
                stopping: 0,
                failed: &[],
                read: &read,
                missing: &missing,
                settled: true,
            });
            if plan == DerivedPlan::default() {
                if ran {
                    let kept = planes.iter().map(|plane| plane.key.clone()).collect();
                    return (before, after, kept);
                }
                // The tool runs, and its result is read from its file.
                ran = true;
                planes.extend((0..3).map(|channel| {
                    plane(DerivedKey {
                        kind: DerivedKind::Tool {
                            step: tool,
                            channel,
                            stars: false,
                        },
                        bands: Vec::new(),
                        states: Vec::new(),
                        range: (0.0, 1.0),
                    })
                }));
                continue;
            }
            for at in plan.drop_planes.iter().rev() {
                planes.remove(*at);
            }
            for key in plan.start {
                if ran {
                    after += 1;
                } else {
                    before += 1;
                }
                planes.push(plane(key));
            }
        }
        panic!(
            "the planes never settle: {before} worked out before the tool's result was read, \
             {after} after it"
        );
    }

    #[test]
    fn star_planes_settle_under_a_tool_result_that_covers_them() {
        use crate::studio_model::{flow_operations, tool_step, StageKind, StepKind, StepRecord};
        let inputs = names(&[
            "red",
            "green",
            "blue",
            "red@stars",
            "green@stars",
            "blue@stars",
        ]);
        let with_stars = || {
            let mut document = super::super::panes::flow_document(&inputs);
            let stretched = document
                .stage(StageKind::Stretch)
                .steps
                .iter()
                .any(|step| step.enabled && step.kind.name() == flow_operations::STAR_STRETCH);
            if !stretched {
                let mut star_stretch = StepRecord::new(StepKind::Operation {
                    operation: flow_operations::STAR_STRETCH.to_string(),
                    accepts: crate::image_steps::Accepts::Either,
                    settings: crate::studio_model::starting_settings(flow_operations::STAR_STRETCH),
                });
                star_stretch.band = Some("rgb@stars".to_string());
                document
                    .insert_step(StageKind::Stretch, usize::MAX, star_stretch)
                    .unwrap();
            }
            document
        };
        let sharpen = || tool_step(serde_json::json!({ "provider": "sharpen-model" }));
        let is_stars = |key: &crate::derived::DerivedKey| {
            matches!(key.kind, crate::derived::DerivedKind::StretchedStars { .. })
        };

        // A sharpen tool as a Finish step: its result holds every layer.
        let mut document = with_stars();
        let tool = sharpen();
        let tool_id = tool.id;
        document.add_picture_step(tool);
        let (before, after, kept) = planes_settled(&document, &inputs, tool_id);
        // The picture has stars under the star stretch.
        assert_eq!(before, 3, "the stars of red, green and blue, stretched");
        // The result read, the stars are not stretched again, and their
        // planes stay for the tool's next run, which renders them.
        assert_eq!(after, 0);
        assert_eq!(kept.iter().filter(|key| is_stars(key)).count(), 3);

        // A sharpen tool as a layer at the top, in full: its result covers
        // every layer beneath it.
        let mut document = with_stars();
        let tool = sharpen();
        let tool_id = tool.id;
        document.add_picture_step(tool);
        let (before, after, kept) = planes_settled(&document, &inputs, tool_id);
        assert_eq!(before, 3);
        assert_eq!(after, 0);
        assert_eq!(kept.iter().filter(|key| is_stars(key)).count(), 3);

        // A sharpen tool as a stars layer's own step: its result takes the
        // place of that layer's stars.
        let mut document = with_stars();
        let stars_layer = document
            .layers()
            .iter()
            .find(
                |layer| matches!(&layer.source, LayerSource::Band { band } if band == "red@stars"),
            )
            .map(|layer| layer.id)
            .expect("a layer of the red stars");
        let tool = sharpen();
        let tool_id = tool.id;
        document.insert_layer_step(stars_layer, tool).unwrap();
        let (before, after, kept) = planes_settled(&document, &inputs, tool_id);
        assert_eq!(before, 3);
        assert_eq!(after, 0);
        assert_eq!(kept.iter().filter(|key| is_stars(key)).count(), 3);
    }

    #[test]
    fn a_plane_that_failed_is_not_worked_out_again() {
        let (failed, other) = (stars_at(100), stars_at(200));
        let missing = [failed.clone(), other.clone()];
        let state = DerivedState {
            planes: &[],
            tasks: &[],
            stopping: 0,
            failed: &[&failed],
            read: &missing,
            missing: &missing,
            settled: true,
        };
        assert_eq!(plan_derived(&state).start, vec![other]);
        // A plane read from a file is never worked out here.
        let tool = crate::derived::DerivedKey {
            kind: crate::derived::DerivedKind::Tool {
                step: uuid::Uuid::nil(),
                channel: 0,
                stars: false,
            },
            bands: Vec::new(),
            states: Vec::new(),
            range: (0.0, 1.0),
        };
        let missing = [tool];
        let from_file = DerivedState {
            failed: &[],
            read: &missing,
            missing: &missing,
            ..state
        };
        assert!(plan_derived(&from_file).start.is_empty());
    }

    /// A store prepared before empty edges were left out is marked so
    /// each stack compares as changed, once, and nothing else does.
    #[test]
    fn a_store_read_with_its_edges_as_sky_asks_for_a_run() {
        let channels = names(&["ha", "oiii", "ha@stars"]);
        let step = serde_json::json!({"operation": "Star removal", "settings": {}});
        let prepared = serde_json::json!({
            "format": 2, "ha": [step], "oiii": [], "ha@stars": [], "continuum": null,
        });
        let marked = marked_as_read_with_edges(prepared.clone(), &channels);
        assert_eq!(
            changed_inputs(&marked, &prepared, &channels),
            names(&["ha", "oiii"])
        );
        // The steps the store ran stay after the mark, and marking twice
        // adds nothing.
        assert_eq!(marked["ha"][1], step);
        assert_eq!(marked["ha@stars"], serde_json::json!([]));
        assert_eq!(marked_as_read_with_edges(marked.clone(), &channels), marked);
    }

    #[test]
    fn changed_steps_name_the_inputs_a_run_would_update() {
        let channels = names(&["ha", "oiii", "sii", "red"]);
        let sxt =
            serde_json::json!([{"operation": "Star removal", "settings": {"provider": "sxt"}}]);
        let prepared = serde_json::json!({
            "format": 2, "ha": [], "oiii": [], "sii": [], "red": [], "continuum": null,
        });
        assert!(changed_inputs(&prepared, &prepared, &channels).is_empty());
        let mut now = prepared.clone();
        now["oiii"] = sxt.clone();
        assert_eq!(changed_inputs(&prepared, &now, &channels), names(&["oiii"]));
        // A step taken away counts as a change too.
        assert_eq!(changed_inputs(&now, &prepared, &channels), names(&["oiii"]));
        // A stars input a run added, with no steps, is not a change.
        let mut with_stars = prepared.clone();
        with_stars["oiii@stars"] = serde_json::json!([]);
        let mut channels_with_stars = channels.clone();
        channels_with_stars.push("oiii@stars".to_string());
        assert!(changed_inputs(&prepared, &with_stars, &channels_with_stars).is_empty());
        // Continuum subtraction counts for each line.
        let mut now = prepared.clone();
        now["continuum"] = serde_json::json!({});
        assert_eq!(
            changed_inputs(&prepared, &now, &channels),
            names(&["ha", "oiii", "sii"])
        );
        // A sum of the lines is made from each line after its steps: a
        // step on a line counts for the sum, a new weight counts for the
        // sum alone, and continuum subtraction leaves the sum as it was.
        let mut with_sum = prepared.clone();
        with_sum["ha@sum"] = serde_json::json!([{ "operation": "Weighted sum" }]);
        let mut channels_with_sum = channels.clone();
        channels_with_sum.push("ha@sum".to_string());
        assert_eq!(
            changed_inputs(&prepared, &with_sum, &channels_with_sum),
            names(&["ha@sum"])
        );
        let mut now = with_sum.clone();
        now["oiii"] = serde_json::json!([{ "category": "denoise", "provider": "nxt" }]);
        assert_eq!(
            changed_inputs(&with_sum, &now, &channels_with_sum),
            names(&["oiii", "ha@sum"])
        );
        let mut now = with_sum.clone();
        now["continuum"] = serde_json::json!({});
        assert_eq!(
            changed_inputs(&with_sum, &now, &channels_with_sum),
            names(&["ha", "oiii", "sii"])
        );
    }

    /// Other filters or another sensor for color calibration count for
    /// red, green and blue, and for the lines too when either calibration
    /// calibrates them. A record from before calibration was recorded, with
    /// no entry, matches a document that asks for the default.
    #[test]
    fn a_calibration_change_names_the_inputs_it_balances() {
        let channels = names(&["red", "green", "blue", "ha"]);
        let prepared = serde_json::json!({
            "format": 2, "red": [], "green": [], "blue": [], "ha": [], "continuum": null,
        });
        let mut now = prepared.clone();
        now[CALIBRATION_KEY] = serde_json::Value::Null;
        assert!(changed_inputs(&prepared, &now, &channels).is_empty());
        now[CALIBRATION_KEY] = serde_json::json!({ "filters": "chroma", "narrowband": false });
        assert_eq!(
            changed_inputs(&prepared, &now, &channels),
            names(&["red", "green", "blue"])
        );
        now[CALIBRATION_KEY] = serde_json::json!({ "filters": "chroma", "narrowband": true });
        assert_eq!(
            changed_inputs(&prepared, &now, &channels),
            names(&["red", "green", "blue", "ha"])
        );
        now[CALIBRATION_KEY] = serde_json::json!("off");
        assert_eq!(
            changed_inputs(&prepared, &now, &channels),
            names(&["red", "green", "blue"])
        );
    }

    #[test]
    fn a_tool_chosen_for_an_input_is_a_step_of_its_own() {
        let inputs = names(&["ha", "oiii"]);
        let mut document = super::super::panes::flow_document(&inputs);
        let background = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .position(|step| step.kind.name() == flow_operations::BACKGROUND)
            .unwrap();
        let tool =
            crate::studio_model::tool_step(serde_json::json!({ "provider": "nxt" })).for_band("ha");
        let at = crate::studio_model::new_tool_step_index(
            &document,
            "ha",
            flow_operations::NOISE_REDUCTION,
        );
        assert_eq!(at, background);
        document.insert_step(StageKind::Linear, at, tool).unwrap();
        // The input's program lists the tool before the background.
        let program = crate::studio_model::input_program(&document, "ha");
        let operations: Vec<&str> = program
            .iter()
            .map(|step| step["operation"].as_str().unwrap())
            .collect();
        assert_eq!(operations, ["Noise reduction", "Background extraction"]);
    }

    #[test]
    fn new_stars_get_a_layer_only_when_the_picture_shows_none() {
        let inputs = names(&["ha", "oiii", "red", "green", "blue"]);
        let mut plain = super::super::panes::flow_document(&inputs);
        let before = layer_bands(&plain);
        take_in_inputs(&mut plain, &names(&["ha", "oiii", "ha@stars"]));
        assert!(plain.channels().contains(&"ha@stars".to_string()));
        assert_eq!(layer_bands(&plain).len(), before.len() + 1);
        assert!(layer_bands(&plain).contains(&"ha@stars".to_string()));

        // A picture whose RGB stars layers read red, green and blue stars
        // takes the new stars in as inputs, with no layer added.
        let mut with_stars = super::super::panes::flow_document(&inputs);
        for band in ["red@stars", "green@stars", "blue@stars"] {
            let layer = LayerRecord::new(
                &crate::studio_model::channel_label(band),
                LayerSource::Band {
                    band: band.to_string(),
                },
            );
            let _ = with_stars.insert_layer(usize::MAX, layer);
        }
        let before = layer_bands(&with_stars);
        let stars = names(&[
            "red@stars",
            "green@stars",
            "blue@stars",
            "ha@stars",
            "oiii@stars",
        ]);
        take_in_inputs(&mut with_stars, &stars);
        assert_eq!(layer_bands(&with_stars), before);
        for name in &stars {
            assert!(with_stars.channels().contains(name), "{name} is an input");
        }
    }

    /// A part a star removal kept apart from the stars gets a layer of its
    /// own, on top, in the color its input is shown in, and puts the light
    /// back with Screen. A picture that already shows stars still gets
    /// one: the part is not in its stars layers.
    #[test]
    fn a_part_kept_apart_from_the_stars_gets_a_layer_in_its_inputs_color() {
        let inputs = names(&["red", "green", "blue"]);
        let mut document = super::super::panes::flow_document(&inputs);
        let stars = LayerRecord::new(
            "R stars",
            LayerSource::Band {
                band: "red@stars".to_string(),
            },
        );
        let _ = document.insert_layer(usize::MAX, stars);
        let color_of = |document: &crate::studio_model::Document, band: &str| {
            document
                .layers()
                .iter()
                .find(
                    |layer| matches!(&layer.source, LayerSource::Band { band: own } if own == band),
                )
                .map(|layer| (layer.color, layer.blend))
        };
        let red = color_of(&document, "red").unwrap().0;
        let before = layer_bands(&document).len();
        take_in_inputs(
            &mut document,
            &names(&[
                "red",
                "green",
                "blue",
                "red@stars",
                "red@halos",
                "red@galaxies",
            ]),
        );
        assert_eq!(layer_bands(&document).len(), before + 2);
        for part in ["red@halos", "red@galaxies"] {
            assert!(document.channels().contains(&part.to_string()));
            assert_eq!(
                color_of(&document, part),
                Some((red, BlendMode::Screen)),
                "{part}"
            );
        }
        assert_eq!(document.layers().last().unwrap().name, "R galaxies");
        // One input's part is a layer in no group.
        assert!(part_group(&document, crate::studio_model::Made::Halos).is_none());
        // The halos of two more inputs go in a group named Halos, where
        // they add up, and the group is screened over the picture.
        let green = color_of(&document, "green").unwrap().0;
        take_in_inputs(&mut document, &names(&["green@halos", "blue@halos"]));
        let group = part_group(&document, crate::studio_model::Made::Halos).unwrap();
        let halos = document
            .layers()
            .iter()
            .find(|layer| layer.id == group)
            .unwrap();
        assert_eq!(
            (halos.name.as_str(), halos.blend),
            ("Halos", BlendMode::Screen)
        );
        let members: Vec<&str> = document
            .group_members(group)
            .map(|member| member.name.as_str())
            .collect();
        assert_eq!(members, ["G halos", "B halos"]);
        assert_eq!(
            color_of(&document, "green@halos"),
            Some((green, BlendMode::Add))
        );
        // A later run's halos of another input join that group.
        take_in_inputs(&mut document, &names(&["ha@halos"]));
        assert_eq!(document.group_members(group).count(), 3);
        // Taken in again, nothing is added.
        let once = layer_bands(&document);
        take_in_inputs(&mut document, &names(&["red@halos", "red@galaxies"]));
        assert_eq!(layer_bands(&document), once);
        // Its light comes from the input it was taken out of.
        assert_eq!(stacks_shown("red@halos", &document.channels()), ["red"]);
    }
}

/// The tools a store was prepared with, kept in a file beside it
/// (`picture.tools.json` beside `picture.pgtiles`) with the store's size
/// and modification time. A record of another version of the store, such
/// as one prepared outside Studio, is not read.
mod prepared_record {
    use std::path::{Path, PathBuf};

    fn path(store: &Path) -> PathBuf {
        store.with_extension("tools.json")
    }

    /// The store's size and modification time, in nanoseconds.
    fn version(store: &Path) -> Option<(u64, u128)> {
        let metadata = std::fs::metadata(store).ok()?;
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some((metadata.len(), modified))
    }

    pub(super) fn read(store: &Path) -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(path(store)).ok()?;
        let record: serde_json::Value = serde_json::from_str(&text).ok()?;
        let (size, modified) = version(store)?;
        let matches = record["size"].as_u64() == Some(size)
            && record["modified"].as_str() == Some(modified.to_string().as_str());
        matches.then(|| record["tools"].clone())
    }

    /// Writes the record next to the store, through a temporary file, so a
    /// record is whole or absent. A record that cannot be written is left
    /// out: the next session takes the document's tools as prepared.
    pub(super) fn write(store: &Path, tools: &serde_json::Value) {
        let Some((size, modified)) = version(store) else {
            return;
        };
        let record = serde_json::json!({
            "size": size,
            "modified": modified.to_string(),
            "tools": tools,
        });
        let target = path(store);
        let temporary = target.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&temporary, record.to_string()).is_ok()
            && std::fs::rename(&temporary, &target).is_err()
        {
            let _ = std::fs::remove_file(&temporary);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_record_is_read_only_for_the_store_it_was_written_for() {
            let folder = tempfile::tempdir().unwrap();
            let store = folder.path().join("picture.pgtiles");
            std::fs::write(&store, b"tiles").unwrap();
            let tools = serde_json::json!({"ha": [{"provider": "sxt", "parameters": {}}]});
            write(&store, &tools);
            assert!(folder.path().join("picture.tools.json").is_file());
            assert_eq!(read(&store), Some(tools));
            // The store prepared again, by Studio or another program.
            std::fs::write(&store, b"other tiles").unwrap();
            assert_eq!(read(&store), None);
        }
    }
}
