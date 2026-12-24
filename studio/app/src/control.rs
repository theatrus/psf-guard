//! A local control socket, so a program can drive Studio and see what it
//! shows: `psf-studio-mcp` uses it to give an assistant the same view a
//! person has.
//!
//! Each running Studio listens on a Unix socket of its own,
//! `psf-studio/<pid>.sock` in this user's temporary folder, which only this
//! user can open. Windows has Unix sockets since Windows 10. A
//! request is one line of JSON, `{"id": 1, "method": "state", "params":
//! {}}`, and the reply is one line, `{"id": 1, "result": …}` or `{"id": 1,
//! "error": "…"}`. Requests are handled on the UI thread, as a person's
//! clicks are; a capture or a sample is finished on a thread of its own and
//! answered when it is done.

use super::color_picker::space_name;
use super::panes::scene;
use super::Studio;
use crate::store_tiles::StoreSource;
use crate::studio_model::{
    flow_operations, input_steps, Place, Row, Split, StageKind, StepKind, StepRecord,
};
use psf_studio_render::Captured;
use seiza_compose::render::{render_image, RenderOptions};
use seiza_compose::ReferenceRegion;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;
// Windows has Unix sockets too; the standard library does not open them yet.
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

type Reply = Sender<Result<Value, String>>;

/// A request read from the socket, with the way back to its sender.
struct Request {
    method: String,
    params: Value,
    reply: Reply,
}

/// A capture asked for and not yet drawn.
struct PendingCapture {
    id: u64,
    reply: Reply,
    pane: Option<usize>,
    divide: f32,
    max_width: u32,
    /// Whether the capture is of the second window's canvas.
    second: bool,
}

/// The UI thread's side of the control socket.
pub(super) struct Control {
    incoming: Receiver<Request>,
    captures: Vec<PendingCapture>,
    next_capture: u64,
    pub path: PathBuf,
    /// The PNG files written for captures and samples, oldest first. A
    /// client reads a file after its reply, so the files stay until
    /// [`KEPT_FILES`] newer ones are written, or Studio quits.
    files: VecDeque<PathBuf>,
    /// Pinches and pointer moves a request asked for, sent to the window
    /// once this frame's requests are answered, as the trackpad's would
    /// be.
    pub inputs: Vec<gpui::PlatformInput>,
    /// The size a request asked the window's content to take, in points,
    /// until the window has taken it.
    pub resize: Option<[f32; 2]>,
}

/// How many capture and sample files are kept for clients to read.
const KEPT_FILES: usize = 16;

impl Control {
    /// Keeps `path` for a client to read, and removes the oldest file when
    /// more than [`KEPT_FILES`] are kept.
    fn keep_file(&mut self, path: PathBuf) {
        // A file written again counts as the newest.
        self.files.retain(|kept| *kept != path);
        self.files.push_back(path);
        while self.files.len() > KEPT_FILES {
            if let Some(oldest) = self.files.pop_front() {
                let _ = std::fs::remove_file(oldest);
            }
        }
    }

    /// Removes the socket and every capture and sample file kept, for
    /// quitting. A client can no longer connect afterwards.
    pub(super) fn remove_files(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        for file in self.files.drain(..) {
            let _ = std::fs::remove_file(file);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.remove_files();
    }
}

/// Where this user's Studio sockets and captures are kept:
/// `PSF_STUDIO_CONTROL_DIR`, or `psf-studio` in the temporary directory.
pub(super) fn control_dir() -> PathBuf {
    std::env::var_os("PSF_STUDIO_CONTROL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("psf-studio"))
}

/// Lets only this user open `path`. On Windows the temporary folder the
/// socket is in is already this user's alone.
#[cfg(unix)]
fn only_this_user(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(windows)]
fn only_this_user(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

impl Control {
    /// Listens on this process's socket. `None`, with the reason printed,
    /// when the socket cannot be made.
    pub(super) fn start() -> Option<Self> {
        let dir = control_dir();
        let made = std::fs::create_dir_all(&dir).and_then(|()| only_this_user(&dir, 0o700));
        if let Err(error) = made {
            eprintln!("control: could not make {}: {error}", dir.display());
            return None;
        }
        let path = dir.join(format!("{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("control: could not listen on {}: {error}", path.display());
                return None;
            }
        };
        let _ = only_this_user(&path, 0o600);
        let (send, incoming) = channel();
        std::thread::Builder::new()
            .name("control".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let send = send.clone();
                    let _ = std::thread::Builder::new()
                        .name("control connection".into())
                        .spawn(move || serve(stream, &send));
                }
            })
            .ok()?;
        Some(Self {
            incoming,
            captures: Vec::new(),
            next_capture: 1,
            path,
            files: VecDeque::new(),
            inputs: Vec::new(),
            resize: None,
        })
    }
}

/// Answers one connection's requests, one line each, until it closes.
fn serve(stream: UnixStream, send: &Sender<Request>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        let (id, answer) = match serde_json::from_str::<Value>(&line) {
            Ok(request) => {
                let id = request["id"].clone();
                let (reply, answer) = channel();
                let sent = send.send(Request {
                    method: request["method"].as_str().unwrap_or_default().to_string(),
                    params: request["params"].clone(),
                    reply,
                });
                let answer = match sent {
                    Ok(()) => answer
                        .recv_timeout(Duration::from_secs(300))
                        .unwrap_or_else(|_| Err("Studio did not answer in time".to_string())),
                    Err(_) => Err("Studio is closing".to_string()),
                };
                (id, answer)
            }
            Err(error) => (Value::Null, Err(format!("not JSON: {error}"))),
        };
        let line = match answer {
            Ok(result) => json!({ "id": id, "result": result }),
            Err(error) => json!({ "id": id, "error": error }),
        };
        if writeln!(writer, "{line}").is_err() {
            return;
        }
    }
}

/// A step's settings, or null for a step that has none.
fn settings_of(step: &StepRecord) -> Value {
    match &step.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        _ => Value::Null,
    }
}

/// `patch` merged into `base`: objects key by key, a `null` removing its
/// key, and anything else replaced. An object whose `type` the patch
/// changes, such as a stretch model of another kind, is replaced whole, so
/// the old kind's settings do not stay behind.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch))
            if patch
                .get("type")
                .is_none_or(|kind| base.get("type").is_none_or(|was| was == kind)) =>
        {
            for (key, value) in patch {
                if value.is_null() {
                    base.remove(key);
                } else {
                    merge(base.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (base, patch) => *base = patch.clone(),
    }
}

/// The part of the sky a picture from several telescopes covers, when
/// `params` give one.
fn cover_of(params: &Value) -> Result<Option<psf_stacking::fuse::Cover>, String> {
    match &params["cover"] {
        Value::Null => Ok(None),
        cover => serde_json::from_value(cover.clone())
            .map(Some)
            .map_err(|_| "`cover` is one_frame or all_sky".to_string()),
    }
}

fn uuid_param(params: &Value, name: &str) -> Result<uuid::Uuid, String> {
    params[name]
        .as_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("`{name}` must be a step or layer id"))
}

impl Studio {
    /// Answers the requests the control socket has read, and the captures
    /// the render thread has drawn. Returns whether there was a request,
    /// or a capture is still waiting for its frame: the window is drawn
    /// again then, and not otherwise. This runs many times a second, and
    /// drawing the window each time held a third of a core with no one
    /// asking anything.
    pub(super) fn follow_control(&mut self) -> bool {
        let Some(control) = self.control.as_mut() else {
            return false;
        };
        let requests: Vec<Request> = control.incoming.try_iter().collect();
        let asked = !requests.is_empty();
        for request in requests {
            // What a person changed before the request is their edit, and
            // what the request changes is the program's.
            self.note_edit();
            let before = self.history_counts();
            self.editing = super::history::Maker::Mcp;
            let answer = self.handle(&request.method, &request.params, &request.reply);
            self.note_edit();
            self.editing = super::history::Maker::Person;
            let done = !matches!(answer, Some(Err(_)));
            self.note_mcp_request(&request.method, &request.params, done, before);
            if let Some(answer) = answer {
                let _ = request.reply.send(answer);
            }
        }
        self.follow_captures();
        asked
            || self
                .control
                .as_ref()
                .is_some_and(|control| !control.captures.is_empty())
    }

    /// One request's answer, or `None` when it is answered later.
    fn handle(
        &mut self,
        method: &str,
        params: &Value,
        reply: &Reply,
    ) -> Option<Result<Value, String>> {
        Some(match method {
            "info" => Ok(self.control_info()),
            "state" => Ok(self.control_state()),
            "busy" => Ok(json!({ "busy": self.busy() })),
            // The problems the ⚠ mark counts; `open` opens or closes their
            // list.
            "problems" => {
                if let Some(open) = params["open"].as_bool() {
                    self.problems_open = open;
                }
                Ok(json!({
                    "open": self.problems_open,
                    "opening_another_picture": self.opening_another_picture(),
                    "problems": self
                        .problems()
                        .into_iter()
                        .map(|problem| json!({ "what": problem.what, "detail": problem.detail }))
                        .collect::<Vec<_>>(),
                }))
            }
            // How far what the canvas resolved from patches of the picture
            // was from what the whole picture gives, and whether the canvas
            // draws with the whole picture's values.
            "resolve_parity" => Ok(self.exact.report()),
            "select" => serde_json::from_value::<Row>(params["row"].clone())
                .map_err(|error| format!("`row` is not a row: {error}"))
                .map(|row| {
                    // Selecting a row draws it.
                    self.select(row);
                    json!({ "selected": self.selected })
                }),
            "set_split" => serde_json::from_value::<Split>(params["split"].clone())
                .map_err(|error| format!("`split` is not a split: {error}"))
                .map(|split| {
                    self.set_split(split);
                    json!({ "split": split })
                }),
            // The second window: open or closed, what it shows and how its
            // canvas is divided.
            "set_second_window" => self.control_set_second(params),
            "set_step" => self.control_set_step(params),
            "move_layer" => match uuid_param(params, "layer") {
                Ok(id) => {
                    let up = params["up"].as_bool().unwrap_or(true);
                    let moved = self.document.step_layer(id, up);
                    self.refresh_canvas();
                    Ok(json!({ "moved": moved }))
                }
                Err(error) => Err(error),
            },
            // Types `value` into the slider on screen whose label starts
            // with `name`, as a click on its number and Return do. With no
            // name, lists the sliders' labels.
            "type_slider" => match (params["name"].as_str(), params["value"].as_f64()) {
                (Some(name), Some(value)) => match self.type_slider_named(name, value) {
                    Some(label) => Ok(json!({ "was": label })),
                    None => Err(format!("no slider on screen starts with `{name}`")),
                },
                _ => Ok(json!({ "sliders": self.slider_labels_shown() })),
            },
            // What the Seiza models run on, as Settings › Models sets it:
            // `both` true for the GPU and the Neural Engine at once.
            "model_engines" => {
                if let Some(both) = params["both"].as_bool() {
                    self.choose_both_engines(both);
                }
                Ok(json!({
                    "both": super::model_settings::both_engines(),
                    "offered": super::model_settings::offers_both_engines(),
                }))
            }
            // The canvas's sample precision, as Settings sets it: `float`
            // for 32-bit samples.
            "canvas_samples" => {
                if let Some(float) = params["float"].as_bool() {
                    self.choose_float_tiles(float);
                }
                Ok(json!({ "float": self.canvas_is_float() }))
            }
            // The Colors settings, as Settings sets them: `new_rgb` and
            // `picker`, each `output` for the picture's Color space or
            // `working` for Rec. 2020.
            "color_settings" => {
                use psf_studio_core::studio::layer_color::ColorRange;
                let range = |name: &str| -> Result<Option<ColorRange>, String> {
                    match params[name].as_str() {
                        None => Ok(None),
                        Some(word) => ColorRange::from_word(word)
                            .map(Some)
                            .ok_or_else(|| format!("`{name}` is `output` or `working`, not `{word}`")),
                    }
                };
                match (range("new_rgb"), range("picker")) {
                    (Ok(new_rgb), Ok(picker)) => {
                        if let Some(new_rgb) = new_rgb {
                            self.choose_new_layer_colors(new_rgb);
                        }
                        if let Some(picker) = picker {
                            self.choose_picker_colors(picker);
                        }
                        Ok(json!({
                            "new_rgb": self.canvas_settings.new_layer_colors.as_word(),
                            "picker": self.canvas_settings.picker_colors.as_word(),
                        }))
                    }
                    (Err(why), _) | (_, Err(why)) => Err(why),
                }
            }
            // Opens the menu a right click on the layer's row opens, at the
            // window point `x`, `y`; with no layer, closes it.
            "layer_menu" => {
                self.layer_menu = uuid_param(params, "layer").ok().map(|layer| {
                    let at = |name: &str| gpui::px(params[name].as_f64().unwrap_or(120.0) as f32);
                    (layer, gpui::point(at("x"), at("y")))
                });
                Ok(json!({ "open": self.layer_menu.is_some() }))
            }
            // Opens the menu a right click on a step's row opens, for the
            // row `row` (as `select` takes one), at the window point `x`,
            // `y`; with no row, closes it.
            "step_menu" => {
                let row = serde_json::from_value::<Row>(params["row"].clone()).ok();
                if let Some(row) = &row {
                    self.select(row.clone());
                }
                self.step_menu = row.map(|row| {
                    let at = |name: &str| gpui::px(params[name].as_f64().unwrap_or(120.0) as f32);
                    (row, gpui::point(at("x"), at("y")))
                });
                Ok(json!({ "open": self.step_menu.is_some() }))
            }
            // Opens the color picker of the layer `layer` at the window point
            // `x`, `y`, as its swatch does; with no layer, closes it. With
            // `hue` and `saturation`, a place in the field from 0 to 1, the
            // picker is pressed there; with `into`, "output" or "screen", its
            // Fit output or Fit screen button is clicked.
            // Gives what the picker reports of the layer's color.
            "color_picker" => self.control_color_picker(params),
            // Marks where the layer `dragged` would go if dropped on the row
            // of `over`, on its lower half when `lower`, as a drag over that
            // row does; with no `over`, takes the mark away.
            "drag_over" => {
                let over = uuid_param(params, "over").ok();
                self.drop_lower =
                    over.map(|over| (over, params["lower"].as_bool().unwrap_or(false)));
                self.drop_dragged = over.and(uuid_param(params, "dragged").ok());
                Ok(json!({ "marked": self.drop_lower.is_some() }))
            }
            // Sets a setting of the selected step from the picture at the
            // document pixel `x`, `y`, as its eyedropper and a click do:
            // `setting` is a stretch setting's key, such as
            // `symmetry_point`, `starts_at` for a Multiscale HDR or an HDR
            // to SDR step, `protect_below` for a Multiscale HDR step on dark
            // structure, or `range_low` or `range_high`.
            "pick" => {
                let slider = match params["setting"].as_str() {
                    Some("range_low") => Some(super::SliderId::RangeLow),
                    Some("range_high") => Some(super::SliderId::RangeHigh),
                    Some(key) if crate::multiscale_step::BRIGHTNESSES.contains(&key) => self
                        .selected_step()
                        .and_then(|step| self.document.step(step))
                        .and_then(|(_, step)| {
                            crate::multiscale_step::brightness(step.kind.name(), &settings_of(step))
                        })
                        .filter(|(_, control)| control.key == key)
                        .map(|(index, _)| super::SliderId::FinishParam(index)),
                    Some(key) => self
                        .selected_step()
                        .and_then(|step| self.document.step(step))
                        .and_then(|(_, step)| {
                            let kind = settings_of(step)["model"]["type"].as_str()?.to_string();
                            super::panes::stretch_settings(&kind)
                                .iter()
                                .position(|(name, _, _, _)| *name == key)
                        })
                        .map(super::SliderId::StretchParam),
                    None => None,
                };
                match (slider, params["x"].as_f64(), params["y"].as_f64()) {
                    (Some(slider), Some(x), Some(y)) if self.pickable(slider).is_some() => {
                        self.arm_pick(Some(slider));
                        self.pick_at([x, y])
                            .map(|brightness| json!({ "brightness": brightness }))
                    }
                    (Some(_), Some(_), Some(_)) | (None, _, _) => {
                        Err("the selected step has no such setting to pick".to_string())
                    }
                    _ => Err("`x` and `y` are needed".to_string()),
                }
            }
            // The histogram's scale: `log` for a logarithmic one. Its
            // counts are in `state`, with the median and mean luminance.
            "histogram" => {
                if let Some(log) = params["log"].as_bool() {
                    self.histogram_log = log;
                }
                // `large` shows or hides the larger chart, as the pointer
                // over the inspector's chart does.
                if let Some(large) = params["large"].as_bool() {
                    self.histogram_hovered = large;
                }
                Ok(json!({ "log": self.histogram_log, "large": self.histogram_hovered }))
            }
            // Opens or closes the View stretch panel: `open`.
            "view_stretch" => {
                if params["open"].as_bool().unwrap_or(true) != self.view_stretch_open {
                    self.toggle_view_stretch();
                }
                // `type`, when given, chooses the view stretch, as the
                // panel's menu does.
                if let Some(kind) = params["type"].as_str() {
                    self.view_stretch = super::panes::new_stretch(kind);
                    self.refresh_canvas();
                }
                Ok(json!({ "open": self.view_stretch_open, "stretch": self.view_stretch }))
            }
            "crop" => self.control_crop(params),
            "show_clipping" => {
                let on = params["on"].as_bool().unwrap_or(true);
                self.canvas.edit(|canvas| {
                    canvas.show_clipping = on;
                    canvas.show_hdr_range &= !on;
                    if on {
                        canvas.show_gamut = None;
                    }
                });
                Ok(json!({ "show_clipping": on }))
            }
            // Marks what is out of gamut, as Out of gamut in the top bar
            // does: what the picture's Color space lacks, and what the
            // screen lacks.
            "show_gamut" => {
                let on = params["on"].as_bool().unwrap_or(true);
                if on != self.canvas.read(|shared| shared.canvas.show_gamut.is_some()) {
                    self.toggle_gamut();
                }
                Ok(json!({ "show_gamut": on }))
            }
            // The colors an export has, and the screen's: `space`
            // (display_p3, srgb, adobe_rgb or rec2020) and `intent`
            // (relative or perceptual) as the Export settings choose them,
            // `screen_intent`, how the canvas reaches the screen's gamut,
            // and `proof`, whether the canvas shows an export's colors.
            // `panel` opens or closes the Proof panel. Answers with all of
            // them, and with `screen`, the screen's own space.
            "color_space" => self.control_color_space(params),
            // The map of a stack's signal to noise over the picture, and the
            // stacks' numbers in the loupe, as Signal to noise and Loupe
            // numbers in the top bar show them.
            "signal_map" => self.control_signal(params),
            // Marks what of an HDR picture is brighter than SDR white, as
            // In HDR range in the top bar does.
            "show_hdr_range" => {
                let on = params["on"].as_bool().unwrap_or(true);
                self.canvas.edit(|canvas| {
                    canvas.show_hdr_range = on;
                    canvas.show_clipping &= !on;
                    if on {
                        canvas.show_gamut = None;
                    }
                });
                Ok(json!({ "show_hdr_range": on }))
            }
            "set_view" => {
                let fit = params["fit"].as_bool().unwrap_or(false);
                let center = serde_json::from_value::<[f64; 2]>(params["center"].clone()).ok();
                let zoom = params["zoom"].as_f64();
                let view = self.canvas.edit(|canvas| {
                    if fit {
                        canvas.fit();
                    }
                    if let Some(center) = center {
                        canvas.view.center = center;
                    }
                    if let Some(zoom) = zoom {
                        canvas.view.zoom = canvas.allowed_zoom(zoom);
                    }
                    canvas.view
                });
                let turn = self.canvas.read(|shared| shared.canvas.turn);
                Ok(json!({ "center": view.center, "zoom": view.zoom, "turn": turn }))
            }
            "loupe" => {
                let on = params["on"].as_bool().unwrap_or(true);
                self.set_loupe(on);
                let pixel = (params["x"].as_u64(), params["y"].as_u64());
                if let (true, (Some(x), Some(y))) = (on, pixel) {
                    self.loupe_at = None;
                    self.ask_loupe(Some(super::loupe::LoupeRequest {
                        pane: params["pane"].as_u64().unwrap_or(0) as usize,
                        pixel: [x as u32, y as u32],
                    }));
                }
                Ok(json!({ "loupe": on }))
            }
            // The brush in hand, as the Tools controls and the pointer set
            // it: `tool` ("pan", "brush" or "heal"), `size` (the radius in
            // points on screen), `feather` (0 to 1), and `at`, the document
            // pixel the pointer is over, or null for off the canvas.
            "brush" => {
                let tool = match params["tool"].as_str() {
                    Some("pan") => Ok(Some(super::Tool::Pan)),
                    Some("brush") if self.can_mask() => Ok(Some(super::Tool::Brush)),
                    Some("brush") => Err("the selected row has no mask to paint".to_string()),
                    Some("heal") => Ok(Some(super::Tool::Heal)),
                    Some("gradient") if self.gradient_target().is_some() => {
                        Ok(Some(super::Tool::Gradient))
                    }
                    Some("gradient") => Err("the selected row takes no gradient".to_string()),
                    Some("highlight") => Ok(Some(super::Tool::Highlight)),
                    Some(other) => Err(format!(
                        "`{other}` is not pan, brush, heal, gradient or highlight"
                    )),
                    None => Ok(None),
                };
                match tool {
                    Ok(tool) => {
                        if let Some(tool) = tool {
                            self.tool = tool;
                        }
                        if let Some(size) = params["size"].as_f64() {
                            self.brush_size =
                                (size as f32).clamp(super::brush::SMALLEST, super::brush::LARGEST);
                        }
                        if let Some(feather) = params["feather"].as_f64() {
                            self.brush_feather = (feather as f32).clamp(0.0, 1.0);
                        }
                        if let Some(opacity) = params["opacity"].as_f64() {
                            self.brush_opacity = (opacity as f32).clamp(0.01, 1.0);
                        }
                        if let Some(at) = params.get("at") {
                            self.brush_at = serde_json::from_value(at.clone()).ok();
                        }
                        // Where heal strokes copy from: [dx, dy], or "auto".
                        match &params["heal_offset"] {
                            serde_json::Value::Null => {}
                            other => {
                                self.heal_offset = serde_json::from_value(other.clone()).ok();
                                self.heal_source = None;
                            }
                        }
                        if let Some(matched) = params["heal_matched"].as_bool() {
                            self.heal_matches = matched;
                        }
                        self.refresh_canvas();
                        Ok(self.control_brush())
                    }
                    Err(error) => Err(error),
                }
            }
            "export" => match params["path"].as_str() {
                Some(path) => {
                    let format = params["format"]
                        .as_str()
                        .and_then(|format| {
                            super::export::EXPORT_FORMATS
                                .iter()
                                .find(|(known, _)| *known == format)
                                .map(|(known, _)| *known)
                        })
                        .unwrap_or_else(|| self.export_format());
                    let path = super::export::with_format(PathBuf::from(path), format);
                    // With `side`, a smaller copy that many pixels long.
                    if let Some(side) = params.get("side") {
                        self.export_side = side
                            .as_u64()
                            .filter(|side| *side > 0)
                            .map(|side| side as usize);
                    }
                    // With `row`, what the selected row's pane shows; the
                    // final picture otherwise.
                    let place = if params["row"].as_bool().unwrap_or(false) {
                        self.selected_place()
                    } else {
                        Place::Final
                    };
                    if let Err(reason) = self.start_export_of(path.clone(), None, place) {
                        self.tell_export(&reason);
                    }
                    Ok(json!({ "path": path, "status": self.export_line }))
                }
                None => Err("`path` is needed".to_string()),
            },
            // Adds a layer on top of every layer that shows the image file
            // at `path`, named `name` when given. The file is copied and
            // read on a thread of its own: `busy` is empty once the layer
            // is there, and `status` says why a file was refused.
            "add_file_layer" => match params["path"].as_str() {
                Some(path) => self
                    .add_file_layer(
                        PathBuf::from(path),
                        params["name"].as_str().map(str::to_string),
                        super::file_layers::Then::Nothing,
                    )
                    .map(|()| json!({ "started": true })),
                None => Err("`path` (an image file) is needed".to_string()),
            },
            // Makes the image file at `path` the reference image of the
            // Background extraction step `step`, whose method is
            // Multiscale: the file is copied into the picture's folder,
            // and plate solved when its header has no plate solution,
            // before this answers. With no `path`, the step's reference
            // image is removed.
            "set_background_reference" => uuid_param(params, "step").and_then(|step| {
                self.background_reference_from(step, params["path"].as_str().map(Path::new))
                    .map(|()| {
                        self.refresh_canvas();
                        json!({ "status": self.run_status() })
                    })
            }),
            // Exports a picture for an external editor and adds the layer
            // that shows the file: the final picture, or with `row` what
            // the selected row's pane shows. With `layer`, the file that
            // file layer follows, with no export. The file opens in the
            // editor only with `launch`, so a test can write the file
            // itself. Answers with the file.
            "open_in_editor" => {
                let launch = params["launch"].as_bool().unwrap_or(false);
                let opened = if params.get("layer").is_some_and(|layer| !layer.is_null()) {
                    uuid_param(params, "layer")
                        .and_then(|layer| self.open_layer_in_editor(layer, launch))
                } else {
                    let place = if params["row"].as_bool().unwrap_or(false) {
                        self.selected_place()
                    } else {
                        Place::Final
                    };
                    self.open_in_editor(place, launch)
                };
                opened.map(|path| json!({ "path": path, "launched": launch }))
            }
            // Settings › External editor: `format` (tiff-16, tiff-32, xisf
            // or fits) and `app`, an application's path, or null for the
            // file's default app. Answers with both as they are.
            "editor_settings" => {
                // Both are checked before either is kept, so a refused
                // request changes nothing.
                let format = match params["format"].as_str() {
                    Some(key) => super::editor::EditorFormat::from_key(key).map(Some).ok_or_else(
                        || format!("`format` is tiff-16, tiff-32, xisf or fits, not `{key}`"),
                    ),
                    None => Ok(None),
                };
                let kept = format.and_then(|format| {
                    match params.get("app") {
                        Some(Value::Null) => self.choose_editor_app(None),
                        Some(Value::String(app)) => self.choose_editor_app(Some(app.into())),
                        _ => Ok(()),
                    }?;
                    if let Some(format) = format {
                        self.choose_editor_format(format);
                    }
                    Ok(())
                });
                kept.map(|()| {
                    json!({
                        "format": self.canvas_settings.editor_format,
                        "app": self.canvas_settings.editor_app,
                    })
                })
            }
            // Writes the open picture's workspace to `path`, on a thread
            // of its own: `status` says how it ended.
            "export_workspace" => match params["path"].as_str() {
                Some(path) => self
                    .export_workspace(PathBuf::from(path))
                    .map(|path| json!({ "path": path })),
                None => Err("`path` is needed".to_string()),
            },
            // Opens the workspace at `path` as a new picture.
            "import_workspace" => match params["path"].as_str() {
                Some(path) => self
                    .import_workspace(PathBuf::from(path))
                    .map(|()| json!({ "started": true })),
                None => Err("`path` (a workspace file) is needed".to_string()),
            },
            // The picture's snapshots: each the document and its whole
            // history as they were when it was taken.
            "snapshots" => Ok(self.control_snapshots()),
            "take_snapshot" => {
                let id = self.take_snapshot(params["name"].as_str().map(str::to_string));
                let mut listed = self.control_snapshots();
                listed["taken"] = json!(id.to_string());
                Ok(listed)
            }
            "restore_snapshot" => uuid_param(params, "snapshot").and_then(|id| {
                self.go_to_snapshot(id)?;
                Ok(self.control_snapshots())
            }),
            "delete_snapshot" => uuid_param(params, "snapshot").and_then(|id| {
                if self.delete_snapshot(id) {
                    Ok(self.control_snapshots())
                } else {
                    Err("no snapshot has that id".to_string())
                }
            }),
            "rename_snapshot" => match (uuid_param(params, "snapshot"), params["name"].as_str()) {
                (Ok(id), Some(name)) => {
                    if self.rename_snapshot(id, name) {
                        Ok(self.control_snapshots())
                    } else {
                        Err("no snapshot has that id, or the name is empty".to_string())
                    }
                }
                (Err(error), _) => Err(error),
                (_, None) => Err("`name` is needed".to_string()),
            },
            // Scrolls the tree's rows to their end, where History is, or
            // back to their start.
            "scroll_tree" => match params["to"].as_str() {
                Some("end") => {
                    self.tree_scroll.scroll_to_bottom();
                    Ok(json!({ "to": "end" }))
                }
                Some("start") => {
                    self.tree_scroll.set_offset(gpui::Point::default());
                    Ok(json!({ "to": "start" }))
                }
                _ => Err("`to` is \"start\" or \"end\"".to_string()),
            },
            // Scrolls the video mode's side panel to its end, where Export
            // is, or back to its start.
            "scroll_video_panel" => match params["to"].as_str() {
                Some("end") => {
                    self.video_panel_scroll.scroll_to_bottom();
                    Ok(json!({ "to": "end" }))
                }
                Some("start") => {
                    self.video_panel_scroll.set_offset(gpui::Point::default());
                    Ok(json!({ "to": "start" }))
                }
                _ => Err("`to` is \"start\" or \"end\"".to_string()),
            },
            // The edits made through this socket that the window lists
            // over the canvas, the latest first, and every edit in History
            // with who made it. `shown` shows or hides the list.
            "mcp_edits" => {
                if let Some(shown) = params["shown"].as_bool() {
                    self.mcp_feed.show(shown);
                }
                let (done, undone) = self.history.rows();
                let row = |(words, by): &super::history::EditRow, undone: bool| {
                    json!({ "words": words, "by": by, "undone": undone })
                };
                Ok(json!({
                    "shown": self.mcp_feed.shown(),
                    "arrived": self.mcp_feed.arrived(),
                    "edits": self.mcp_feed.edits().collect::<Vec<_>>(),
                    "history": done
                        .iter()
                        .map(|edit| row(edit, false))
                        .chain(undone.iter().map(|edit| row(edit, true)))
                        .collect::<Vec<_>>(),
                }))
            }
            "undo" | "redo" => {
                if method == "undo" {
                    self.undo();
                } else {
                    self.redo();
                }
                Ok(json!({
                    "can_undo": self.history_can(false),
                    "can_redo": self.history_can(true),
                }))
            }
            // A Linear step moved past its neighbour in one input's list.
            "move_step" => match (
                params["step"]
                    .as_str()
                    .and_then(|id| id.parse::<uuid::Uuid>().ok()),
                params["channel"].as_str(),
            ) {
                (Some(step), Some(channel)) => {
                    let later = params["later"].as_bool().unwrap_or(true);
                    let moved = crate::studio_model::move_linear_step(
                        &mut self.document,
                        step,
                        channel,
                        later,
                    );
                    self.refresh_canvas();
                    Ok(json!({ "moved": moved }))
                }
                _ => Err("`step` (an id) and `channel` are needed".to_string()),
            },
            // Where a step can apply, as the inspector's Applies to lists
            // it: each place with its label and whether the step is there
            // now. `input` is the input a step of the inputs is listed
            // under.
            "step_targets" => uuid_param(params, "step").map(|step| {
                let choices: Vec<Value> = self
                    .document
                    .step_targets(step, params["input"].as_str())
                    .into_iter()
                    .map(|choice| {
                        json!({
                            "target": choice.target,
                            "label": choice.label,
                            "on": choice.on,
                        })
                    })
                    .collect();
                json!({ "now": self.document.step_target(step), "targets": choices })
            }),
            // Moves a step to apply to `target`, one of `step_targets`, as
            // a click on Applies to does, and selects it where it now is.
            "set_step_target" => uuid_param(params, "step").and_then(|step| {
                let target: crate::studio_model::StepTarget =
                    serde_json::from_value(params["target"].clone())
                        .map_err(|error| format!("`target` is not a target: {error}"))?;
                let row = self
                    .document
                    .set_step_target(step, params["input"].as_str(), &target)
                    .map_err(|error| error.to_string())?;
                self.selected = row.clone();
                self.refresh_canvas();
                Ok(json!({ "selected": row }))
            }),
            // Moves a Star removal step to run before the stretch, on the
            // linear inputs, or after it, on the layers as they are drawn:
            // the step's Removes stars choice. `runs` is `before_stretch` or
            // `after_stretch`.
            "set_star_removal_runs" => uuid_param(params, "step").and_then(|step| {
                let runs: crate::studio_model::StarRemovalRuns =
                    serde_json::from_value(params["runs"].clone()).map_err(|_| {
                        "`runs` is `before_stretch` or `after_stretch`".to_string()
                    })?;
                self.set_star_removal_runs(step, runs)?;
                self.refresh_canvas();
                Ok(json!({ "selected": self.selected, "runs": runs }))
            }),
            // Whether a group of layers that shows a whole group of stacks
            // is stretched after its linear inputs are combined (`after`),
            // or each input is stretched first: the group's Stretch choice.
            "set_stretch_place" => uuid_param(params, "layer").and_then(|layer| {
                let after = params["after"]
                    .as_bool()
                    .ok_or_else(|| "`after` (true or false) is needed".to_string())?;
                if !self.document.set_stretch_after_combining(layer, after) {
                    return Err(
                        "that layer is not a group that shows a whole group of stacks and nothing else"
                            .to_string(),
                    );
                }
                self.refresh_canvas();
                Ok(json!({ "after": self.document.stretches_after_combining(layer) }))
            }),
            // Sets whether the layer or group `layer` shows its input
            // before the input's stretch, as its Input shown choice does.
            "set_before_stretch" => uuid_param(params, "layer").and_then(|layer| {
                let before = params["before"]
                    .as_bool()
                    .ok_or_else(|| "`before` (true or false) is needed".to_string())?;
                if !self.document.set_before_stretch(layer, before) {
                    return Err(
                        "that layer has no Output stretch of its own that is on, so nothing would stretch it"
                            .to_string(),
                    );
                }
                self.refresh_canvas();
                Ok(json!({ "second_stretches": self.control_second_stretches() }))
            }),
            // Starts Match at the edge for `layer`, as the layer's button
            // does. It ends on its own: `state` lists it under
            // `edge_match` and in `busy` while it runs, and its `status`
            // then says what was set.
            "match_edge" => uuid_param(params, "layer").and_then(|layer| {
                self.start_edge_match(layer)?;
                Ok(json!({ "started": true, "status": self.edge_match_line }))
            }),
            "stop_match_edge" => {
                let running = self.edge_matching().is_some();
                self.stop_edge_match();
                Ok(json!({ "was_running": running }))
            }
            // Links the first stretches of `inputs`, so they are worked
            // out from those inputs together and share their settings: the
            // settings of the first input given.
            "link_stretches" => {
                let inputs: Vec<String> = params["inputs"]
                    .as_array()
                    .map(|inputs| {
                        inputs
                            .iter()
                            .filter_map(|input| input.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if self.document.link_stretches(&inputs) {
                    self.refresh_canvas();
                    Ok(json!({ "stretch_links": self.document.stretch_links() }))
                } else {
                    Err(
                        "`inputs` must be two or more different inputs, each with a Stretch step"
                            .to_string(),
                    )
                }
            }
            // Takes `input` out of the group its first stretch is linked
            // in.
            "unlink_stretch" => {
                let input = params["input"].as_str().unwrap_or_default();
                if self.document.unlink_stretch(input) {
                    self.refresh_canvas();
                    Ok(json!({ "stretch_links": self.document.stretch_links() }))
                } else {
                    Err(format!("the stretch of `{input}` is not linked"))
                }
            }
            // A processing tool added as a step of an input or of a color
            // group, where a new tool goes.
            // The stack files of the open picture as Setup lists them,
            // each with what it holds. `add` puts files on the list, as
            // Add input from a file does for a file that needs a choice.
            // `set` changes a listed file: `file`, with `holds` (stack,
            // stars or comet) and, for a file the picture does not have
            // yet, `channel`. `discard` true reads the list from the
            // picture again, and `apply` true prepares the picture again
            // from the list, as Prepare the picture again does.
            "picture_files" => {
                if let Ok(files) = serde_json::from_value::<Vec<PathBuf>>(params["add"].clone())
                    && !files.is_empty()
                {
                    self.add_picture_files(files);
                }
                if params["discard"] == true {
                    self.discard_picture_file_changes();
                }
                let set = &params["set"];
                if let Some(file) = set["file"].as_str().map(PathBuf::from) {
                    self.follow_picture_files();
                    let holds = match &set["holds"] {
                        Value::Null => None,
                        holds => match serde_json::from_value::<super::open::Holds>(holds.clone())
                        {
                            Ok(holds) => Some(holds),
                            Err(_) => {
                                return Some(Err("`holds` is stack, stars or comet".to_string()));
                            }
                        },
                    };
                    let role = match set["channel"].as_str() {
                        Some(channel) => match super::new_picture::role_named(channel) {
                            Some(role) => Some(role),
                            None => {
                                return Some(Err(format!(
                                    "{channel} is not a channel: luminance, red, green, blue, ha, oiii or sii"
                                )));
                            }
                        },
                        None => None,
                    };
                    let found = self.set_listed_file(
                        super::new_picture::Listed::OpenPicture,
                        &file,
                        |chosen| {
                            if let Some(holds) = holds
                                && !chosen.shown
                            {
                                chosen.holds = holds;
                            }
                            if role.is_some() && !chosen.kept {
                                chosen.role = role;
                            }
                        },
                    );
                    if !found {
                        return Some(Err(format!(
                            "{} is not one of the picture's stack files",
                            file.display()
                        )));
                    }
                }
                match cover_of(params) {
                    Ok(Some(cover)) => {
                        self.set_cover(super::new_picture::Listed::OpenPicture, cover)
                    }
                    Ok(None) => {}
                    Err(why) => return Some(Err(why)),
                }
                if params["apply"] == true && !self.apply_picture_files() {
                    return Some(Err(self.run_status().to_string()));
                }
                Ok(self.control_picture_files())
            }
            // Adds a stack file to the open picture as a new input, with
            // `stars` as the stars of one of its inputs, or with `comet`
            // as the stack of one of its inputs made on the comet. Add
            // input from a file does this for a file that needs no choice.
            "add_input_file" => match params["path"].as_str() {
                Some(path) => {
                    let kind = if params["stars"].as_bool().unwrap_or(false) {
                        super::tree::AddedFile::Stars
                    } else if params["comet"].as_bool().unwrap_or(false) {
                        super::tree::AddedFile::Comet
                    } else {
                        super::tree::AddedFile::Stack
                    };
                    Ok(json!({ "started": self.add_input_file(path.into(), kind) }))
                }
                None => Err("`path` is needed".to_string()),
            },
            "add_tool" => match (params["band"].as_str(), params["provider"].as_str()) {
                (Some(band), Some(provider)) => {
                    let tool = json!({
                        "provider": provider,
                        "parameters": params.get("parameters").cloned().unwrap_or_else(|| json!({})),
                    });
                    let step = crate::studio_model::tool_step(tool);
                    let id = step.id;
                    let target = self.document.input_target(Some(band));
                    match self.document.add_step(&target, step, &Default::default()) {
                        Ok(_) => {
                            self.refresh_canvas();
                            let index = self
                                .document
                                .stage(StageKind::Linear)
                                .steps
                                .iter()
                                .position(|step| step.id == id);
                            Ok(json!({ "step": id.to_string(), "index": index }))
                        }
                        Err(error) => Err(error.to_string()),
                    }
                }
                _ => Err("`band` and `provider` are needed".to_string()),
            },
            // A step added at the end of a stage, as the inspector's Add
            // step does: a Finish step, a stretch of an input, and so on.
            "add_step" => {
                let stage = params["stage"]
                    .as_str()
                    .ok_or_else(|| "`stage` is needed".to_string())
                    .and_then(|stage| {
                        stage
                            .parse::<StageKind>()
                            .map_err(|error| error.to_string())
                    });
                let operation = params["operation"].as_str();
                match (stage, operation) {
                    (Ok(stage), Some(operation)) => {
                        // An adjustment works on display samples wherever
                        // it is added: on an input it follows the stretch.
                        let adjustment = crate::studio_model::addable_picture_steps()
                            .iter()
                            .any(|(name, _)| *name == operation);
                        let accepts = if stage.works_on() == crate::image_steps::Domain::Linear
                            && !adjustment
                        {
                            crate::image_steps::Accepts::Either
                        } else {
                            crate::image_steps::Accepts::Display
                        };
                        let given = params.get("settings").is_some_and(|given| !given.is_null());
                        let mut step = StepRecord::new(StepKind::Operation {
                            operation: operation.to_string(),
                            accepts,
                            // The settings given, with the value the step
                            // runs with for each one left out; with none
                            // given, the settings a new step starts with.
                            settings: match params.get("settings").filter(|given| !given.is_null())
                            {
                                Some(given) => {
                                    crate::studio_model::filled_settings(operation, given)
                                }
                                None if operation == flow_operations::STRETCH => {
                                    self.document.new_stretch_settings(params["band"].as_str())
                                }
                                None => crate::studio_model::starting_settings(operation),
                            },
                        });
                        // A layer's own step, given the layer.
                        let layer = params["layer"]
                            .as_str()
                            .and_then(|id| id.parse::<uuid::Uuid>().ok());
                        let mask = params
                            .get("mask")
                            .filter(|mask| !mask.is_null())
                            .map(|mask| serde_json::from_value(mask.clone()));
                        match mask {
                            Some(Err(error)) => Err(format!("`mask` is not a mask: {error}")),
                            mask => {
                                step.mask = mask.and_then(Result::ok);
                                // An adjustment of a group of inputs that
                                // works on them combined.
                                step.combined = params["combined"].as_bool().unwrap_or(false);
                                let id = step.id;
                                // With no settings given, a step whose
                                // start is measured from the picture
                                // starts as the menus start it.
                                if !given {
                                    step = Self::start_measured(step);
                                }
                                // Where the step applies: one layer, the
                                // picture, or the inputs its band names.
                                // The document puts it where a new step of
                                // its kind goes, as the menus do.
                                use crate::studio_model::{Row, StepTarget};
                                let inserted = match layer {
                                    Some(layer) => self.document.add_step(
                                        &StepTarget::Own(layer),
                                        step,
                                        &Default::default(),
                                    ),
                                    None if stage == StageKind::Finish => self.document.add_step(
                                        &StepTarget::Beneath(None),
                                        step,
                                        &Default::default(),
                                    ),
                                    None if matches!(
                                        stage,
                                        StageKind::Linear | StageKind::Stretch
                                    ) =>
                                    {
                                        let target =
                                            self.document.input_target(params["band"].as_str());
                                        self.document.add_step(&target, step, &Default::default())
                                    }
                                    None => self
                                        .document
                                        .insert_step(stage, usize::MAX, step)
                                        .map(|()| Row::Final),
                                }
                                .map(|row| {
                                    let layer = match row {
                                        Row::Layer(layer) => Some(layer),
                                        _ => None,
                                    };
                                    self.measure_added(id, row);
                                    layer
                                });
                                match inserted {
                                    Ok(layer) => {
                                        self.refresh_canvas();
                                        Ok(json!({
                                            "step": id.to_string(),
                                            "layer": layer.map(|layer| layer.to_string()),
                                        }))
                                    }
                                    Err(error) => Err(error.to_string()),
                                }
                            }
                        }
                    }
                    (Err(error), _) => Err(error),
                    (_, None) => Err("`operation` is needed".to_string()),
                }
            }
            // One stroke of the mask brush on the selected row's mask, as
            // the brush paints it: `points` in document pixels, `radius`,
            // `hardness`, `opacity` (1 when not given) and `erase`.
            "paint" => self.control_paint(params),
            // A gradient of the selected row's mask, as the Gradient tool
            // draws it: `shape` ("linear" or "radial"), `from` and `to` in
            // document pixels (a linear gradient's start and end, or a
            // radial one's centre and a corner of its box), `subtract`, and
            // `strength` (1 when not given).
            "gradient" => {
                let point = |key: &str| -> Option<[f64; 2]> {
                    Some([params[key].get(0)?.as_f64()?, params[key].get(1)?.as_f64()?])
                };
                let (Some(from), Some(to)) = (point("from"), point("to")) else {
                    return Some(Err("`from` and `to` (each [x, y]) are needed".to_string()));
                };
                if self.gradient_target().is_none() {
                    return Some(Err("the selected row takes no gradient".to_string()));
                }
                self.gradient_radial = params["shape"].as_str() == Some("radial");
                self.gradient_removes = params["subtract"].as_bool().unwrap_or(false);
                // How strongly the gradient applies where it is full, 0.01
                // to 1; full when not given.
                self.gradient_strength = params["strength"]
                    .as_f64()
                    .map_or(1.0, |strength| super::gradient::strength_at(strength as f32));
                self.add_drawn_gradient(from, to);
                self.refresh_canvas();
                match self.stroke_refused.clone() {
                    Some(refused) => Err(refused),
                    None => Ok(json!({
                        "selected": self.selected,
                        "gradients": self.selected_gradients(),
                    })),
                }
            }
            // A heal stroke, as the Heal tool paints it where the selection
            // is: `points` in document pixels, `radius`, `hardness` (where
            // the stroke's edge starts to fade, as a share of the radius),
            // and `offset`, where it copies from relative to each healed
            // pixel.
            "heal" => {
                let points: Option<Vec<[f32; 2]>> =
                    serde_json::from_value(params["points"].clone()).ok();
                match points.filter(|points| !points.is_empty()) {
                    Some(points) => {
                        let radius = super::mask_view::stroke_radius(params["radius"].as_f64());
                        // With no `offset`, Seiza chooses the source.
                        let offset: Option<[i64; 2]> =
                            serde_json::from_value(params["offset"].clone()).ok();
                        let matched = params["matched"].as_bool().unwrap_or(true);
                        let hardness = params["hardness"].as_f64().map_or_else(
                            || super::brush::hardness(super::brush::DEFAULT_FEATHER),
                            |hardness| (hardness as f32).clamp(0.0, 1.0),
                        );
                        let stroke = crate::studio_model::Stroke {
                            points,
                            radius,
                            hardness,
                            mode: crate::studio_model::StrokeMode::Add,
                            opacity: None,
                        };
                        match self.add_heal(stroke, offset, matched) {
                            Some(row) => {
                                self.selected = row.clone();
                                self.refresh_canvas();
                                Ok(json!({ "row": row }))
                            }
                            None => Err("the selected row has nothing to heal".to_string()),
                        }
                    }
                    None => Err("`points` (a list of [x, y]) is needed".to_string()),
                }
            }
            // Changes a heal the document has: `offset` [dx, dy] sets where
            // it copies from, "auto" has Seiza choose, and `matched` says
            // whether its copy is matched to the place healed.
            "set_heal" => match params["step"]
                .as_str()
                .and_then(|id| id.parse::<uuid::Uuid>().ok())
            {
                Some(step) => {
                    let offset = match &params["offset"] {
                        serde_json::Value::Null => None,
                        serde_json::Value::String(word) if word == "auto" => Some(None),
                        other => serde_json::from_value::<[i64; 2]>(other.clone())
                            .ok()
                            .map(Some),
                    };
                    if self.change_heal(step, offset, params["matched"].as_bool()) {
                        Ok(json!({ "step": self.document.step(step).map(|(_, step)| step) }))
                    } else {
                        Err("that step is not a heal".to_string())
                    }
                }
                None => Err("`step` (a heal's id) is needed".to_string()),
            },
            "remove_step" => match params["step"]
                .as_str()
                .and_then(|id| id.parse::<uuid::Uuid>().ok())
            {
                Some(step) => {
                    let removed = self.document.remove_step(step).is_some();
                    if self.selected_step() == Some(step) {
                        self.selected = Row::Final;
                    }
                    self.refresh_canvas();
                    Ok(json!({ "removed": removed }))
                }
                None => Err("`step` (an id) is needed".to_string()),
            },
            // A control point added to a Tone curve step at a
            // brightness the step receives, as a pick in the picture adds
            // one: `step` and `brightness`, from 0 to 1.
            "curve_pick" => match (uuid_param(params, "step"), params["brightness"].as_f64()) {
                (Ok(step), Some(brightness)) => {
                    let added = self.add_curve_point_at_brightness(step, brightness as f32);
                    Ok(json!({ "added": added }))
                }
                (Err(error), _) => Err(error),
                (_, None) => Err("`brightness` (0 to 1) is needed".to_string()),
            },
            // A press on the selected Tone curve step's editor and a drag
            // from it, as the pointer makes them: `from`, then each of
            // `to`, places on the curve's graph (the brightness received
            // across, the curve's value up, 0 to 1 inside the square).
            "curve_drag" => {
                let place = |value: &Value| -> Option<[f32; 2]> {
                    Some([value[0].as_f64()? as f32, value[1].as_f64()? as f32])
                };
                let to: Option<Vec<[f32; 2]>> = match &params["to"] {
                    Value::Null => Some(Vec::new()),
                    Value::Array(places) => places.iter().map(place).collect(),
                    _ => None,
                };
                match (place(&params["from"]), to) {
                    (Some(from), Some(to)) => self.control_curve_drag(from, &to),
                    _ => Err("`from` ([x, y]) is needed, and `to` is a list of [x, y]".to_string()),
                }
            }
            "set_headroom" => {
                // A number of stops makes the picture HDR; null makes it SDR.
                let stops = params["stops"]
                    .as_f64()
                    .map(|stops| stops.clamp(0.0, 4.0) as f32);
                self.document.headroom = stops.filter(|stops| *stops > 0.0);
                // The knee, when given, as the HDR block's Knee sets it.
                if let Some(knee) = params["knee"].as_f64() {
                    let (_, _, low, high) = crate::tone_step::HDR_KNEE;
                    self.document.hdr_knee = Some((knee as f32).clamp(low, high));
                }
                self.refresh_canvas();
                Ok(json!({
                    "headroom": self.document.headroom,
                    "knee": self.document.hdr_knee.unwrap_or(crate::tone_step::DEFAULT_HDR_KNEE),
                }))
            }
            // Writes a shared mask as pixel math: `mask`, its id, and
            // `expression`. Answers with the inputs the mask then reads.
            "set_mask_expression" => uuid_param(params, "mask").and_then(|mask| {
                let source = params["expression"].as_str().unwrap_or_default();
                self.document.set_mask_expression(mask, source)?;
                self.refresh_canvas();
                Ok(json!({ "inputs": self.document.mask(mask).map(|mask| mask.inputs.clone()) }))
            }),
            // The galaxies, nebulae and clusters of the object catalog on
            // the open picture, placed by the plate solution it keeps.
            "catalog_objects" => self.control_objects(),
            // Adds a mask of the catalog's `objects`, by id or name, as
            // From catalog does; with none, of the picture's main object.
            // `layer` is put behind it when one is given, and `inverted`
            // uses the mask's inverse. `size` is the share of the
            // catalog's size covered, and `softness` how gradually the
            // edge falls. Answers with the mask's id.
            "add_object_mask" => {
                let ids: Vec<String> =
                    serde_json::from_value(params["objects"].clone()).unwrap_or_default();
                self.control_object_mask(&ids).map(|mask| {
                    if let Some(of) = self
                        .document
                        .mask_mut(mask)
                        .and_then(|mask| mask.objects.as_mut())
                    {
                        let [least, most] = crate::studio_model::ObjectMask::SIZES;
                        if let Some(size) = params["size"].as_f64() {
                            of.size = (size as f32).clamp(least, most);
                        }
                        if let Some(softness) = params["softness"].as_f64() {
                            of.softness = (softness as f32).clamp(0.0, 1.0);
                        }
                    }
                    if let Ok(layer) = uuid_param(params, "layer") {
                        let inverted = params["inverted"].as_bool().unwrap_or(false);
                        self.document
                            .set_layer_shared_mask(layer, Some((mask, inverted)));
                    }
                    self.refresh_canvas();
                    json!({ "mask": mask })
                })
            }
            // The picture's depth planes: the nebulae and dust clouds
            // nearer or farther than its main nebula. With none kept, or
            // when `again` is true, a search starts and the answer is
            // `searching`: it is in `busy` while it runs, so wait until
            // idle and ask again with `start` false, which never starts a
            // search and answers with why the last one found no planes.
            "depth_planes" => {
                let again = params["again"].as_bool().unwrap_or(false);
                let start = params["start"].as_bool().unwrap_or(true);
                self.control_depth_planes(again, start)
            }
            // Stops the search for depth planes. Nothing is changed.
            "stop_depth_planes" => {
                let running = self.finding_depth();
                self.stop_depth_search();
                Ok(json!({ "was_running": running }))
            }
            // The picture's fly-through video and what is known of it.
            // `kind`, fly_through or steps, chooses which of the picture's
            // videos the mode shows. `open` opens the video mode, which
            // prepares the scene, or closes it; `stop`, the id of a stop
            // or of a steps video's key frame, selects it and shows the
            // frame in which the video reaches it; `seconds` shows the
            // frame at that time; `play` plays the video or pauses it.
            // Preparing takes many seconds: wait until Studio is idle and
            // ask again.
            "video" => {
                let kind = params["kind"]
                    .as_str()
                    .map(|key| {
                        super::video::VideoKind::from_key(key).ok_or_else(|| {
                            format!("`{key}` is no kind of video: give fly_through or steps")
                        })
                    })
                    .transpose();
                match kind {
                    Err(why) => Err(why),
                    Ok(kind) => {
                        if let Some(kind) = kind {
                            self.set_video_kind(kind);
                        }
                        match params["open"].as_bool() {
                            Some(true) => self.open_video(),
                            Some(false) => self.close_video(),
                            None => {}
                        }
                        if let Ok(stop) = uuid_param(params, "stop") {
                            self.select_video_mark(stop);
                        }
                        if let Some(seconds) = params["seconds"].as_f64() {
                            self.show_video_at(seconds);
                        }
                        if let Some(play) = params["play"].as_bool()
                            && play != self.video.playing
                        {
                            self.toggle_video_play();
                        }
                        Ok(self.control_video())
                    }
                }
            }
            // Changes the video: `frame` (hd, uhd, square, tall or
            // picture), `fps`, `looped`, `titles`, `labels`, `fine` and
            // `watermark`, each when given. `stops` replaces the list of
            // stops: each has `aim` ([x, y] in the document's pixels, or
            // null for the middle), `fly_in` (0 to 0.95), `zoom`, `turn`
            // in degrees, `travel` and `hold` in seconds, `title` and
            // `depth_pc`; one that gives the `id` of a stop there keeps
            // what it does not give. `kind` chooses the video that shows.
            // `steps` changes the steps video: `frame`, `fps`, `change`
            // (fade or wipe), `titles`, `watermark`, `plan` (true plans
            // the key frames from the picture's steps again) and `keys`,
            // which replaces the key frames: each has `shows` (stacks,
            // finished, or the `step` of one of the video's `points`),
            // `view` (edited, what the step edits as the canvas shows it,
            // or picture, the whole picture), `aim`, `zoom`, `travel`,
            // `hold` and `title`.
            "set_video" => self.control_set_video(params),
            // Replaces the video's stops with a tour of the catalog's
            // objects on the picture; `objects` is how many to visit.
            // With `places`, the tour is of those in place of the
            // catalog's objects: each has `x` and `y`, the pixel of the
            // document at its middle, and may have a `radius` in those
            // pixels, a `width` and `height` in its place, and a
            // `title`. The first three places stay longest. `hold` is
            // the seconds at each place and `motion` how much the camera
            // turns on the way (0 none, 1 as planned without it, 2
            // twice that). The scene must be ready: see `video`.
            "plan_video_tour" => self.control_plan_video_tour(params),
            // The parts of the picture worth a closer view: `detail`, the
            // parts with the most detail, and `objects`, the catalog's
            // objects on it. `zoom` is the zoom a part's size is for and
            // `count` how many parts to give. While the steps video
            // shows, `key`, a key frame's id or its place counted from
            // 1, adds the parts that key frame's steps change most.
            // While the fly-through shows, `tour_objects` are the
            // objects Plan a tour would visit. The scene must be ready.
            "video_interest" => self.control_video_interest(params),
            // Draws one frame of the video to a PNG file: the frame at
            // `seconds`, or the one in which the camera reaches `stop`, an
            // id or a place counted from 1. `side` is the frame's longer
            // side in pixels, and `path` where to save it; without one it
            // goes in the temporary folder. The scene must be ready.
            "video_frame" => self.control_video_frame(params),
            // Starts writing the video: to the video file `path` (.mp4,
            // .mov or .mkv, which needs ffmpeg; `format` is h264, hevc,
            // or hdr for an HDR picture), or as SDR PNG frames into
            // `frames_folder`. Wait until Studio is idle,
            // then read `video` for how it ended.
            "export_video" => self.control_export_video(params),
            // Stops the video being written. No file is kept.
            "stop_video_export" => Ok(json!({ "was_writing": self.stop_video_export() })),
            // Adds a mask of the depth `planes`, by id or name, as From
            // depth does; with none, of the nearest plane. `side`, which
            // is `in_front` or `behind`, makes one mask of every plane on
            // that side of the main nebula instead. `layer` is put behind
            // the mask when one is given, and `inverted` uses the mask's
            // inverse. Answers with the mask's id. The planes must have
            // been found: see `depth_planes`.
            "add_depth_mask" => {
                let planes: Vec<String> =
                    serde_json::from_value(params["planes"].clone()).unwrap_or_default();
                self.control_depth_mask(&planes, params["side"].as_str())
                    .map(|mask| {
                        if let Ok(layer) = uuid_param(params, "layer") {
                            let inverted = params["inverted"].as_bool().unwrap_or(false);
                            self.document
                                .set_layer_shared_mask(layer, Some((mask, inverted)));
                        }
                        self.refresh_canvas();
                        json!({ "mask": mask })
                    })
            }
            // Adds a shared mask computed from `inputs`, as New mask does,
            // and puts `layer` behind it when one is given; `inverted`
            // puts the layer behind the mask's inverse. Answers with the
            // mask's id.
            "add_mask" => {
                match serde_json::from_value::<Vec<String>>(params["inputs"].clone()) {
                    Ok(inputs) if !inputs.is_empty() => {
                        let channels = self.document.channels();
                        match inputs.iter().find(|input| !channels.contains(input)) {
                            Some(unknown) => Err(format!(
                                "there is no input `{unknown}`; the inputs are {}",
                                channels.join(", ")
                            )),
                            None => {
                                let mask = self
                                    .document
                                    .add_mask(crate::studio_model::SharedMask::new(inputs));
                                if let Ok(layer) = uuid_param(params, "layer") {
                                    let inverted = params["inverted"].as_bool().unwrap_or(false);
                                    self.document
                                        .set_layer_shared_mask(layer, Some((mask, inverted)));
                                }
                                self.refresh_canvas();
                                Ok(json!({ "mask": mask }))
                            }
                        }
                    }
                    _ => Err("`inputs` must list at least one input by name".to_string()),
                }
            }
            // Sets a shared mask's adjustments: `mask`, its id, and any of
            // `reach`, `grow` (pixels; below 0 shrinks) and `smoothing`
            // (pixels). Answers with the three as they then are.
            "set_mask" => uuid_param(params, "mask").and_then(|id| {
                let mask = self
                    .document
                    .mask_mut(id)
                    .ok_or("the picture has no such mask")?;
                if let Some(reach) = params["reach"].as_f64() {
                    mask.reach = (reach as f32).clamp(0.25, 4.0);
                }
                if let Some(grow) = params["grow"].as_f64() {
                    let most = crate::studio_model::SharedMask::MOST_GROW;
                    mask.grow = (grow as f32).clamp(-most, most);
                }
                if let Some(smoothing) = params["smoothing"].as_f64() {
                    mask.smoothing = (smoothing as f32).clamp(0.0, 32.0);
                }
                let answer = json!({
                    "reach": mask.reach,
                    "grow": mask.grow,
                    "smoothing": mask.smoothing,
                });
                self.refresh_canvas();
                Ok(answer)
            }),
            // Makes a shared mask select a range of color, as Select a
            // color does: `mask`, its id, and any of `hue` and `width`
            // (degrees), `saturation` and `brightness` (the least and the
            // greatest of each), `softness` (0 to 1) and `inputs` (the three inputs read as
            // red, green and blue). What is not given stays as the mask
            // has it, or as a new range starts. Answers with the range and
            // the pixel math written from it.
            "set_mask_color" => uuid_param(params, "mask").and_then(|id| {
                let mut range = self
                    .document
                    .mask(id)
                    .ok_or("the picture has no such mask")?
                    .color_range()
                    .cloned()
                    .or_else(|| self.document.starting_color_range())
                    .ok_or("the picture has fewer than two inputs, so no color to select")?;
                if let Some(hue) = params["hue"].as_f64() {
                    range.hue = hue as f32;
                }
                if let Some(width) = params["width"].as_f64() {
                    range.width = width as f32;
                }
                if let Some(softness) = params["softness"].as_f64() {
                    range.softness = softness as f32;
                }
                if !params["saturation"].is_null() {
                    range.saturation = serde_json::from_value(params["saturation"].clone())
                        .map_err(|error| format!("`saturation` is not two numbers: {error}"))?;
                }
                if !params["brightness"].is_null() {
                    range.brightness = serde_json::from_value(params["brightness"].clone())
                        .map_err(|error| format!("`brightness` is not two numbers: {error}"))?;
                }
                if !params["inputs"].is_null() {
                    range.inputs = serde_json::from_value(params["inputs"].clone())
                        .map_err(|error| format!("`inputs` is not three input names: {error}"))?;
                }
                self.document.set_mask_color(id, range)?;
                self.refresh_canvas();
                let mask = self.document.mask(id);
                Ok(json!({
                    "range": mask.and_then(|mask| mask.color_range()),
                    "expression": mask.map(|mask| mask.pixel_math()),
                }))
            }),
            // Writes one channel of a Pixel math step: `step`, its id,
            // `channel` (red, green or blue) and `expression`.
            "set_pixel_math" => uuid_param(params, "step").and_then(|step| {
                // `split`, when given, chooses an expression for each
                // channel (true) or one for all three (false).
                if let Some(split) = params["split"].as_bool() {
                    self.document.set_pixel_math_split(step, split)?;
                }
                // `rescale`, when given, chooses what the step does with a
                // result that leaves the picture's range.
                if let Some(rescale) = params["rescale"].as_bool() {
                    self.document.set_pixel_math_rescale(step, rescale)?;
                }
                let channel = params["channel"].as_str();
                if let Some(channel) = channel {
                    let source = params["expression"].as_str().unwrap_or_default();
                    self.document.set_pixel_math(step, channel, source)?;
                }
                self.refresh_canvas();
                Ok(json!({ "channel": channel }))
            }),
            "set_roll_off" => {
                // A knee makes values above white roll off; null clips them.
                self.document
                    .set_roll_off(params["knee"].as_f64().map(|knee| knee as f32));
                self.refresh_canvas();
                Ok(json!({ "roll_off": self.document.roll_off }))
            }
            "use_recipe" => {
                let name = params["name"].as_str().unwrap_or_default();
                let inputs = self.inputs();
                let listed = |changes: &[crate::studio_model::RecipeChange]| -> Vec<Value> {
                    changes
                        .iter()
                        .map(|change| json!({ "text": change.text, "replaces": change.replaces }))
                        .collect()
                };
                // A partial recipe changes the picture as it is; `preview`
                // returns its changes and makes none. `ask` shows the
                // question in the window, as a click on the recipe does,
                // and leaves the answer to the person.
                let preview = params["preview"].as_bool() == Some(true);
                let ask = params["ask"].as_bool() == Some(true);
                let partial = self
                    .document
                    .partial_recipes_for(&inputs)
                    .into_iter()
                    .find(|recipe| recipe.name == name);
                let recipe = self
                    .document
                    .recipes_for(&inputs)
                    .into_iter()
                    .find(|recipe| recipe.name == name);
                match (partial, recipe) {
                    (Some(partial), _) if ask => {
                        self.partial_asked = None;
                        self.ask_partial_recipe(partial);
                        let changes = self
                            .partial_asked
                            .as_ref()
                            .map(|asked| listed(&asked.changes))
                            .unwrap_or_default();
                        Ok(json!({
                            "recipe": partial.name,
                            "partial": true,
                            "asked": !changes.is_empty(),
                            "changes": changes,
                        }))
                    }
                    (None, Some(recipe)) if ask => {
                        self.partial_asked = None;
                        self.recipe_asked = Some(recipe.name);
                        Ok(json!({
                            "recipe": recipe.name,
                            "partial": false,
                            "asked": true,
                            "question": super::parts::recipe_question(recipe),
                        }))
                    }
                    (Some(partial), _) if preview => {
                        let changes = self.document.partial_recipe_changes(partial, &inputs);
                        Ok(json!({
                            "recipe": partial.name,
                            "partial": true,
                            "preview": true,
                            "changes": listed(&changes),
                        }))
                    }
                    (Some(partial), _) => {
                        let changes = self.choose_partial_recipe(partial);
                        self.refresh_canvas();
                        Ok(json!({
                            "recipe": partial.name,
                            "partial": true,
                            "changes": listed(&changes),
                            "status": self.run_status(),
                        }))
                    }
                    (None, Some(recipe)) if preview => Ok(json!({
                        "recipe": recipe.name,
                        "partial": false,
                        "preview": true,
                        "question": super::parts::recipe_question(recipe),
                    })),
                    (None, Some(recipe)) => {
                        self.choose_recipe(recipe);
                        self.refresh_canvas();
                        Ok(json!({ "recipe": recipe.name, "status": self.run_status() }))
                    }
                    (None, None) => Err(format!(
                        "no recipe `{name}` fits this picture; these make the picture again: {:?}; these add to the picture as it is: {:?}",
                        self.document.recipes_for(&inputs)
                            .iter()
                            .map(|recipe| recipe.name)
                            .collect::<Vec<_>>(),
                        self.document.partial_recipes_for(&inputs)
                            .iter()
                            .map(|recipe| recipe.name)
                            .collect::<Vec<_>>()
                    )),
                }
            }
            "add_part" => {
                let name = params["kind"].as_str().unwrap_or_default();
                let inputs = self.inputs();
                match crate::studio_model::PartKind::ALL
                    .into_iter()
                    .find(|kind| kind.label() == name && self.document.part_fits(*kind, &inputs))
                {
                    Some(kind) => {
                        self.add_part_of(kind);
                        self.refresh_canvas();
                        Ok(json!({ "added": kind.label(), "selected": self.selected }))
                    }
                    None => Err(format!("no part `{name}` fits these inputs")),
                }
            }
            "set_tool" => {
                let input = params["input"].as_str().unwrap_or_default().to_string();
                let category = params["category"].as_str().unwrap_or_default().to_string();
                if !self.document.channels().contains(&input) {
                    Err(format!("no input `{input}`"))
                } else if !["sharpen", "denoise", "star_removal"].contains(&category.as_str()) {
                    Err("`category` is sharpen, denoise or star_removal".to_string())
                } else {
                    self.set_tool(&input, &category, params["provider"].as_str());
                    self.refresh_canvas();
                    Ok(json!({ "tools_not_run": self.inputs_to_run() }))
                }
            }
            "set_layer" => self.control_set_layer(params),
            // The processing tools this computer has, as the Tools
            // controls list them, and where rc-astro was found.
            "tools" => Ok(self.control_tools()),
            "run_tools" => {
                if let Some(why) = self.cannot_run() {
                    Err(why.to_string())
                } else {
                    let running = self.is_running();
                    self.run_tools();
                    Ok(json!({
                        "started": !running && self.is_running(),
                        "queued": self.run_is_queued(),
                    }))
                }
            }
            // Stops the run in hand, as Stop in the top bar does.
            "stop_run" => {
                let running = self.is_running();
                self.stop_run();
                Ok(json!({ "was_running": running }))
            }
            "setup" => {
                // Shows Setup over the canvas, or the canvas again.
                if params["open"].as_bool().unwrap_or(true) {
                    self.open_setup();
                } else {
                    self.setup_open = false;
                }
                // The one-shot-color stacks the picture was split from,
                // read now: Setup lists them with their modes.
                Ok(json!({
                    "setup_open": self.setup_open,
                    "osc_sources": self.read_osc_sources(),
                }))
            }
            "servers" => Ok(self.control_servers()),
            // The Settings page: each catalog and model with where it is,
            // the install under way and the ways to install it. `show`
            // shows the page or takes it away.
            "settings" => {
                if let Some(show) = params["show"].as_bool() {
                    self.show_settings(show);
                }
                Ok(self.control_settings())
            }
            // The Color calibration step's Gaia DR4 block, and a click of
            // its button.
            "gaia_dr4" => self.control_gaia_dr4(params),
            // Installs one row of Settings, as its button does.
            "install" => self.control_install(params),
            // Stops the install of the row `key`, or every install.
            "stop_install" => match params["key"].as_str() {
                Some(key) => match super::settings::Item::from_key(key) {
                    Some(item) => Ok(json!({ "stopped": self.stop_install(Some(item)).len() })),
                    None => Err(format!("{key} is not a row of Settings")),
                },
                None => Ok(json!({ "stopped": self.stop_install(None).len() })),
            },
            // Stack files to open as a picture, one per channel, as Open
            // opens them.
            // The start page: `show` shows it over the picture or shows
            // the picture again, and `open` opens one of the pictures
            // Studio keeps, by its store's path. Answers with the page:
            // whether it shows, and the pictures it lists.
            "start" => {
                if let Some(shown) = params["show"].as_bool() {
                    self.show_start(shown);
                }
                let opened = match params["open"].as_str() {
                    Some(store) => self.open_recent(std::path::Path::new(store)),
                    None => Ok(()),
                };
                opened.map(|()| self.control_start())
            }
            "open_files" => match serde_json::from_value::<Vec<PathBuf>>(params["files"].clone()) {
                Ok(files) if !files.is_empty() => {
                    // `modes` gives, by file, what a one-shot-color stack
                    // is split into: `rgb`, `ha_oiii` or `sii_oiii`.
                    let modes = match &params["modes"] {
                        Value::Null => Ok(Default::default()),
                        modes => serde_json::from_value(modes.clone()).map_err(|error| {
                            format!("`modes` maps a file to rgb, ha_oiii or sii_oiii: {error}")
                        }),
                    };
                    // `stars` lists the files that hold the stars of a
                    // stack, besides those named for their stars, and
                    // `comets` the stacks made on a comet, besides those
                    // whose headers record their comet.
                    let marks = psf_studio_core::prepare::FileMarks {
                        stars: serde_json::from_value(params["stars"].clone()).unwrap_or_default(),
                        comets: serde_json::from_value(params["comets"].clone())
                            .unwrap_or_default(),
                    };
                    // `channels` gives, by file, the channel of a stack
                    // whose FILTER header and name do not give it:
                    // luminance, red, green, blue, ha, oiii or sii.
                    let roles = match &params["channels"] {
                        Value::Null => Ok(Default::default()),
                        channels => serde_json::from_value::<
                            std::collections::BTreeMap<PathBuf, String>,
                        >(channels.clone())
                        .map_err(|error| error.to_string())
                        .and_then(|channels| {
                            channels
                                .into_iter()
                                .map(|(file, channel)| {
                                    super::new_picture::role_named(&channel)
                                        .map(|role| (file, role))
                                        .ok_or(channel)
                                })
                                .collect::<Result<std::collections::BTreeMap<_, _>, _>>()
                                .map_err(|channel| format!("{channel} is not a channel"))
                        })
                        .map_err(|error| {
                            format!(
                                "`channels` maps a file to luminance, red, green, blue, ha, oiii or sii: {error}"
                            )
                        }),
                    };
                    let roles = match roles {
                        Ok(roles) => roles,
                        Err(error) => return Some(Err(error)),
                    };
                    let cover = match cover_of(params) {
                        Ok(cover) => cover.unwrap_or_default(),
                        Err(why) => return Some(Err(why)),
                    };
                    match modes {
                        Ok(modes) if self.open_files_as(files, &modes, &marks, &roles, cover) => {
                            Ok(json!({ "started": true, "running": self.is_running() }))
                        }
                        Ok(_) => Err(self.run_status().to_string()),
                        Err(error) => Err(error),
                    }
                }
                _ => Err("`files` (a list of stack files) is needed".to_string()),
            },
            // The start page's list of stack files for a new picture.
            // `add` puts files on the list, `remove` takes files off it,
            // and `clear` empties it first. `set` changes one file:
            // `file`, with `channel` (luminance, red, green, blue, ha,
            // oiii or sii), `mode` (rgb, ha_oiii or sii_oiii, for a
            // one-shot-color stack) or `stars` (true or false). Answers
            // with the list and the reasons it cannot be opened yet.
            // `cover`, one_frame or all_sky, is the part of the sky the
            // picture covers when a channel has several stacks.
            "stack_files" => {
                if params["clear"] == true {
                    self.remove_stack_files(None);
                }
                match cover_of(params) {
                    Ok(Some(cover)) => self.set_cover(super::new_picture::Listed::NewPicture, cover),
                    Ok(None) => {}
                    Err(why) => return Some(Err(why)),
                }
                let paths = |value: &Value| {
                    serde_json::from_value::<Vec<PathBuf>>(value.clone()).unwrap_or_default()
                };
                for file in paths(&params["remove"]) {
                    self.remove_stack_files(Some(&file));
                }
                self.add_stack_files(paths(&params["add"]));
                let set = &params["set"];
                if !set.is_null() {
                    let Some(file) = set["file"].as_str().map(PathBuf::from) else {
                        return Some(Err("`set` needs `file`, a file on the list".to_string()));
                    };
                    let role = match set["channel"].as_str() {
                        Some(channel) => match super::new_picture::role_named(channel) {
                            Some(role) => Some(role),
                            None => {
                                return Some(Err(format!(
                                    "{channel} is not a channel: luminance, red, green, blue, ha, oiii or sii"
                                )));
                            }
                        },
                        None => None,
                    };
                    let mode = match &set["mode"] {
                        Value::Null => None,
                        mode => match serde_json::from_value(mode.clone()) {
                            Ok(mode) => Some(mode),
                            Err(_) => {
                                return Some(Err(
                                    "`mode` is rgb, ha_oiii or sii_oiii".to_string()
                                ));
                            }
                        },
                    };
                    // `holds` is stack, stars or comet. A file whose name
                    // or headers show what it holds keeps that.
                    let holds = match &set["holds"] {
                        Value::Null => set["stars"].as_bool().map(|stars| {
                            if stars {
                                super::open::Holds::Stars
                            } else {
                                super::open::Holds::Stack
                            }
                        }),
                        holds => match serde_json::from_value(holds.clone()) {
                            Ok(holds) => Some(holds),
                            Err(_) => {
                                return Some(Err("`holds` is stack, stars or comet".to_string()));
                            }
                        },
                    };
                    let found = self.set_stack_file(&file, |chosen| {
                        if role.is_some() {
                            chosen.role = role;
                        }
                        if mode.is_some() {
                            chosen.mode = mode;
                        }
                        if let Some(holds) = holds
                            && !chosen.shown
                        {
                            chosen.holds = holds;
                        }
                    });
                    if !found {
                        return Some(Err(format!("{} is not on the list", file.display())));
                    }
                }
                Ok(self.control_stack_files())
            }
            // Opens the stack files on the start page's list as a picture,
            // as Open picture does.
            "open_stack_files" => {
                if self.open_chosen_stacks() {
                    Ok(json!({ "started": true, "running": self.is_running() }))
                } else {
                    Err(self.run_status().to_string())
                }
            }
            // Reads the headers of the frames in `inputs` (folders and
            // files), as Choose folders of frames does on the start page,
            // and answers with what the scan has found so far. With no
            // `inputs`, answers for the scan last started.
            "scan_frames" => {
                match serde_json::from_value::<Vec<PathBuf>>(params["inputs"].clone()) {
                    Ok(inputs) if !inputs.is_empty() => self.scan_frames(inputs),
                    _ if params["inputs"].is_null() => {}
                    _ => {
                        return Some(Err(
                            "`inputs` is a list of folders and frame files".to_string()
                        ));
                    }
                }
                // The choices the start page offers once the frames are
                // read: `target`, a target the scan found, or `panels`,
                // the targets that are the panels of one mosaic;
                // `leave_out`, the filters that are not stacked;
                // `calibration`, auto, on or off.
                if let Some(target) = params["target"].as_str() {
                    self.choose_frames_target(target);
                }
                // `panels` lists the targets stacked as one mosaic.
                if !params["panels"].is_null() {
                    match serde_json::from_value::<Vec<String>>(params["panels"].clone()) {
                        Ok(panels) => self.choose_frames_panels(panels),
                        Err(_) => {
                            return Some(Err("`panels` is a list of targets".to_string()));
                        }
                    }
                }
                if !params["leave_out"].is_null() {
                    match serde_json::from_value::<Vec<String>>(params["leave_out"].clone()) {
                        Ok(filters) => self.leave_filters_out(filters),
                        Err(_) => {
                            return Some(Err("`leave_out` is a list of filters".to_string()));
                        }
                    }
                }
                if !params["calibration"].is_null() {
                    match serde_json::from_value(params["calibration"].clone()) {
                        Ok(mode) => self.choose_frames_calibration(mode),
                        Err(_) => {
                            return Some(Err("`calibration` is auto, on or off".to_string()));
                        }
                    }
                }
                // `stacking`: the method, drizzle and frame selection.
                if !params["stacking"].is_null() {
                    match stacking_choices(&params["stacking"]) {
                        Ok(choices) => self.choose_frames_stacking(choices),
                        Err(why) => return Some(Err(why)),
                    }
                }
                Ok(self.control_frames_found())
            }
            // Stacks the frames the start page has chosen, with its
            // choices, as Stack and open does.
            "stack_chosen_frames" => match self.frames_request() {
                Some(request) if self.stack_frames(request.clone()) => {
                    Ok(json!({ "started": true, "running": self.is_running() }))
                }
                Some(_) => Err(self.run_status().to_string()),
                None => Err(
                    "No light frames are chosen: scan folders with scan_frames first".to_string(),
                ),
            },
            // The stacking run under way, or the one from the start page
            // that did not finish. `leave` takes the page of a run that
            // did not finish off the start page, as Back to the choices
            // does; `again` stacks its folders again, as Stack again does.
            "stacking_run" => {
                if params["again"] == json!(true) {
                    self.stack_again();
                } else if params["leave"] == json!(true) {
                    self.leave_stacking_run();
                }
                Ok(json!({ "run": self.control_stacking_run() }))
            }
            // Stacks the frames in `inputs` and opens the stacks as a
            // picture. `target` is the OBJECT header of the lights to
            // stack, needed when the inputs have more than one target;
            // `calibration` is auto, on or off.
            "stack_frames" => {
                match serde_json::from_value::<psf_stacking::workspace::Request>(params.clone()) {
                    Ok(request) if !request.inputs.is_empty() => {
                        if self.stack_frames(request) {
                            Ok(json!({ "started": true, "running": self.is_running() }))
                        } else {
                            Err(self.run_status().to_string())
                        }
                    }
                    Ok(_) => Err("`inputs` (a list of folders and frame files) is needed".to_string()),
                    Err(error) => Err(format!(
                        "`inputs` is a list of folders and frame files, `target` a name, and `calibration` auto, on or off: {error}"
                    )),
                }
            }
            // Reads the open picture's folders again and adds the new
            // frames to its stacks, as Update stacks does in Setup.
            "update_stacks" => {
                // `fresh` true stacks every frame again, as Stack
                // everything again does.
                if self.update_stacks(params["fresh"] == true) {
                    Ok(json!({ "started": true, "running": self.is_running() }))
                } else {
                    Err(self.run_status().to_string())
                }
            }
            // How the open picture's stacks from a PSF Guard server stand
            // against the server's list; null for a picture no server
            // sent. `check` true asks the server again. `update` true
            // downloads the stacks the server built again and prepares
            // the picture from them, as Setup's Update stacks does, and
            // `wbpp` with it opens the picture from the stacks WBPP made
            // (true) or the stacks PSF Guard made (false).
            "server_stacks" => {
                if params["update"] == true || params["wbpp"].is_boolean() {
                    if !self.update_server_stacks(params["wbpp"].as_bool()) {
                        return Some(Err(self.run_status().to_string()));
                    }
                } else if params["check"] == true {
                    self.check_server_stacks();
                }
                Ok(self.control_server_stacks())
            }
            // The folders the open picture is stacked from and how its
            // last run went; null for a picture that was not stacked here.
            // `add` and `remove` change the folders, as Setup's buttons
            // do, and `check` true looks at the folders again.
            "stacking" => {
                let paths = |value: &Value| {
                    serde_json::from_value::<Vec<PathBuf>>(value.clone()).unwrap_or_default()
                };
                let (add, remove) = (paths(&params["add"]), paths(&params["remove"]));
                if (!add.is_empty() || !remove.is_empty())
                    && let Err(why) = self.change_stacking_folders(add, &remove)
                {
                    return Some(Err(why));
                }
                // `stacking` changes the method, drizzle and frame
                // selection, as Setup's buttons do.
                if !params["stacking"].is_null() {
                    let changed = stacking_choices(&params["stacking"])
                        .and_then(|choices| self.change_stacking_choices(choices));
                    if let Err(why) = changed {
                        return Some(Err(why));
                    }
                }
                if params["check"] == true {
                    self.check_stacking_folders();
                }
                Ok(self.control_stacking())
            }
            // Opens the open picture's stack files with one of its
            // one-shot-color stacks split in another mode, as Setup does.
            "open_in_osc_mode" => match (
                params["file"].as_str(),
                serde_json::from_value::<psf_studio_core::osc::OscMode>(params["mode"].clone()),
            ) {
                (Some(file), Ok(mode)) => {
                    if self.open_in_osc_mode(std::path::Path::new(file), mode) {
                        Ok(json!({ "started": true, "running": self.is_running() }))
                    } else {
                        Err(self.run_status().to_string())
                    }
                }
                _ => Err("`file` and `mode` (rgb, ha_oiii or sii_oiii) are needed".to_string()),
            },
            // A trackpad pinch at `x`, `y` in window points, `delta` the
            // change in scale (0.1 zooms in 10%).
            "pinch" => match (
                params["x"].as_f64(),
                params["y"].as_f64(),
                params["delta"].as_f64(),
            ) {
                (Some(x), Some(y), Some(delta)) => {
                    if let Some(control) = self.control.as_mut() {
                        control
                            .inputs
                            .push(gpui::PlatformInput::Pinch(gpui::PinchEvent {
                                position: gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
                                delta: delta as f32,
                                phase: gpui::TouchPhase::Moved,
                                ..Default::default()
                            }));
                    }
                    let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
                    Ok(json!({ "zoom_before": zoom }))
                }
                _ => Err("`x`, `y` and `delta` are needed".to_string()),
            },
            // The window's content resized to `width` by `height` points,
            // as dragging its corner does.
            "resize" => match (params["width"].as_f64(), params["height"].as_f64()) {
                (Some(width), Some(height)) if width >= 400.0 && height >= 300.0 => {
                    if let Some(control) = self.control.as_mut() {
                        control.resize = Some([width as f32, height as f32]);
                    }
                    Ok(json!({ "resizing_to": [width, height] }))
                }
                _ => {
                    Err("`width` (at least 400) and `height` (at least 300) are needed".to_string())
                }
            },
            // The pointer moved to `x`, `y` in window points with no
            // button held, as a hover is: a control there shows its
            // tooltip after the usual wait.
            "hover" => match (params["x"].as_f64(), params["y"].as_f64()) {
                (Some(x), Some(y)) => {
                    if let Some(control) = self.control.as_mut() {
                        control
                            .inputs
                            .push(gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position: gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
                                pressed_button: None,
                                modifiers: gpui::Modifiers::default(),
                            }));
                    }
                    Ok(json!({ "hovering": [x, y] }))
                }
                _ => Err("`x` and `y` are needed".to_string()),
            },
            "rename" => match params["name"].as_str() {
                Some(name) => self.rename_picture(name).map(|()| {
                    self.renaming = None;
                    json!({ "name": self.document.name })
                }),
                None => Err("`name` is needed".to_string()),
            },
            // Names a stack as the picture shows it; an empty name gives
            // back its default name.
            "rename_input" => match (params["input"].as_str(), params["name"].as_str()) {
                (Some(input), Some(name)) => {
                    if self.rename_input(input, name) {
                        Ok(json!({ "input": input, "label": self.document.input_label(input) }))
                    } else {
                        Err(format!("the picture has no stack named {input}"))
                    }
                }
                _ => Err("`input` and `name` are needed".to_string()),
            },
            "connect_server" => match params["address"].as_str() {
                Some(address) => Ok(self.control_connect(address)),
                None => Err("`address` is needed".to_string()),
            },
            "browse_server" => self.control_browse(params),
            "sign_out_server" => match params["address"].as_str() {
                Some(address) => self.control_sign_out(address),
                None => Err("`address` is needed".to_string()),
            },
            "open_server_target" => self.control_open_server_target(),
            "save_picture_to_server" => self.control_save_picture(),
            "resolve_conflict" => self.control_resolve_conflict(params),
            // Save as a variant: the open picture goes on as a new document
            // on its server target, beside the one it was.
            "save_as_variant" => self.save_as_variant().map(|name| {
                let mut servers = self.control_servers();
                servers["variant"] = json!(name);
                servers
            }),
            "capture" => return self.start_capture(params, reply.clone()),
            // The parts of the picture a person pointed at with the Highlight
            // tool, and those an assistant added.
            "highlights" => Ok(self.control_highlights()),
            "highlight" => self.control_highlight(params),
            "clear_highlights" => self.control_clear_highlights(params),
            "sample" => return self.start_sample(params, reply.clone()),
            other => Err(format!("unknown method `{other}`")),
        })
    }

    fn control_info(&self) -> Value {
        json!({
            "pid": std::process::id(),
            "document": self.document_path(),
            "store": self.store_path(),
            "title": self.window_title,
            "socket": self.control.as_ref().map(|control| control.path.clone()),
            // The inspector's Canvas lines: among them the pixel format
            // and color space of the layer the canvas draws into.
            "canvas": self.readout(),
        })
    }

    /// The brush in hand: the tool, its size and feather, the blur the Blur
    /// slider shows, and where the canvas draws the brush's outline.
    /// The start page: whether it shows, and the pictures it lists, newest
    /// first. Read from the pictures folder as the page reads it.
    fn control_start(&self) -> Value {
        let now = std::time::SystemTime::now();
        let listed = super::start::recent_pictures(&super::open::pictures_folder(), 12);
        let pictures: Vec<Value> = listed
            .iter()
            .map(|picture| {
                json!({
                    "title": picture.title,
                    "store": picture.store,
                    "document": picture.document,
                    "line": super::start::recent_line(picture, now),
                    "open_now": self.store_path() == Some(picture.store.as_path()),
                })
            })
            .collect();
        json!({
            "shown": self.start_shown(),
            "has_picture": self.has_picture(),
            "listed_on_the_page": self.recent().len(),
            // The catalogs the page warns are not installed.
            "catalogs_not_installed": self.catalogs_missing(),
            "pictures": pictures,
        })
    }

    fn control_brush(&self) -> Value {
        json!({
            "tool": match self.tool {
                super::Tool::Pan => "pan",
                super::Tool::Brush => "brush",
                super::Tool::Heal => "heal",
                super::Tool::Crop => "crop",
                super::Tool::Protect => "protect",
                super::Tool::Gradient => "gradient",
                super::Tool::Highlight => "highlight",
            },
            "size": self.brush_size,
            "feather": self.brush_feather,
            "opacity": self.brush_opacity,
            "hardness": self.brush_hardness(),
            "radius_in_document": self.brush_radius(),
            "mask_blur": self.brush_blur(),
            "at": self.brush_at,
            // Where heal strokes copy from: an offset a person set, or
            // null when Studio chooses for each stroke.
            "heal_offset": self.heal_offset,
            // A source picked for the next stroke, in document pixels.
            "heal_source": self.heal_source,
            "heal_matched": self.heal_matches,
        })
    }

    /// What Studio shows: the rows a person can select with their ids, the
    /// selection, each pane's label, what is running and what needs a run.
    fn control_state(&self) -> Value {
        let document = &self.document;
        // Every row in the order the tree shows it, top first, without the
        // rows a person folded away.
        let tree: Vec<Value> =
            crate::studio_model::tree_rows(document, &self.selected, &self.folds)
                .into_iter()
                .map(|listed| json!({ "section": listed.section, "row": listed.row }))
                .collect();
        let inputs: Vec<Value> = document
            .channels()
            .into_iter()
            .map(|channel| {
                // In the order the steps run: the tree lists them the other
                // way round, the last to run on top.
                let steps: Vec<Value> = input_steps(document, &channel)
                    .into_iter()
                    .filter_map(|listed| {
                        let (stage, step) = document.step(listed.id)?;
                        Some(json!({
                            "row": Row::InputStep { channel: channel.clone(), step: listed.id },
                            "name": step.kind.name(),
                            "stage": format!("{stage:?}"),
                            "band": step.band,
                            "enabled": step.enabled,
                            "shared": listed.shared,
                            "settings": settings_of(step),
                        }))
                    })
                    .collect();
                // A stack's own step, whose setting says what happens to
                // its empty edges (`set_step` changes it), and the share
                // of the stack found empty when the store was prepared:
                // null for none, and absent while it is not known.
                let mut stack = json!({
                    "row": Row::InputStack(channel.clone()),
                    "name": self.document.input_stack_label(&channel),
                });
                if crate::studio_model::InputName::is_stack(channel.as_str())
                    && let Some(step) = crate::studio_model::source_step(document, &channel)
                {
                    stack["step"] = json!(step.id);
                    stack["empty_edges"] =
                        if crate::studio_model::keeps_empty_edges(document, &channel) {
                            crate::studio_model::EMPTY_EDGES_KEPT
                        } else {
                            crate::studio_model::EMPTY_EDGES_LEFT_OUT
                        }
                        .into();
                    if let Some(found) = self.empty_edges_found(&channel) {
                        stack["empty_edge_share"] = json!(found);
                    }
                }
                json!({
                    // The input after its steps, as the layers receive it.
                    "row": Row::Input(channel.clone()),
                    // The input before any step: the bottom row of its
                    // group.
                    "stack": stack,
                    "label": self.document.input_label(&channel),
                    "goes_to": self.goes_to(&channel),
                    "steps": steps,
                })
            })
            .collect();
        // Top first, as the layer list shows them.
        let layers: Vec<Value> = document
            .layers()
            .iter()
            .rev()
            .map(|layer| {
                let mut value = serde_json::to_value(layer).unwrap_or(Value::Null);
                value["row"] = json!(Row::Layer(layer.id));
                value
            })
            .collect();
        type Drawn = (Option<Place>, Vec<String>, Vec<String>);
        let drawn: Vec<Drawn> = self.canvas.read(|shared| {
            shared
                .canvas
                .scenes
                .iter()
                .enumerate()
                .map(|(index, scene)| {
                    (
                        scene.place.clone(),
                        scene.omitted.clone(),
                        shared.gpu_left_out(index),
                    )
                })
                .collect()
        });
        let panes: Vec<Value> = self
            .places
            .iter()
            .enumerate()
            .map(|(index, wanted)| {
                let (place, omitted, gpu_left_out) = drawn.get(index).cloned().unwrap_or_default();
                json!({
                    "pane": index,
                    "wanted": wanted.label(document),
                    "drawn": place.as_ref().map(|place| place.label(document)),
                    "left_out": omitted,
                    // What the GPU could not draw, as Seiza words it.
                    "gpu_left_out": gpu_left_out,
                })
            })
            .collect();
        let histogram = self.histogram.as_ref().map(|histogram| {
            json!({
                "clipped_black": histogram.black,
                "clipped_white": histogram.white,
                "above_sdr_white": histogram.above,
                // A channel above 0.8, none above SDR white or clipped.
                "bright": histogram.bright,
                "gray": histogram.gray,
                "smoothed": histogram.smoothed,
                "median": histogram.median(),
                "mean": histogram.mean,
                "pixels": histogram.pixels,
                "masked": histogram.masked,
                // Null for a gray picture.
                "sky": self.picture_sky,
            })
        });
        let (output, screen) = (self.document.output_space(), self.screen_space());
        // The loupe's last reading, when it answers what is asked for.
        let loupe = self.canvas.read(|shared| {
            let asked = shared.canvas.loupe?;
            let pixels = shared
                .loupe
                .clone()
                .filter(|pixels| pixels.request == asked)?;
            let (white, black) = pixels.clipped();
            Some(json!({
                "pane": asked.pane,
                "pixel": asked.pixel,
                "rgb": pixels.pointed(),
                "peak": pixels.peak,
                "origin": pixels.origin,
                "size": pixels.size,
                "clipped_white": white,
                "clipped_black": black,
                // CIE 1931 x, y and Y, and L*, a* and b*, for D65 white.
                "cie": pixels.pointed().and_then(psf_studio_scene::pixel_color::cie).map(|cie| json!({
                    "x": cie.xy[0],
                    "y": cie.xy[1],
                    "luminance": cie.luminance,
                    "lab": cie.lab,
                })),
                // How far past the gamut of the picture's Color space and
                // of the screen the pixel's color is, as a share of the
                // way from gray to its edge, or null for inside; and how
                // many of the pixels read the Color space lacks.
                "gamut": {
                    "output": space_name(output),
                    "past_output": pixels.pointed().and_then(|color| pixels.past(color, output)),
                    "screen": space_name(screen),
                    "past_screen": pixels.pointed().and_then(|color| pixels.past(color, screen)),
                    "out_of_output": pixels.out_of_gamut(output),
                },
                // Each stack's sample at the pixel with its signal to
                // noise, and that of the mean of the square, while the
                // loupe shows the stacks' numbers.
                "stacks": pixels
                    .stacks
                    .iter()
                    .map(|square| {
                        let [sample, mean] = pixels.stack_samples(square);
                        let ratio = |sample| square.stack.measured.ratio(sample);
                        json!({
                            "input": square.stack.input,
                            "sample": sample,
                            "snr": sample.map(ratio),
                            "snr_around": mean.map(ratio),
                        })
                    })
                    .collect::<Vec<_>>(),
            }))
        });
        json!({
            "info": self.control_info(),
            "start_shown": self.start_shown(),
            "stacking_run": self.control_stacking_run(),
            "loupe_on": self.loupe_on,
            "loupe": loupe,
            "brush": self.control_brush(),
            "highlights": self.control_highlights()["highlights"],
            "crop": self.crop_state(),
            "selected": self.selected,
            "split": self.split,
            "second_window": self.control_second(),
            "headroom": document.headroom,
            "can_undo": self.history_can(false),
            "can_redo": self.history_can(true),
            "panes": panes,
            "tree": tree,
            "inputs": inputs,
            // The groups of inputs whose first stretches are worked out
            // together.
            "stretch_links": document.stretch_links(),
            "layers": layers,
            // The layers that show a file: the file, the content the layer
            // shows, whether the canvas has it, and why not when it has not.
            "file_layers": document
                .file_layers()
                .map(|(layer, file)| {
                    let state = self.file_layer_state(layer.id);
                    json!({
                        "layer": layer.id,
                        "name": layer.name,
                        "file": file.name,
                        "sha256": file.stamp.sha256,
                        "follows": file.follows,
                        "shown": state.is_none(),
                        "state": state,
                    })
                })
                .collect::<Vec<Value>>(),
            // The workspace being written or read, when one is.
            "workspace": self.workspace_task().map(|task| task.describe()),
            // The Masks list: the masks layers share, then each layer or
            // group a mask limits, with the row that shows the mask.
            "masks": document
                .masks()
                .iter()
                .map(|mask| json!({
                    "row": Row::Mask(mask.id),
                    "name": mask.name,
                    "pixel_math": mask.pixel_math(),
                    "reach": mask.reach,
                    "grow": mask.grow,
                    "smoothing": mask.smoothing,
                    "color": mask.color_range(),
                    "touch_ups": mask.touch_ups.len(),
                }))
                .collect::<Vec<Value>>(),
            "layer_masks": self.control_layer_masks(),
            "status": self.run_status(),
            "export": {
                "running": self.export.is_some(),
                "status": self.export_line,
                "format": self.export_format(),
            },
            // The layers that show their input before the input's
            // stretch, and Match at the edge.
            "second_stretches": self.control_second_stretches(),
            "edge_match": {
                "running": self.edge_matching(),
                "status": self.edge_match_line,
            },
            // Whether the depth planes are being found, and how many the
            // picture has: none until a search has found them.
            "depth_planes": {
                "finding": self.finding_depth(),
                "found": self.document.depth.as_ref().map(|depth| depth.planes.len()),
            },
            // Whether the video mode is open: `video` says the rest.
            "video_open": self.video.open,
            "progress": self.run_progress().map(|(what, share, elapsed)| json!({
                "what": what, "share": share, "seconds": elapsed.as_secs_f32(),
            })),
            "tools_not_run": self.inputs_to_run(),
            "tool_steps_not_run": self
                .late_to_run()
                .into_iter()
                .map(|step| step.words)
                .collect::<Vec<_>>(),
            "histogram": histogram,
            "busy": self.busy(),
            // Samplings of the picture that stopped: not under way, so not
            // in `busy`, and the canvas is not up to date.
            "sampling_failed": self.sampling_failures(),
        })
    }

    /// Merges `settings` into a step's settings, and turns it on or off.
    /// The control socket's `color_picker`: see its arm in `answer`.
    fn control_color_picker(&mut self, params: &Value) -> Result<Value, String> {
        let layer = uuid_param(params, "layer").ok();
        self.open_color_picker(layer.map(|layer| {
            let at = |name: &str| gpui::px(params[name].as_f64().unwrap_or(600.0) as f32);
            (layer, gpui::point(at("x"), at("y")))
        }));
        let Some(layer) = layer else {
            return Ok(json!({ "open": false }));
        };
        if let (Some(across), Some(up)) = (params["hue"].as_f64(), params["saturation"].as_f64()) {
            let bounds = self.color_field_bounds.get();
            if f32::from(bounds.size.width) <= 0.0 {
                return Err("the color picker has not been drawn yet".to_string());
            }
            self.color_press += 1;
            self.color_field_moved(
                layer,
                gpui::point(
                    bounds.origin.x + bounds.size.width * across as f32,
                    bounds.origin.y + bounds.size.height * (1.0 - up as f32),
                ),
            );
        }
        match params["into"].as_str() {
            Some("screen") => {
                let screen = self.screen_space();
                self.bring_color_inside(layer, screen);
            }
            Some("output") => {
                let output = self.document.output_space();
                self.bring_color_inside(layer, output);
            }
            _ => {}
        }
        self.refresh_canvas();
        let report = self
            .color_report(layer)
            .ok_or_else(|| "the layer has no color".to_string())?;
        Ok(json!({ "open": true, "color": report }))
    }

    fn control_set_step(&mut self, params: &Value) -> Result<Value, String> {
        let id = uuid_param(params, "step")?;
        let (_, step) = self.document.step(id).ok_or("no step has that id")?;
        if !params["settings"].is_null() {
            let mut settings = settings_of(step);
            if settings.is_null() {
                // An adjustment just added has none yet: its slider's first
                // move makes them, and so does this.
                if !matches!(step.kind, StepKind::Operation { .. }) {
                    return Err("that step has no settings".to_string());
                }
                settings = json!({});
            }
            // A stretch switched to another kind starts from that kind's
            // settings, as the inspector's choice does.
            let kind = params["settings"]["model"]["type"].as_str();
            if let Some(kind) = kind.filter(|kind| settings["model"]["type"] != *kind) {
                settings["model"] = super::panes::new_stretch(kind);
            }
            merge(&mut settings, &params["settings"]);
            if !self.document.set_step_settings(id, settings) {
                return Err("the settings were refused".to_string());
            }
        }
        if let Some(enabled) = params["enabled"].as_bool() {
            self.document.set_step_enabled(id, enabled);
        }
        // Works on, for an adjustment of a group of inputs.
        if let Some(combined) = params["combined"].as_bool() {
            self.document.set_step_combined(id, combined);
        }
        if let Some(opacity) = params["opacity"].as_f64() {
            self.document
                .set_step_opacity(id, (opacity as f32).clamp(0.0, 1.0));
        }
        self.refresh_canvas();
        let (_, step) = self.document.step(id).ok_or("the step is gone")?;
        Ok(json!({
            "enabled": step.enabled,
            "opacity": step.opacity,
            "combined": step.combined,
            "settings": settings_of(step),
        }))
    }

    /// Merges `patch` into a layer, as the document stores it: opacity,
    /// visible, blend, color and the rest. The layer keeps its id.
    /// Each layer that shows its input before the input's stretch: the
    /// layer, its own Output stretch, that stretch's Background when it
    /// is a Masked stretch, and whether the layer has a mask.
    fn control_second_stretches(&self) -> Vec<Value> {
        self.document
            .second_stretches()
            .into_iter()
            .map(|second| {
                json!({
                    "layer": second.layer,
                    "step": second.step,
                    "background": second.background,
                    "masked": second.masked,
                })
            })
            .collect()
    }

    fn control_set_layer(&mut self, params: &Value) -> Result<Value, String> {
        let id = uuid_param(params, "layer")?;
        let layer = self.document.layer_mut(id).ok_or("no layer has that id")?;
        let mut value = serde_json::to_value(&*layer).map_err(|error| error.to_string())?;
        merge(&mut value, &params["patch"]);
        value["id"] = json!(id);
        *layer = serde_json::from_value(value)
            .map_err(|error| format!("the layer would not be valid: {error}"))?;
        let value = serde_json::to_value(&*layer).map_err(|error| error.to_string())?;
        self.refresh_canvas();
        Ok(value)
    }

    /// Asks the render thread to copy its next frame.
    /// Asks the render thread to copy the next frame of the main canvas,
    /// or of the second window's, for capture `id`.
    fn ask_capture(&self, id: u64, second: bool) {
        if second {
            self.canvas
                .edit_second(|canvas| canvas.control_capture = Some(id));
        } else {
            self.canvas.edit(|canvas| canvas.control_capture = Some(id));
        }
    }

    fn start_capture(&mut self, params: &Value, reply: Reply) -> Option<Result<Value, String>> {
        // `window` "second" captures the second window's canvas.
        let second = params["window"].as_str() == Some("second");
        if second && !self.second.open() {
            return Some(Err("the second window is not open".into()));
        }
        let control = self.control.as_mut()?;
        let id = control.next_capture;
        control.next_capture += 1;
        control.captures.push(PendingCapture {
            id,
            reply,
            pane: params["pane"].as_u64().map(|pane| pane as usize),
            divide: params["divide"].as_f64().unwrap_or(1.0) as f32,
            max_width: params["max_width"].as_u64().unwrap_or(1400) as u32,
            second,
        });
        self.ask_capture(id, second);
        None
    }

    /// Writes the frames the render thread copied to PNG files, on threads
    /// of their own, and answers their requests.
    fn follow_captures(&mut self) {
        let Some(control) = self.control.as_mut() else {
            return;
        };
        if control.captures.is_empty() {
            return;
        }
        let Some((id, captured)) = self
            .canvas
            .0
             .0
            .lock()
            .expect("canvas state")
            .control_captured
            .take()
        else {
            return;
        };
        let Some(at) = control.captures.iter().position(|pending| pending.id == id) else {
            return;
        };
        let pending = control.captures.remove(at);
        // A capture asked for later is drawn on a later frame.
        if let Some(next) = control.captures.first().map(|next| (next.id, next.second)) {
            self.ask_capture(next.0, next.1);
        }
        let region = self.canvas.read(|shared| {
            let canvas = if pending.second {
                shared.second.as_ref()
            } else {
                Some(&shared.canvas)
            };
            match (pending.pane, canvas) {
                (Some(pane), Some(canvas)) if pane < canvas.scenes.len() => {
                    canvas.pane_rects(pane).1
                }
                _ => [0, 0, captured.width, captured.height],
            }
        });
        let label = pending
            .pane
            .and_then(|pane| {
                if pending.second {
                    self.second_places().get(pane).cloned()
                } else {
                    self.places.get(pane).cloned()
                }
            })
            .map(|place| place.label(&self.document));
        let path = control_dir().join(format!("capture-{}-{id}.png", std::process::id()));
        if let Some(control) = self.control.as_mut() {
            control.keep_file(path.clone());
        }
        std::thread::spawn(move || {
            let _ = pending
                .reply
                .send(write_capture(&captured, region, &pending, &path, label));
        });
    }

    /// Renders a region of the final picture on the CPU, as an export does,
    /// and answers with its values and a PNG of it. With `pane`, the region
    /// is of what that pane shows instead. Seiza's render takes
    /// the area it is given as the whole picture, so a step that reads
    /// other pixels, such as a heal, would read the region's own pixels
    /// mirrored at its edge. The region is therefore rendered with
    /// [`SAMPLE_MARGIN`] pixels of the picture around it, and cut out.
    fn start_sample(&mut self, params: &Value, reply: Reply) -> Option<Result<Value, String>> {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Some(Err(
                "only a picture opened from a store can be sampled".to_string()
            ));
        };
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let number = |name: &str, default: u64| params[name].as_u64().unwrap_or(default) as usize;
        let x = number("x", 0).min(width.saturating_sub(1) as usize);
        let y = number("y", 0).min(height.saturating_sub(1) as usize);
        let region = ReferenceRegion {
            x,
            y,
            width: number("width", 256).clamp(1, 2048).min(width as usize - x),
            height: number("height", 256)
                .clamp(1, 2048)
                .min(height as usize - y),
        };
        // The region with the picture around it, inside the picture.
        let left = region.x.saturating_sub(SAMPLE_MARGIN);
        let top = region.y.saturating_sub(SAMPLE_MARGIN);
        let around = ReferenceRegion {
            x: left,
            y: top,
            width: (region.x + region.width + SAMPLE_MARGIN).min(width as usize) - left,
            height: (region.y + region.height + SAMPLE_MARGIN).min(height as usize) - top,
        };
        let divide = params["divide"].as_f64().unwrap_or(1.0) as f32;
        // The final picture, or what a pane shows when `pane` is given: a
        // mask row's gray picture, say.
        let place = match params["pane"].as_u64() {
            None => Place::Final,
            Some(pane) => match self.places.get(pane as usize) {
                Some(place) => place.clone(),
                None => return Some(Err(format!("there is no pane {pane}"))),
            },
        };
        let view_stretch = self.view_stretch_stages();
        let (mut final_scene, states) = scene(
            &self.document,
            &self.band_info,
            &place.view(),
            self.scene_version,
            self.picture_samples
                .as_ref()
                .map(|(id, samples)| (*id, samples.as_slice())),
            &mut self.resolved_chains,
            &view_stretch,
        );
        final_scene.stretches = self.analysis(&states);
        let picture = final_scene.picture(&[]);
        let planes = self.derived.clone();
        let path = control_dir().join(format!(
            "sample-{}-{}-{x}-{y}.png",
            std::process::id(),
            self.scene_version
        ));
        if let Some(control) = self.control.as_mut() {
            control.keep_file(path.clone());
        }
        std::thread::spawn(move || {
            let answer = (|| -> Result<Value, String> {
                let (store, _) = crate::store_tiles::open_store(&store)?;
                let source = StoreSource::new(store).with_planes(planes);
                let image = render_image(&picture, &source, around, &RenderOptions::default())
                    .map_err(|error| error.to_string())?;
                // The region's rows, out of the area rendered around it.
                let mut data = Vec::with_capacity(region.width * region.height * 3);
                for row in region.y - around.y..region.y - around.y + region.height {
                    let start = (row * around.width + region.x - around.x) * 3;
                    data.extend_from_slice(&image.data[start..start + region.width * 3]);
                }
                let peak = picture.peak();
                let shown =
                    super::export::for_display(&data, seiza_compose::space::OutputSpace::DisplayP3);
                let rgb: Vec<u8> = shown
                    .iter()
                    .map(|value| ((value / divide.max(1e-6)).clamp(0.0, 1.0) * 255.0).round() as u8)
                    .collect();
                super::write_png(
                    &path.to_string_lossy(),
                    region.width as u32,
                    region.height as u32,
                    &rgb,
                )?;
                Ok(json!({
                    "region": [region.x, region.y, region.width, region.height],
                    "peak": peak,
                    "channels": channel_stats(&data, peak),
                    "png": path,
                    "png_divided_by": divide,
                }))
            })();
            let _ = reply.send(answer);
        });
        None
    }
}

/// How much of the picture a sample is rendered with on every side, so the
/// steps that read other pixels have them to read: a heal copying from up
/// to this far away is sampled as an export writes it.
const SAMPLE_MARGIN: usize = 256;

/// Each channel's least, median, 99th percentile and largest value, and
/// the shares above SDR white and at the picture's peak.
fn channel_stats(rgb: &[f32], peak: f32) -> Value {
    let stats: Vec<Value> = (0..3)
        .map(|channel| {
            let mut values: Vec<f32> = rgb
                .iter()
                .skip(channel)
                .step_by(3)
                .copied()
                .filter(|value| value.is_finite())
                .collect();
            values.sort_by(f32::total_cmp);
            let count = values.len().max(1) as f32;
            let at = |share: f32| {
                values
                    .get(((values.len().saturating_sub(1)) as f32 * share) as usize)
                    .copied()
                    .unwrap_or(f32::NAN)
            };
            json!({
                "min": at(0.0),
                "median": at(0.5),
                "p99": at(0.99),
                "max": at(1.0),
                "above_sdr_white": values.iter().filter(|value| **value > 1.0).count() as f32 / count,
                "at_peak": values.iter().filter(|value| **value >= peak * 0.995).count() as f32 / count,
            })
        })
        .collect();
    json!({ "red": stats[0], "green": stats[1], "blue": stats[2] })
}

/// Writes a captured frame's region to a PNG file, at most `max_width`
/// wide, and says what it holds.
fn write_capture(
    captured: &Captured,
    region: [u32; 4],
    pending: &PendingCapture,
    path: &Path,
    label: Option<String>,
) -> Result<Value, String> {
    let step = region[2].div_ceil(pending.max_width.max(1)).max(1);
    let (width, height, rgb) = captured.rgb8(region, pending.divide, step);
    super::write_png(&path.to_string_lossy(), width, height, &rgb)?;
    Ok(json!({
        "png": path,
        "width": width,
        "height": height,
        "region": region,
        "brightest": captured.brightest(region),
        "divided_by": pending.divide,
        "pane_label": label,
    }))
}

/// The stacking choices a control request gives, checked.
fn stacking_choices(value: &Value) -> Result<psf_stacking::workspace::StackingChoices, String> {
    let choices: psf_stacking::workspace::StackingChoices =
        serde_json::from_value(value.clone())
            .map_err(|error| format!("`stacking` is not a set of stacking choices: {error}"))?;
    choices.validate()?;
    Ok(choices)
}

#[cfg(test)]
mod merge_tests {
    use super::merge;
    use serde_json::json;

    #[test]
    fn a_patch_merges_removes_and_replaces_a_changed_kind() {
        let mut settings = json!({
            "color_strategy": "linked",
            "model": { "type": "layered", "knee": 0.75, "sky_floor": 0.1 },
        });
        merge(
            &mut settings,
            &json!({ "model": { "knee": 0.6, "sky_floor": null } }),
        );
        assert_eq!(
            settings,
            json!({ "color_strategy": "linked", "model": { "type": "layered", "knee": 0.6 } })
        );
        merge(&mut settings, &json!({ "model": { "type": "auto-mtf" } }));
        assert_eq!(
            settings,
            json!({ "color_strategy": "linked", "model": { "type": "auto-mtf" } })
        );
    }
}
