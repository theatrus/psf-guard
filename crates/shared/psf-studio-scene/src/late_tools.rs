//! Processing tools on a layer or on the picture: tool steps among a
//! layer's own steps and in the Finish stage.
//!
//! A tool step in the Linear stage runs on its input when the store is
//! prepared. One after it runs on what Studio draws there: the layer alone,
//! after its stretch and its own steps before the tool, or the picture
//! after the Finish steps before it. Run tools renders that image at full
//! resolution with Seiza's CPU render, runs the tool on it on this
//! computer, and keeps the result in a folder beside the store, named by
//! everything it depends on. The canvas then draws the result in place of
//! what came before the step, and a step whose result is missing or out of
//! date is listed as left out until the tools run again.
//!
//! The stars a star removal takes out of a layer or of the picture are
//! added back right after the step, screened over its result, unless the
//! step's `stars_shown` setting is false.

use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
use crate::studio_model::InputName;
use crate::studio_model::{
    flow_operations, is_tool_step, tool_of, Document, Place, StageKind, StepRecord, STARS_SHOWN_KEY,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// A tool step after the Linear stage.
#[derive(Clone, Debug)]
pub struct LateStep {
    pub id: Uuid,
    /// What the tool runs on.
    pub on: LateOn,
    pub enabled: bool,
    /// The tool: `{"provider": ..., "parameters": {...}}`.
    pub tool: Value,
    /// What the result depends on, as a name for its files: the versions
    /// of what renders the image the tool takes
    /// ([`crate::SCENE_VERSION`] and `seiza_compose::OUTPUT_VERSION`), the
    /// store's key, which says what the store was prepared from, the
    /// document up to the step, and the tool. The same on every computer
    /// that has the same build, store and document.
    pub identity: String,
    /// The identity as it was made from the store's whole key and every
    /// input's steps, before a tool on a layer of one channel went by that
    /// channel's key. A result under this name is of the same store,
    /// document and tool, so it is read as the step's own.
    pub identity_of_whole_store: String,
    /// The identity as it was made before the versions were part of it. A
    /// result under this name, or under one of the two names below, is of
    /// the same store, document and tool, and was made from an image
    /// rendered at [`EARLIER_VERSIONS`]. It is read only while those are
    /// the versions in force ([`found_result`]).
    pub identity_before_versions: String,
    /// The identity as it was made before the paths of file layers were
    /// left out of it: the same as [`Self::identity_before_versions`] for
    /// a document with no file layer that follows a file.
    pub identity_with_paths: String,
    /// The name PSF Studio gave the result's files before the identity was
    /// made from the store's key: it has the store file's size and
    /// modification time in the key's place. A result under this name is
    /// of the store file as it is now.
    pub earlier_identity: String,
    /// For a tool on a layer with no mask that is not clipped, its names
    /// from before the tool read the layer without the layer's mask,
    /// clipping, opacity and blend ([`tool_reads`]): the identity and the
    /// identity from the whole store, made from the document with all of
    /// the layer's record. A result under one of these was made from the
    /// same image. Empty for any other step.
    pub identities_with_layer_look: Vec<String>,
    /// The step in a few words, for messages: the tool, with the layer or
    /// the group it runs in when it is not the whole picture's, as in
    /// "Noise reduction on Ha".
    pub words: String,
}

/// What a late tool step runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LateOn {
    /// One layer alone: the step is that layer's own.
    Layer(Uuid),
    /// The layers beneath an adjustment layer that holds the step.
    Beneath(Uuid),
}

impl LateStep {
    pub fn removes_stars(&self) -> bool {
        crate::studio_model::tool_operation(self.tool["provider"].as_str().unwrap_or(""))
            == flow_operations::STAR_REMOVAL
    }

    pub fn shifted(&self) -> bool {
        crate::studio_model::shifted_pass(&self.tool)
    }
}

/// [`crate::SCENE_VERSION`] and `seiza_compose::OUTPUT_VERSION` as they
/// were while a result's name did not record them. Every result under such
/// a name was made from an image rendered at these versions.
pub const EARLIER_VERSIONS: (&str, &str) = ("1", "0.3.0");

/// The versions in force, as a result's name records them.
fn versions() -> String {
    versions_text(crate::SCENE_VERSION, seiza_compose::OUTPUT_VERSION)
}

fn versions_text(scene: &str, output: &str) -> String {
    format!("scene:{scene}|output:{output}")
}

/// What the name of a star removal's result ends with since its stars are
/// unscreened: see [`keep_unscreened_stars`].
const UNSCREENED_STARS: &str = "|stars:unscreened";

/// The folder a store's late tool results are kept in.
pub fn folder(store: &Path) -> PathBuf {
    store.with_extension("late")
}

pub fn result_path(store: &Path, identity: &str) -> PathBuf {
    folder(store).join(format!("{identity}.fits"))
}

pub fn stars_path(store: &Path, identity: &str) -> PathBuf {
    folder(store).join(format!("{identity}.stars.fits"))
}

/// The key the store was written with, which names what it was prepared
/// from: its stacks, the Linear steps that ran, color calibration and the
/// stretches kept in it. It does not change when the store file is copied
/// to another computer. Empty when the store cannot be opened.
fn store_key(store: &Path) -> String {
    crate::studio_model::TileStore::open(store)
        .map(|store| store.key().to_string())
        .unwrap_or_default()
}

/// The store file's size and modification time, which change when it is
/// prepared again: what a result's name was made from before
/// [`store_key`].
fn store_version(store: &Path) -> String {
    std::fs::metadata(store)
        .ok()
        .map(|metadata| {
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            format!("{}:{modified}", metadata.len())
        })
        .unwrap_or_default()
}

/// The document as far as a late tool step reads it, as JSON, without the
/// Export stage: for an adjustment layer's, the layers beneath it; for a layer's
/// own step, the inputs and that layer alone with its own steps before the
/// tool.
///
/// `paths` keeps what a file layer records of the computer it was added
/// on, as identities had it before [`without_machine_paths`].
fn upstream(document: &Document, step: &StepRecord, on: LateOn, paths: bool) -> Value {
    let mut value: Value = serde_json::from_str(&document.to_json()).unwrap_or(Value::Null);
    value["name"] = Value::Null;
    // A timeline cannot change the pixels a tool reads. In particular a
    // Steps render turns off later operations in a copy of the document.
    if let Some(map) = value.as_object_mut() {
        map.remove("steps_video");
        map.remove("video");
    }
    if !paths {
        without_machine_paths(&mut value);
    }
    // Whether a star removal's stars are shown changes no tool's image.
    strip_stars_shown(&mut value);
    let stage = |kind: StageKind| kind as usize;
    if let Some(stages) = value["stages"].as_array_mut() {
        if let Some(export) = stages.get_mut(stage(StageKind::Export)) {
            export["steps"] = Value::Array(Vec::new());
        }
        let truncate = |steps: &mut Value| {
            if let Some(list) = steps.as_array_mut() {
                let at = list
                    .iter()
                    .position(|other| other["id"] == step.id.to_string())
                    .unwrap_or(list.len());
                list.truncate(at);
            }
        };
        match on {
            LateOn::Beneath(layer) => {
                if let Some(combine) = stages.get_mut(stage(StageKind::Combine))
                    && let Some(layers) = combine["layers"].as_array_mut()
                {
                    let at = layers
                        .iter()
                        .position(|other| other["id"] == layer.to_string())
                        .unwrap_or(layers.len());
                    // In a group, the tool reads its group's members only.
                    let group = layers.get(at).map(|own| own["group"].clone());
                    layers.truncate(at);
                    if let Some(group) = group.filter(|group| !group.is_null()) {
                        layers.retain(|other| other["group"] == group);
                    }
                }
            }
            LateOn::Layer(layer) => {
                if let Some(combine) = stages.get_mut(stage(StageKind::Combine))
                    && let Some(layers) = combine["layers"].as_array_mut()
                {
                    layers.retain(|other| other["id"] == layer.to_string());
                    for other in layers.iter_mut() {
                        other["group"] = Value::Null;
                        truncate(&mut other["steps"]);
                    }
                }
            }
        }
    }
    value
}

/// `document` as a tool step on `on` reads it. A tool among a layer's own
/// steps reads the layer as it is before the tool, at full strength: the
/// layer's mask, clipping, opacity, blend mode and whether it is shown
/// decide how the layer joins the picture, which happens after the tool,
/// so painting the layer's mask or moving its opacity runs no tool again.
/// Its name changes nothing drawn. Any other step reads `document` as it
/// is.
pub fn tool_reads(document: &Document, on: LateOn) -> std::borrow::Cow<'_, Document> {
    let LateOn::Layer(id) = on else {
        return std::borrow::Cow::Borrowed(document);
    };
    let mut read = document.clone();
    if let Some(layer) = read.layer_mut(id) {
        layer.name = String::new();
        layer.visible = true;
        layer.opacity = 1.0;
        layer.blend = crate::studio_model::BlendMode::Normal;
        layer.mask = None;
        layer.painted_too = None;
        layer.clipped = false;
    }
    std::borrow::Cow::Owned(read)
}

/// Whether the layer `id` has a mask or is clipped to the layer beneath:
/// before [`tool_reads`], a tool on such a layer read the layer with them.
fn masked_or_clipped(document: &Document, id: Uuid) -> bool {
    document
        .layers()
        .iter()
        .find(|layer| layer.id == id)
        .is_some_and(|layer| layer.mask.is_some() || layer.painted_too.is_some() || layer.clipped)
}

/// [`upstream`] of `document` as [`tool_reads`] gives it. A tool on a
/// layer reads only the shared masks that what it reads uses, so painting
/// another shared mask runs it no more than painting an unshared one.
fn read_upstream(document: &Document, step: &StepRecord, on: LateOn) -> Value {
    let mut value = upstream(document, step, on, false);
    if let LateOn::Layer(_) = on {
        let used = value["stages"].to_string();
        if let Some(masks) = value["masks"].as_array_mut() {
            masks.retain(|mask| mask["id"].as_str().is_some_and(|id| used.contains(id)));
        }
    }
    value
}

/// Takes out of `value`, a document as JSON, what a file layer records of
/// the computer it was added on: the file it follows, and that file's
/// modification time when it was copied. The layer's content is its
/// SHA-256 and size, which stay. A copy of the document on a PSF Guard
/// server, or on another computer, then reads the same.
pub fn without_machine_paths(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let is_file = map
                .get("stamp")
                .is_some_and(|stamp| stamp.get("sha256").is_some());
            if is_file {
                map.remove("follows");
                if let Some(stamp) = map.get_mut("stamp").and_then(Value::as_object_mut) {
                    stamp.remove("modified_nanos");
                }
            }
            for child in map.values_mut() {
                without_machine_paths(child);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(without_machine_paths),
        _ => {}
    }
}

/// `value` with every step's `stars_shown` setting left out.
fn strip_stars_shown(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.contains_key("provider") {
                map.remove(STARS_SHOWN_KEY);
            }
            for child in map.values_mut() {
                strip_stars_shown(child);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(strip_stars_shown),
        _ => {}
    }
}

/// `value`, the document as a tool on a layer of `band` reads it
/// ([`upstream`]), without what the store's key of that band's planes
/// already holds: the inputs' stacks and the Linear steps of every other
/// channel. The steps that change `band` itself stay, as the canvas
/// applies a background extraction's strength as it draws; the stars a
/// star removal took out are drawn as the store keeps them. The stretches
/// of other channels go too.
fn of_one_channel(document: &Document, value: &mut Value, band: &str) {
    use crate::studio_model::changes_input;
    let base = band.stack();
    // A part kept apart from the stars is drawn as the store keeps it, as
    // the stars are.
    let stars = band.is_taken_out();
    // A step for the band's group changes the band as its own steps do.
    let group = crate::studio_model::input_group_of(band).map(|(group, _)| group);
    let own: Vec<String> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| !stars && changes_input(step, band))
        .map(|step| step.id.to_string())
        .collect();
    let stage = |kind: StageKind| kind as usize;
    if let Some(stages) = value["stages"].as_array_mut() {
        if let Some(sources) = stages.get_mut(stage(StageKind::Sources)) {
            sources["steps"] = Value::Array(Vec::new());
        }
        if let Some(linear) = stages.get_mut(stage(StageKind::Linear))
            && let Some(steps) = linear["steps"].as_array_mut()
        {
            steps.retain(|step| own.iter().any(|id| step["id"] == id.as_str()));
        }
        if let Some(stretch) = stages.get_mut(stage(StageKind::Stretch))
            && let Some(steps) = stretch["steps"].as_array_mut()
        {
            steps.retain(|step| match step["band"].as_str() {
                None => true,
                Some(of) => of == base || of == band || group.as_deref() == Some(of),
            });
        }
    }
}

/// The channel a layer shows when it is one channel's: a band layer of an
/// input, or of the stars taken out of one. Continuum subtraction's line
/// channels and other made channels are read from several channels.
fn one_channel(document: &Document, layer: Uuid) -> Option<String> {
    let layer = document.layers().iter().find(|other| other.id == layer)?;
    match &layer.source {
        crate::studio_model::LayerSource::Band { band }
            if band.is_stack() || band.is_taken_out() =>
        {
            Some(band.clone())
        }
        _ => None,
    }
}

/// The document's tool steps after the Linear stage, in the order they
/// run: each layer's own, bottom layer first, then the Finish steps. The
/// store's key is read from its file: see [`late_steps_with_key`].
pub fn late_steps(document: &Document, store: &Path) -> Vec<LateStep> {
    late_steps_with_key(document, store, &store_key(store))
}

/// [`late_steps`] for a caller that has the store open: `store_key` is the
/// open store's key (`TileStore::key`), so the store's file is not opened
/// again. Pass an empty key for a store that could not be opened.
pub fn late_steps_with_key(document: &Document, store: &Path, store_key: &str) -> Vec<LateStep> {
    late_steps_at(document, store, store_key, &versions())
}

/// [`late_steps_with_key`], with `versions` as the versions in force
/// ([`versions_text`]).
fn late_steps_at(
    document: &Document,
    store: &Path,
    store_key: &str,
    versions: &str,
) -> Vec<LateStep> {
    use sha2::{Digest, Sha256};
    let version = store_version(store);
    // Only a store PSF Guard prepared has a key made from what it holds
    // (`channels:…`). The results of any other store keep the name made
    // from the file's size and time.
    let key = Some(store_key)
        .filter(|key| key.starts_with("channels:"))
        .map_or_else(|| version.clone(), |key| format!("key:{key}"));
    let digest = |text: String| -> String {
        Sha256::digest(text.as_bytes())
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    // What each channel's planes depend on, as the store's record keeps
    // it: a tool on a layer of one channel goes by its channel's key.
    let channel_keys = Some(store_key)
        .filter(|key| key.starts_with("channels:"))
        .and_then(|key| psf_studio_core::prepare::recorded_channel_keys(store, key));
    let make = |step: &StepRecord, on: LateOn, words: String| -> Option<LateStep> {
        let tool = tool_of(step)?.clone();
        // Whether its stars are shown changes what is drawn, not what the
        // tool makes.
        let mut made_by = tool.clone();
        if let Some(settings) = made_by.as_object_mut() {
            settings.remove(STARS_SHOWN_KEY);
        }
        let mut made_by = serde_json::to_string(&made_by).unwrap_or_default();
        // A star removal's stars are unscreened from its input
        // ([`keep_unscreened_stars`]). Results from before that hold the
        // stars as a difference, and are not read as this step's.
        if crate::studio_model::tool_operation(tool["provider"].as_str().unwrap_or(""))
            == flow_operations::STAR_REMOVAL
        {
            made_by.push_str(UNSCREENED_STARS);
        }
        // The identity from `read`, the document up to the step as
        // `document` has it, and the identity from the whole store.
        let names = |document: &Document, read: Value| -> (String, String) {
            let of_whole_store = digest(format!("{versions}|{key}|{read}|{made_by}"));
            let of_channel = match on {
                LateOn::Layer(layer) => one_channel(document, layer).and_then(|band| {
                    let planes = channel_keys.as_ref()?.get(&band)?.as_str()?.to_string();
                    let mut read = read.clone();
                    of_one_channel(document, &mut read, &band);
                    Some(digest(format!(
                        "{versions}|channel:{band}:{planes}|{read}|{made_by}"
                    )))
                }),
                _ => None,
            };
            (
                of_channel.unwrap_or_else(|| of_whole_store.clone()),
                of_whole_store,
            )
        };
        let reads = tool_reads(document, on);
        let (identity, of_whole_store) = names(&reads, read_upstream(&reads, step, on));
        let identities_with_layer_look = match on {
            LateOn::Layer(layer) if !masked_or_clipped(document, layer) => {
                let (identity, of_whole_store) =
                    names(document, upstream(document, step, on, false));
                vec![identity, of_whole_store]
            }
            _ => Vec::new(),
        };
        // The names results had before: see the fields of `LateStep`.
        let rest = format!("{}|{made_by}", upstream(document, step, on, false));
        let with_paths = format!("{}|{made_by}", upstream(document, step, on, true));
        Some(LateStep {
            id: step.id,
            on,
            enabled: step.enabled,
            tool,
            identity,
            identity_of_whole_store: of_whole_store,
            identity_before_versions: digest(format!("{key}|{rest}")),
            identity_with_paths: digest(format!("{key}|{with_paths}")),
            earlier_identity: digest(format!("{version}|{with_paths}")),
            identities_with_layer_look,
            words,
        })
    };
    let mut steps = Vec::new();
    for layer in document.layers() {
        for step in layer.steps.iter().filter(|step| is_tool_step(step)) {
            let words = format!("{} on {}", step.kind.name(), layer.name);
            steps.extend(make(step, LateOn::Layer(layer.id), words));
        }
        // A tool layer runs on the layers beneath it, in a group on its
        // group's members beneath it.
        if let Some(step) = layer.source.adjustment_step()
            && is_tool_step(step)
        {
            let group = layer
                .group
                .and_then(|group| document.layers().iter().find(|other| other.id == group));
            let words = match group {
                Some(group) => format!("{} in {}", step.kind.name(), group.name),
                None => step.kind.name().to_string(),
            };
            let mut late = make(step, LateOn::Beneath(layer.id), words);
            if let Some(late) = &mut late {
                late.enabled = layer.visible;
            }
            steps.extend(late);
        }
    }
    steps
}

/// A late step's result as files: the image the tool made, and the stars a
/// star removal took out when it kept them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultFiles {
    pub result: PathBuf,
    pub stars: Option<PathBuf>,
}

/// The files of `step`'s result in the folder beside `store`, when the
/// tool has run: under the step's identity, or under a name results had
/// before ([`LateStep::identity_before_versions`],
/// [`LateStep::identity_with_paths`], [`LateStep::earlier_identity`]).
/// `None` when the step has not run on what it would run on now.
///
/// The earlier names do not record the versions the tool's image was
/// rendered at. Results under them were made at [`EARLIER_VERSIONS`], so
/// they are read only while those are the versions in force: after a
/// release that changes a picture's pixels, the tool runs again.
pub fn found_result(store: &Path, step: &LateStep) -> Option<ResultFiles> {
    found_result_at(
        store,
        step,
        (crate::SCENE_VERSION, seiza_compose::OUTPUT_VERSION),
    )
}

/// [`found_result`], with `versions` as the versions in force.
fn found_result_at(store: &Path, step: &LateStep, versions: (&str, &str)) -> Option<ResultFiles> {
    let earlier = [
        &step.identity_before_versions,
        &step.identity_with_paths,
        &step.earlier_identity,
    ];
    [&step.identity, &step.identity_of_whole_store]
        .into_iter()
        .chain(&step.identities_with_layer_look)
        .chain(earlier.into_iter().filter(|_| versions == EARLIER_VERSIONS))
        .find_map(|identity| {
            let result = result_path(store, identity);
            result.is_file().then(|| ResultFiles {
                result,
                stars: Some(stars_path(store, identity)).filter(|stars| stars.is_file()),
            })
        })
}

/// The planes of a late step's result, as they are kept beside the store.
pub fn read_result(
    store: &Path,
    step: &LateStep,
    levels: usize,
) -> Result<Vec<DerivedPlane>, String> {
    let files = found_result(store, step).ok_or_else(|| {
        format!(
            "{} has no result",
            result_path(store, &step.identity).display()
        )
    })?;
    read_result_files(&files, step, levels)
}

/// The planes of a late step's result, read from `files`.
pub fn read_result_files(
    files: &ResultFiles,
    step: &LateStep,
    levels: usize,
) -> Result<Vec<DerivedPlane>, String> {
    let mut planes = Vec::new();
    let mut read = |path: PathBuf, stars: bool| -> Result<(), String> {
        let image = seiza_fits::FitsImage::open(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let samples = match image.pixels {
            seiza_fits::Pixels::F32(samples) => samples,
            _ => return Err(format!("{} is not 32-bit floats", path.display())),
        };
        let plane = image.width * image.height;
        for channel in 0..image.planes.min(3) {
            let key = DerivedKey {
                kind: DerivedKind::Tool {
                    step: step.id,
                    channel: channel as u8,
                    stars,
                },
                bands: Vec::new(),
                states: Vec::new(),
                range: (0.0, 1.0),
            };
            planes.push(DerivedPlane::of_samples(
                key,
                image.width,
                image.height,
                samples[channel * plane..(channel + 1) * plane].to_vec(),
                levels,
            ));
        }
        Ok(())
    };
    read(files.result.clone(), false)?;
    if let Some(stars) = &files.stars {
        read(stars.clone(), true)?;
    }
    Ok(planes)
}

/// The image a late step's tool takes, rendered at full resolution over
/// the whole frame: the layer alone in gray, as one channel, or the
/// picture in the working space, as three. With it, what the document asks
/// for there that the image does not have, by name, and which of those are
/// awaited ([`crate::render::Rendered::awaited`]).
///
/// [`crate::render::render_view`] renders it, as it renders an export: from
/// the store, the files and the results of the tools before this one, with
/// nothing taken from a canvas. The render ends early once `stop` is
/// cancelled.
pub fn render_input(
    document: &Document,
    store: &Path,
    files: &dyn crate::render::LayerFiles,
    late: &dyn crate::render::LateResults,
    step: &LateStep,
    stop: Option<psf_studio_core::tools::host::CancelSignal>,
) -> Result<Input, String> {
    let document = &*tool_reads(document, step.on);
    let view = match step.on {
        LateOn::Beneath(layer) => {
            let layers = document.layers();
            let at = layers
                .iter()
                .position(|other| other.id == layer)
                .ok_or("its layer is gone")?;
            // The layer right beneath, in the same group or at the top.
            let beneath = at
                .checked_sub(1)
                .filter(|beneath| layers[*beneath].group == layers[at].group)
                .ok_or("there is no layer beneath it to run on")?;
            match layers[at].group {
                // In a group: its members beneath, on their own.
                Some(_) => crate::studio_model::View {
                    subject: crate::studio_model::Subject::MembersUpTo(layers[beneath].id),
                    up_to: crate::studio_model::UpTo::EndOf(StageKind::Combine),
                    stretch: crate::studio_model::DisplayStretch::Document,
                    own_until: None,
                },
                None => Place::Layer {
                    layer: layers[beneath].id,
                    alone: false,
                }
                .view(),
            }
        }
        LateOn::Layer(layer) => {
            let owner = document.layers().iter().find(|other| other.id == layer);
            let before = owner.and_then(|owner| {
                let at = owner.steps.iter().position(|other| other.id == step.id)?;
                at.checked_sub(1).map(|before| owner.steps[before].id)
            });
            Place::LayerEdit {
                layer,
                after: before,
            }
            .view()
        }
    };
    let rendered = crate::render::render_view(
        document,
        store,
        files,
        late,
        &view,
        &crate::render::RenderDocument {
            region: crate::render::RenderRegion::Frame,
            stop,
            progress: None,
        },
    )?;
    let (image, not_drawn, awaited) = (rendered.image, rendered.not_drawn, rendered.awaited);
    let (width, height) = (image.width, image.height);
    let image = match step.on {
        // A layer alone is gray: its first channel is the layer.
        LateOn::Layer(_) => seiza_stacking_image::Image {
            width,
            height,
            channels: 1,
            data: image.data.iter().step_by(image.channels).copied().collect(),
        },
        LateOn::Beneath(_) => seiza_stacking_image::Image {
            width,
            height,
            channels: image.channels,
            data: image.data,
        },
    };
    Ok(Input {
        image,
        not_drawn,
        awaited,
    })
}

/// The image a tool step takes, as [`render_input`] rendered it.
pub struct Input {
    pub image: seiza_stacking_image::Image,
    /// What the document asks for at the step's input that the image does
    /// not have, by name.
    pub not_drawn: Vec<String>,
    /// What of `not_drawn` is left out only until it arrives. An image
    /// with any is not the step's input yet.
    pub awaited: Vec<crate::scene::Awaited>,
}

/// The document's tool steps after the Linear stage that are on and have
/// no result beside `store`, in the order they run: what running the tools
/// would run.
pub fn to_run(document: &Document, store: &Path) -> Vec<LateStep> {
    late_steps(document, store)
        .into_iter()
        .filter(|step| step.enabled && found_result(store, step).is_none())
        .collect()
}

/// Why `host` cannot run `step`'s tool, in words for a person. `None` when
/// it can.
pub fn unavailable<H: psf_studio_core::tools::host::ToolHost + ?Sized>(
    host: &H,
    step: &LateStep,
) -> Option<String> {
    let provider = step.tool["provider"].as_str().unwrap_or("");
    // A tool for linear images takes next to nothing out of stretched
    // layers, so it is not run on them.
    if psf_studio_core::tools::steps::before_stretch_only(provider) {
        return Some(BEFORE_STRETCH_ONLY.to_string());
    }
    host.schema(provider).err()
}

/// Why a tool that reads linear images does not run on a layer.
pub const BEFORE_STRETCH_ONLY: &str = "The Seiza star removal model reads linear images, so it removes stars before the stretch only. Choose another tool for this step, or remove the step and add a Star removal for the inputs";

/// Why each of `steps` cannot run on `host` now, in the order they run, as
/// [`late_steps`] lists them. `None` for a step that can run, and for one
/// `has_result` says has run.
///
/// A step whose tool `host` lacks cannot run, and neither can any step
/// after it: a later tool's image is rendered from the results of the
/// tools before it, and [`run_step`] keeps no result of an image without
/// one of them. A later step is listed with the earlier one it waits for.
pub fn unavailable_in_order<H: psf_studio_core::tools::host::ToolHost + ?Sized>(
    host: &H,
    steps: &[LateStep],
    has_result: &dyn Fn(&LateStep) -> bool,
) -> Vec<Option<String>> {
    let mut waits_for: Option<String> = None;
    steps
        .iter()
        .map(|step| {
            if has_result(step) {
                return None;
            }
            if let Some(earlier) = &waits_for {
                return Some(format!(
                    "{earlier} runs before it and has not run, so this tool was not run"
                ));
            }
            let why = unavailable(host, step)?;
            waits_for = Some(step.words.clone());
            Some(why)
        })
        .collect()
}

/// Why [`run_step`] kept no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotRun {
    /// A person stopped it, while the image was rendered or while the
    /// tool ran.
    Stopped,
    /// The image the tool takes was without these parts, which are left
    /// out only until they arrive. The tool did not run.
    Incomplete(Vec<crate::scene::Awaited>),
    /// The render or the tool failed, with the reason.
    Failed(String),
}

impl std::fmt::Display for NotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotRun::Stopped => f.write_str(crate::render::STOPPED),
            NotRun::Incomplete(awaited) => {
                let parts: Vec<String> = awaited.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "it did not run, because the image it takes lacks {}. No result was kept.",
                    parts.join("; ")
                )
            }
            NotRun::Failed(reason) => f.write_str(reason),
        }
    }
}

/// What [`run_step`] is doing, told to whoever started it.
pub enum Running<'a> {
    /// The image the tool takes is being rendered.
    Rendering,
    /// That image is without these parts of the document, by name, and
    /// the tool runs on it all the same: none of them is awaited.
    Without(&'a [String]),
    /// The tool, named, with ", shifted" for a shifted pass, and how far
    /// it has got, from 0 to 1.
    Tool(&'a str, f32),
}

/// Runs one tool step after the Linear stage on `host` and keeps its
/// result beside `store`, under the step's identity, where a render reads
/// it: the image the step's tool takes is rendered from the store, the
/// files and the results of the tools before it
/// ([`render_input`]), written beside the store, given to the tool
/// ([`psf_studio_core::tools::host::run_tool`]), and removed. `cancel`
/// ends the render or the tool, with [`NotRun::Stopped`]. A result is
/// written whole or not at all.
///
/// A result is kept only of the step's whole input. When the rendered
/// image is without the result of a tool before this one, or without a
/// layer's file ([`crate::render::Rendered::awaited`]), the tool does not
/// run and the error lists what is missing: the step's identity does not
/// record that they were absent, so a result made without them would be
/// read as the step's once they arrive.
///
/// A tool that reads linear images is not run on a layer
/// ([`BEFORE_STRETCH_ONLY`]).
///
/// PSF Studio's Run tools calls this for each step of [`to_run`] on the
/// tools of this computer, and PSF Guard's server calls it on its workers.
pub fn run_step<H: psf_studio_core::tools::host::ToolHost + ?Sized>(
    host: &H,
    document: &Document,
    store: &Path,
    files: &dyn crate::render::LayerFiles,
    step: &LateStep,
    cancel: Option<&psf_studio_core::tools::host::CancelSignal>,
    tell: &dyn Fn(Running<'_>),
) -> Result<(), NotRun> {
    use psf_studio_core::tools::host::{run_tool, ToolRun};
    let stopped = || cancel.is_some_and(|cancel| cancel.is_cancelled());
    // An error while a person's stop is in force is the stop.
    let failed = |reason: String| {
        if stopped() || reason == crate::render::STOPPED {
            NotRun::Stopped
        } else {
            NotRun::Failed(reason)
        }
    };
    if let Some(provider) = step.tool["provider"].as_str()
        && psf_studio_core::tools::steps::before_stretch_only(provider)
    {
        return Err(NotRun::Failed(BEFORE_STRETCH_ONLY.to_string()));
    }
    let folder = folder(store);
    std::fs::create_dir_all(&folder).map_err(|error| failed(error.to_string()))?;
    // The results of the tools before this one are beside the store.
    let results = crate::render::ResultsBeside(store.to_path_buf());
    tell(Running::Rendering);
    let Input {
        image,
        not_drawn,
        awaited,
    } = render_input(document, store, files, &results, step, cancel.cloned()).map_err(failed)?;
    if stopped() {
        return Err(NotRun::Stopped);
    }
    if !awaited.is_empty() {
        return Err(NotRun::Incomplete(awaited));
    }
    if !not_drawn.is_empty() {
        tell(Running::Without(&not_drawn));
    }
    let tool = serde_json::from_value(step.tool.clone())
        .map_err(|error| failed(format!("the tool is not a step of a tool chain: {error}")))?;
    let input = folder.join(format!("{}.input.fits", step.identity));
    write_fits(&input, &image).map_err(failed)?;
    drop(image);
    let output = result_path(store, &step.identity);
    // A star removal's image waits under another name until its stars are
    // written: the result's file is how a reader knows the run is
    // complete, stars and all.
    let removes_stars = step.removes_stars();
    let made = if removes_stars {
        folder.join(format!("{}.starless.fits", step.identity))
    } else {
        output.clone()
    };
    let ran = run_tool(
        host,
        &ToolRun {
            input: &input,
            tool,
            output: &made,
            stars: None,
            cache: &folder.join("cache"),
            shifted: step.shifted(),
        },
        &|tool, fraction| tell(Running::Tool(tool, fraction)),
        cancel,
    )
    .map(|_| ())
    .map_err(|error| format!("{error:#}"))
    .and_then(|()| {
        if !removes_stars {
            return Ok(());
        }
        let stars = stars_path(store, &step.identity);
        keep_unscreened_stars(&input, &made, &stars, document.peak())?;
        std::fs::rename(&made, &output).map_err(|error| error.to_string())
    });
    if std::env::var_os("PSF_STUDIO_KEEP_TOOL_INPUTS").is_none() {
        let _ = std::fs::remove_file(&input);
    }
    if ran.is_err() && removes_stars {
        let _ = std::fs::remove_file(&made);
    }
    ran.map_err(failed)
}

/// Writes at `stars` the stars a star removal took out of the image at
/// `input`, given the image without them at `starless`: each sample
/// unscreened under the picture's `peak`
/// ([`psf_studio_core::color::unscreen_under_peak`]).
///
/// The image the tool read is display values, and the stars go back by
/// Screen. Stars kept as the difference of the two images come back
/// dimmer than they were wherever the picture is not black; unscreened
/// stars screen back onto the starless image as they were.
fn keep_unscreened_stars(
    input: &Path,
    starless: &Path,
    stars: &Path,
    peak: f32,
) -> Result<(), String> {
    let read = |path: &Path| -> Result<(usize, usize, usize, Vec<f32>), String> {
        let image = seiza_fits::FitsImage::open(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        match image.pixels {
            seiza_fits::Pixels::F32(samples) => {
                Ok((image.width, image.height, image.planes, samples))
            }
            _ => Err(format!("{} is not 32-bit floats", path.display())),
        }
    };
    let (width, height, planes, mut samples) = read(input)?;
    let (starless_width, starless_height, starless_planes, without) = read(starless)?;
    if (width, height, planes) != (starless_width, starless_height, starless_planes) {
        return Err(format!(
            "the tool gave an image of {starless_width} × {starless_height} in \
             {starless_planes} channels for one of {width} × {height} in {planes}"
        ));
    }
    for (sample, without) in samples.iter_mut().zip(&without) {
        *sample = psf_studio_core::color::unscreen_under_peak(*sample, *without, peak);
    }
    drop(without);
    let data = match planes {
        1 => seiza_fits::F32ImageData::Mono(&samples),
        3 => seiza_fits::F32ImageData::RgbPlanar(&samples),
        other => return Err(format!("an image of {other} channels")),
    };
    let partial = stars.with_extension("partial.fits");
    seiza_fits::write_f32_image(&partial, width, height, data, &[])
        .map_err(|error| format!("writing {}: {error}", stars.display()))?;
    std::fs::rename(&partial, stars).map_err(|error| error.to_string())
}

/// An image as a 32-bit FITS file, written beside its place and renamed.
pub fn write_fits(path: &Path, image: &seiza_stacking_image::Image) -> Result<(), String> {
    let data = match image.channels {
        1 => seiza_fits::F32ImageData::Mono(&image.data),
        3 => seiza_fits::F32ImageData::RgbInterleaved(&image.data),
        other => return Err(format!("an image of {other} channels")),
    };
    let partial = path.with_extension("partial.fits");
    seiza_fits::write_f32_image(&partial, image.width, image.height, data, &[])
        .map_err(|error| format!("writing {}: {error}", path.display()))?;
    std::fs::rename(&partial, path).map_err(|error| error.to_string())
}

/// An image of one channel or three, interleaved.
pub mod seiza_stacking_image {
    pub struct Image {
        pub width: usize,
        pub height: usize,
        pub channels: usize,
        pub data: Vec<f32>,
    }
}

/// Whether a star removal step adds its stars back right after it.
pub fn stars_shown(step: &StepRecord) -> bool {
    tool_of(step).is_none_or(crate::studio_model::stars_shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::{tool_step, StepKind};

    fn identity(document: &Document, step: Uuid) -> String {
        late_steps(document, Path::new("/nonexistent/picture.pgtiles"))
            .into_iter()
            .find(|late| late.id == step)
            .map(|late| late.identity)
            .unwrap()
    }

    /// A tool on a layer of one channel goes by that channel's key in the
    /// store's record and that channel's own steps: a change to another
    /// channel, or to a background extraction after the stars were taken
    /// out, names no new result. A store without the keys keeps the name
    /// from its whole key.
    #[test]
    fn a_tool_on_one_channels_layer_follows_that_channel_only() {
        use crate::studio_model::{band_layer, BlendMode};
        use seiza_compose::space::OutputSpace;
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let mut tool_on = |band: &str| {
            let layer = band_layer(band, 0.0, 0.0, BlendMode::Add, OutputSpace::Rec2020);
            let id = layer.id;
            document.insert_layer(usize::MAX, layer).unwrap();
            let tool = tool_step(serde_json::json!({ "provider": "bxt" }));
            let step = tool.id;
            document.insert_layer_step(id, tool).unwrap();
            step
        };
        let (on_ha, on_stars) = (tool_on("ha"), tool_on("ha@stars"));
        let background = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == flow_operations::BACKGROUND)
            .unwrap()
            .id;
        let place = tempfile::tempdir().unwrap();
        let store = place.path().join("picture.pgtiles");
        let late = |document: &Document, key: &str, keys: serde_json::Value| {
            std::fs::write(
                psf_studio_core::prepare::prepared_record_path(&store),
                serde_json::json!({ "store_key": key, "channel_keys": keys }).to_string(),
            )
            .unwrap();
            let steps = late_steps_with_key(document, &store, key);
            let of = |id: Uuid| steps.iter().find(|late| late.id == id).unwrap().clone();
            (of(on_ha), of(on_stars))
        };
        let keys = |ha: &str, stars: &str| serde_json::json!({ "ha": ha, "ha@stars": stars, "oiii": "o1" });
        let (ha, stars) = late(&document, "channels:1", keys("h1", "s1"));
        assert_ne!(ha.identity, ha.identity_of_whole_store);

        // Another store, made after a change to oiii alone: the same names.
        let (ha_again, stars_again) = late(&document, "channels:2", keys("h1", "s1"));
        assert_eq!(ha_again.identity, ha.identity);
        assert_eq!(stars_again.identity, stars.identity);
        assert_ne!(ha_again.identity_of_whole_store, ha.identity_of_whole_store);

        // A background extraction changed: H-alpha's layer is drawn from it,
        // at its strength; the stars were taken out before it.
        let mut changed = document.clone();
        let (_, step) = changed.step(background).unwrap();
        let StepKind::Operation { mut settings, .. } = step.kind.clone() else {
            unreachable!()
        };
        settings["strength"] = serde_json::json!(0.5);
        assert!(changed.set_step_settings(background, settings));
        let (ha_changed, stars_changed) = late(&changed, "channels:3", keys("h2", "s1"));
        assert_ne!(ha_changed.identity, ha.identity);
        assert_eq!(stars_changed.identity, stars.identity);
        // The canvas draws the strength alone, with the store as it was.
        let (ha_strength, _) = late(&changed, "channels:1", keys("h1", "s1"));
        assert_ne!(ha_strength.identity, ha.identity);

        // An adjustment for H-alpha's group changes H-alpha as its own
        // would, and not the stars, which are in the group of stars.
        let mut grouped = document.clone();
        let mut curves = StepRecord::new(StepKind::Operation {
            operation: "Curves".to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: serde_json::json!({}),
        });
        curves.band = Some("lines".to_string());
        grouped
            .insert_step(StageKind::Stretch, usize::MAX, curves)
            .unwrap();
        let (ha_grouped, stars_grouped) = late(&grouped, "channels:1", keys("h1", "s1"));
        assert_ne!(ha_grouped.identity, ha.identity);
        assert_eq!(stars_grouped.identity, stars.identity);

        // A store prepared before channels had keys keeps the old names.
        let (ha_old, stars_old) = late(&document, "channels:1", serde_json::Value::Null);
        assert_eq!(ha_old.identity, ha.identity_of_whole_store);
        assert_eq!(stars_old.identity, stars.identity_of_whole_store);
        // A result kept under the old name is found under the new one.
        std::fs::create_dir_all(folder(&store)).unwrap();
        std::fs::write(result_path(&store, &ha.identity_of_whole_store), b"kept").unwrap();
        let found = found_result(&store, &ha).unwrap();
        assert_eq!(
            found.result,
            result_path(&store, &ha.identity_of_whole_store)
        );
    }

    #[test]
    fn a_late_result_follows_what_comes_before_its_step_only() {
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let curves = |amount: f64| {
            StepRecord::new(StepKind::Operation {
                operation: "Curves".to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: serde_json::json!({ "amount": amount }),
            })
        };
        let before = curves(0.2);
        let before_id = before.id;
        document.add_picture_step(before);
        let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
        let noise_id = noise.id;
        document.add_picture_step(noise);
        let after = curves(0.5);
        let after_id = after.id;
        document.add_picture_step(after);
        let first = identity(&document, noise_id);
        document.steps_video_or_start().keys[0].title = Some("A new title".into());
        assert_eq!(identity(&document, noise_id), first);
        // A step after it does not change what it ran on.
        document.set_step_settings(after_id, serde_json::json!({ "amount": 0.9 }));
        assert_eq!(identity(&document, noise_id), first);
        // A step before it does, and so do its own settings.
        document.set_step_settings(before_id, serde_json::json!({ "amount": 0.3 }));
        let second = identity(&document, noise_id);
        assert_ne!(second, first);
        document.set_step_settings(
            noise_id,
            serde_json::json!({ "provider": "nxt", "parameters": { "denoise": 0.5 } }),
        );
        let third = identity(&document, noise_id);
        assert_ne!(third, second);
        // Showing or leaving out its stars runs nothing again.
        document.set_step_settings(
            noise_id,
            serde_json::json!({ "provider": "nxt", "parameters": { "denoise": 0.5 }, "stars_shown": false }),
        );
        assert_eq!(identity(&document, noise_id), third);

        // A layer's tool follows that layer, not the others.
        let layers: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
        let tool = tool_step(serde_json::json!({ "provider": "nxt" }));
        let tool_id = tool.id;
        document.insert_layer_step(layers[0], tool).unwrap();
        let on_layer = identity(&document, tool_id);
        if let Some(other) = document.layer_mut(layers[1]) {
            other.opacity = 0.5;
        }
        assert_eq!(identity(&document, tool_id), on_layer);
        // Its own opacity applies after the tool; a step before it does
        // change what it reads.
        if let Some(own) = document.layer_mut(layers[0]) {
            own.opacity = 0.5;
        }
        assert_eq!(identity(&document, tool_id), on_layer);
        let before = StepRecord::new(StepKind::Operation {
            operation: "Exposure".to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: serde_json::json!({ "amount": 0.5 }),
        });
        let before_id = before.id;
        document.insert_layer_step(layers[0], before).unwrap();
        let tool = document.remove_step(tool_id).unwrap();
        document.insert_layer_step(layers[0], tool).unwrap();
        assert!(document.layers()[0].steps[0].id == before_id);
        assert_ne!(identity(&document, tool_id), on_layer);
        let late = late_steps(&document, Path::new("/nonexistent/picture.pgtiles"));
        assert_eq!(late[0].on, LateOn::Layer(layers[0]));
        assert_eq!(
            late[0].words,
            format!("Noise reduction on {}", document.layers()[0].name)
        );
        assert!(late[1..]
            .iter()
            .all(|step| matches!(step.on, LateOn::Beneath(_))));
    }

    /// A copy of a document on a server, or on another computer, gives a
    /// tool's result the same name: where a file layer's file was, and
    /// when it was saved, are not part of it. Its content is.
    #[test]
    fn a_late_results_identity_does_not_follow_where_a_layers_file_was() {
        use crate::studio_model::{FileStamp, LayerFile};
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let file = |follows: Option<&str>, modified_nanos: u64, sha256: &str| LayerFile {
            name: "Retouched.tif".to_string(),
            stamp: FileStamp {
                bytes: 10,
                modified_nanos,
                sha256: sha256.to_string(),
            },
            follows: follows.map(std::path::PathBuf::from),
            origin: None,
        };
        let with = |file: LayerFile| {
            let mut document = crate::scene::flow_document(&inputs);
            document.add_file_layer("Retouched", file);
            let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
            let id = noise.id;
            document.add_picture_step(noise);
            // Two documents made here differ in their ids; the same ids
            // are given to both so only the file differs.
            (document, id)
        };
        let (on_this_computer, step) = with(file(Some("/Users/me/Retouched.tif"), 5, "aa"));
        let late_of = |document: &Document| {
            late_steps(document, Path::new("/nonexistent/picture.pgtiles"))
                .into_iter()
                .find(|late| late.id == step)
                .unwrap()
        };
        let here = late_of(&on_this_computer);
        let moved = |change: &dyn Fn(&mut LayerFile)| {
            let mut document = on_this_computer.clone();
            let layer = document
                .layers()
                .iter()
                .find(|layer| layer.source.file().is_some())
                .unwrap()
                .id;
            let mut changed = document
                .layer_mut(layer)
                .unwrap()
                .source
                .file()
                .unwrap()
                .clone();
            change(&mut changed);
            document.layer_mut(layer).unwrap().source =
                crate::studio_model::LayerSource::File { file: changed };
            late_of(&document)
        };
        // On a server the layer follows no file.
        let on_a_server = moved(&|file| {
            file.follows = None;
            file.stamp.modified_nanos = 0;
        });
        assert_eq!(on_a_server.identity, here.identity);
        // The name it had before is still known, so a result PSF Studio
        // made is found.
        assert_ne!(here.identity_with_paths, here.identity_before_versions);
        assert_ne!(on_a_server.identity_with_paths, here.identity_with_paths);
        // Other content is another picture.
        let edited = moved(&|file| file.stamp.sha256 = "bb".to_string());
        assert_ne!(edited.identity, here.identity);
        // A document with no file layer keeps the name it had.
        let plain = crate::scene::flow_document(&inputs);
        let mut plain = plain;
        let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
        let id = noise.id;
        plain.add_picture_step(noise);
        let late = late_steps(&plain, Path::new("/nonexistent/picture.pgtiles"))
            .into_iter()
            .find(|late| late.id == id)
            .unwrap();
        assert_eq!(late.identity_before_versions, late.identity_with_paths);
    }

    /// A result's name records the versions its tool's image was rendered
    /// at, so a release that changes a picture's pixels runs the tool
    /// again. A result under a name from before the versions were recorded
    /// is read only while the versions are the ones it was made at.
    #[test]
    fn a_late_result_is_of_the_versions_its_image_was_rendered_at() {
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
        document.add_picture_step(noise);
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        let at = |scene: &str, output: &str| {
            late_steps_at(&document, &store, "", &versions_text(scene, output))
                .pop()
                .unwrap()
        };
        let (earlier_scene, earlier_output) = EARLIER_VERSIONS;
        let made = at(earlier_scene, earlier_output);
        let scene_raised = at("next", earlier_output);
        let seiza_raised = at(earlier_scene, "next");
        assert_ne!(made.identity, scene_raised.identity);
        assert_ne!(made.identity, seiza_raised.identity);
        assert_ne!(scene_raised.identity, seiza_raised.identity);
        // The names from before do not record them.
        assert_ne!(made.identity, made.identity_before_versions);
        assert_eq!(
            made.identity_before_versions,
            scene_raised.identity_before_versions
        );

        std::fs::create_dir_all(super::folder(&store)).unwrap();
        let write = |identity: &str| std::fs::write(result_path(&store, identity), b"").unwrap();
        // A result made before the versions were recorded.
        write(&made.identity_before_versions);
        assert!(found_result_at(&store, &made, EARLIER_VERSIONS).is_some());
        assert!(found_result_at(&store, &scene_raised, ("next", earlier_output)).is_none());
        assert!(found_result_at(&store, &seiza_raised, (earlier_scene, "next")).is_none());
        // One made at the raised version is found at it, and not at
        // another.
        write(&scene_raised.identity);
        let found = found_result_at(&store, &scene_raised, ("next", earlier_output)).unwrap();
        assert_eq!(found.result, result_path(&store, &scene_raised.identity));
        assert!(found_result_at(&store, &seiza_raised, (earlier_scene, "next")).is_none());
    }

    #[test]
    fn a_tool_layer_runs_on_the_layers_beneath_it() {
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let bottom = document.layers()[0].id;
        let tool = tool_step(serde_json::json!({ "provider": "sxt" }));
        let tool_id = tool.id;
        let layer = document.add_picture_step(tool);
        // A star removal adds a layer of the stars it took out above it.
        let top = document.layers().last().unwrap();
        assert!(matches!(
            top.source,
            crate::studio_model::LayerSource::Step { step, .. } if step == tool_id
        ));
        let late = late_steps(&document, Path::new("/nonexistent/picture.pgtiles"));
        let found = late.iter().find(|late| late.id == tool_id).unwrap();
        assert_eq!(found.on, LateOn::Beneath(layer));
        let first = identity(&document, tool_id);
        // A layer above it, its stars among them, does not change its input.
        let stars = document.layers().last().unwrap().id;
        document.layer_mut(stars).unwrap().visible = false;
        assert_eq!(identity(&document, tool_id), first);
        // A layer beneath it does.
        document.layer_mut(bottom).unwrap().opacity = 0.5;
        assert_ne!(identity(&document, tool_id), first);
    }

    #[test]
    fn a_tool_in_a_group_runs_on_its_members_beneath_it() {
        use crate::studio_model::{LayerRecord, LayerSource};
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let bands: Vec<Uuid> = document
            .layers()
            .iter()
            .filter(|layer| matches!(layer.source, LayerSource::Band { .. }))
            .map(|layer| layer.id)
            .collect();
        let (outside, member) = (bands[0], bands[1]);
        // A group holding the second band layer, at the top.
        let group = LayerRecord::new("Group", LayerSource::Group);
        let group_id = group.id;
        let top = document.layers().len();
        document.insert_layer(top, group).unwrap();
        let at = document
            .layers()
            .iter()
            .position(|layer| layer.id == group_id)
            .unwrap();
        document.place_layer(member, at, Some(group_id));
        let tool = tool_step(serde_json::json!({ "provider": "nxt" }));
        let tool_id = tool.id;
        let mut layer = crate::studio_model::adjustment_layer(tool);
        layer.group = Some(group_id);
        let at = document
            .layers()
            .iter()
            .position(|layer| layer.id == group_id)
            .unwrap();
        document.insert_layer(at, layer).unwrap();
        let late = late_steps(&document, Path::new("/nonexistent/picture.pgtiles"));
        let found = late.iter().find(|late| late.id == tool_id).unwrap();
        let group_name = &document
            .layers()
            .iter()
            .find(|layer| layer.id == group_id)
            .unwrap()
            .name;
        assert_eq!(found.words, format!("Noise reduction in {group_name}"));
        let first = identity(&document, tool_id);
        // A layer outside the group does not change what it runs on.
        document.layer_mut(outside).unwrap().opacity = 0.3;
        assert_eq!(identity(&document, tool_id), first);
        // Its member beneath it does.
        document.layer_mut(member).unwrap().opacity = 0.3;
        assert_ne!(identity(&document, tool_id), first);
    }

    /// A caller that has the store open passes its key, and the steps are
    /// named as when the key is read from the store's file.
    #[test]
    fn a_key_passed_in_names_the_steps_as_the_store_s_own_key_does() {
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = crate::scene::flow_document(&inputs);
        let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
        let step = noise.id;
        document.add_picture_step(noise);
        let store = Path::new("/nonexistent/picture.pgtiles");
        let identity = |store: &Path, key: &str| {
            late_steps_with_key(&document, store, key)
                .into_iter()
                .find(|late| late.id == step)
                .map(|late| late.identity)
                .unwrap()
        };
        // A store that cannot be opened has an empty key.
        assert_eq!(identity(store, ""), self::identity(&document, step));
        // A prepared store's key names the results, whatever its file is.
        let keyed = identity(store, "channels:abc");
        assert_ne!(keyed, identity(store, ""));
        assert_ne!(keyed, identity(store, "channels:abd"));
        assert_eq!(
            keyed,
            identity(Path::new("/elsewhere/picture.pgtiles"), "channels:abc")
        );
    }
}
