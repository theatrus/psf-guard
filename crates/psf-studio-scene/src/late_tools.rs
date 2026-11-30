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
    /// What the result depends on, as a name for its files: the store's
    /// key, which says what the store was prepared from, the document up
    /// to the step, and the tool. The same on every computer that has the
    /// same store and document.
    pub identity: String,
    /// The name PSF Studio gave the result's files before the identity was
    /// made from the store's key: it has the store file's size and
    /// modification time in the key's place. A result under this name is
    /// of the store file as it is now, and is still read.
    pub earlier_identity: String,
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
    /// The picture after the Finish steps before it.
    Picture,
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

/// The document as far as a late tool step reads it, as JSON: for a
/// Finish step, everything but the Finish steps from it on and the Export
/// stage; for an adjustment layer's, the layers beneath it; for a layer's
/// own step, the inputs and that layer alone with its own steps before the
/// tool.
fn upstream(document: &Document, step: &StepRecord, on: LateOn) -> Value {
    let mut value: Value = serde_json::from_str(&document.to_json()).unwrap_or(Value::Null);
    value["name"] = Value::Null;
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
            LateOn::Picture => {
                if let Some(finish) = stages.get_mut(stage(StageKind::Finish)) {
                    truncate(&mut finish["steps"]);
                }
            }
            LateOn::Beneath(layer) => {
                if let Some(finish) = stages.get_mut(stage(StageKind::Finish)) {
                    finish["steps"] = Value::Array(Vec::new());
                }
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
                if let Some(finish) = stages.get_mut(stage(StageKind::Finish)) {
                    finish["steps"] = Value::Array(Vec::new());
                }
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

/// The document's tool steps after the Linear stage, in the order they
/// run: each layer's own, bottom layer first, then the Finish steps.
pub fn late_steps(document: &Document, store: &Path) -> Vec<LateStep> {
    use sha2::{Digest, Sha256};
    let version = store_version(store);
    // Only a store PSF Guard prepared has a key made from what it holds
    // (`channels:…`). The results of any other store keep the name made
    // from the file's size and time.
    let key = Some(store_key(store))
        .filter(|key| key.starts_with("channels:"))
        .map_or_else(|| version.clone(), |key| format!("key:{key}"));
    let digest = |text: String| -> String {
        Sha256::digest(text.as_bytes())
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let make = |step: &StepRecord, on: LateOn, words: String| -> Option<LateStep> {
        let tool = tool_of(step)?.clone();
        // Whether its stars are shown changes what is drawn, not what the
        // tool makes.
        let mut made_by = tool.clone();
        if let Some(settings) = made_by.as_object_mut() {
            settings.remove(STARS_SHOWN_KEY);
        }
        let rest = format!(
            "{}|{}",
            upstream(document, step, on),
            serde_json::to_string(&made_by).unwrap_or_default()
        );
        Some(LateStep {
            id: step.id,
            on,
            enabled: step.enabled,
            tool,
            identity: digest(format!("{key}|{rest}")),
            earlier_identity: digest(format!("{version}|{rest}")),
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
    for step in &document.stage(StageKind::Finish).steps {
        if is_tool_step(step) {
            steps.extend(make(step, LateOn::Picture, step.kind.name().to_string()));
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
/// tool has run: under the step's identity, or under the name PSF Studio
/// gave them before ([`LateStep::earlier_identity`]). `None` when the step
/// has not run on what it would run on now.
pub fn found_result(store: &Path, step: &LateStep) -> Option<ResultFiles> {
    [&step.identity, &step.earlier_identity]
        .into_iter()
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
/// for there that the image does not have, by name.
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
) -> Result<(seiza_stacking_image::Image, Vec<String>), String> {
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
        LateOn::Picture => {
            let finish = &document.stage(StageKind::Finish).steps;
            let at = finish
                .iter()
                .position(|other| other.id == step.id)
                .unwrap_or(0);
            match at.checked_sub(1) {
                Some(before) => Place::Finish(finish[before].id),
                None => Place::Combined,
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
    let (image, not_drawn) = (rendered.image, rendered.not_drawn);
    let (width, height) = (image.width, image.height);
    let image = match step.on {
        // A layer alone is gray: its first channel is the layer.
        LateOn::Layer(_) => seiza_stacking_image::Image {
            width,
            height,
            channels: 1,
            data: image.data.iter().step_by(image.channels).copied().collect(),
        },
        LateOn::Beneath(_) | LateOn::Picture => seiza_stacking_image::Image {
            width,
            height,
            channels: image.channels,
            data: image.data,
        },
    };
    Ok((image, not_drawn))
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
        document
            .insert_step(StageKind::Finish, usize::MAX, before)
            .unwrap();
        let noise = tool_step(serde_json::json!({ "provider": "nxt" }));
        let noise_id = noise.id;
        document
            .insert_step(StageKind::Finish, usize::MAX, noise)
            .unwrap();
        let after = curves(0.5);
        let after_id = after.id;
        document
            .insert_step(StageKind::Finish, usize::MAX, after)
            .unwrap();
        let first = identity(&document, noise_id);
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
        if let Some(own) = document.layer_mut(layers[0]) {
            own.opacity = 0.5;
        }
        assert_ne!(identity(&document, tool_id), on_layer);
        let late = late_steps(&document, Path::new("/nonexistent/picture.pgtiles"));
        assert_eq!(late[0].on, LateOn::Layer(layers[0]));
        assert_eq!(
            late[0].words,
            format!("Noise reduction on {}", document.layers()[0].name)
        );
        assert!(late[1..].iter().all(|step| step.on == LateOn::Picture));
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
}
