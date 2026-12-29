//! `psf-studio-mcp`: a Model Context Protocol server, over standard input
//! and output, that drives PSF Studio through each window's control socket
//! (`psf-studio/<pid>.sock` in the temporary folder, see
//! `studio/app/src/control.rs`).
//!
//! An assistant can open a Studio window on a copy of a document, read what
//! it shows, select rows, change settings, wait until the canvas has caught
//! up, and see the canvas or the final picture's values as images. It never
//! closes a window it did not open.

// The tool list is one `json!` array, and the macro recurses once per entry.
#![recursion_limit = "512"]

use serde_json::{json, Value};
use std::fs::{DirBuilder, File};
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
// Windows has Unix sockets too; the standard library does not open them yet.
#[cfg(windows)]
use uds_windows::UnixStream;

/// The MCP protocol version this server speaks.
const PROTOCOL: &str = "2025-06-18";

/// Only the macOS canvas draws wide gamut. Windows and Linux show the
/// picture in sRGB.
const SRGB_ONLY: bool = !cfg!(target_os = "macos");

const DEFAULT_OUTPUT: &str = if SRGB_ONLY { "srgb8" } else { "p3-extended" };

fn main() {
    let mut server = Server::default();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // A notification has no id and gets no answer.
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let method = message["method"].as_str().unwrap_or_default();
        let answer = match method {
            "initialize" => Ok(json!({
                "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "psf-studio", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Drives PSF Studio windows. Open a window on a copy of a document with studio_open, read it with studio_state, change it with studio_select, studio_set_step and studio_set_layer, call studio_wait_idle, then look with studio_capture or measure with studio_sample. Never edit a window the person is working in unless they ask.",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => Ok(server.call(&message["params"])),
            other => Err(json!({ "code": -32601, "message": format!("unknown method {other}") })),
        };
        let reply = match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        };
        if writeln!(stdout, "{reply}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            break;
        }
    }
}

fn tools() -> Value {
    let instance = json!({
        "type": "integer",
        "description": "The Studio window's process id, from studio_list. Leave it out for the window this server opened last, or the only one running."
    });
    let object = |properties: Value, required: &[&str]| json!({ "type": "object", "properties": properties, "required": required });
    json!([
        {
            "name": "studio_list",
            "description": "Lists the running PSF Studio windows: process id, document, store and title.",
            "inputSchema": object(json!({}), &[]),
        },
        {
            "name": "studio_open",
            "description": "Opens a new PSF Studio window on a store and a document, in the background, and waits until it answers. By default it opens a copy of the document beside it, so the person's file is not changed.",
            "inputSchema": object(json!({
                "store": { "type": "string", "description": "The .pgtiles store." },
                "document": { "type": "string", "description": "The document JSON. Leave out for the document beside the store." },
                "copy": { "type": "boolean", "description": "Open a copy of the document (default true)." },
                "output": {
                    "type": "string",
                    "default": DEFAULT_OUTPUT,
                    "description": if SRGB_ONLY {
                        "Only srgb8 on Windows and Linux."
                    } else {
                        "srgb8, p3-8, p3-float or p3-extended."
                    }
                }
            }), &["store"]),
        },
        {
            "name": "studio_close",
            "description": "Closes a Studio window this server opened. Refuses any other window.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_state",
            "description": "What a Studio window shows: the rows to select with their ids and settings: `tree` lists every row in the order the left pane shows it, top first (the final picture and the Finish steps of an older document, the layers, the masks, the inputs, then the stars and lines taken out of the inputs; a row uses everything below it, and a folded input's steps are left out); `inputs` lists each input with its steps in the order they run and its `stack` row; `layers` lists the layers top first with adjustment layers among them. Also the selection, each pane's label (the place wanted and the place drawn), the status line, the inputs whose tools changed since the store was prepared, the histogram's clipping, and what it is still busy with.",
            "inputSchema": object(json!({
                "instance": instance,
                "settings": { "type": "boolean", "description": "Include every step's settings (default true)." }
            }), &[]),
        },
        {
            "name": "studio_select",
            "description": "Selects a row, as a click in the tree does. `row` is a row value from studio_state, such as {\"input\": \"oiii\"} (the input after its steps, as the layers receive it), {\"input_stack\": \"oiii\"} (its Stack row: the channel stack before any step; for the stars or the line a tool took out of an input, what the tool took out), {\"input_step\": {\"channel\": \"oiii\", \"step\": \"<id>\"}}, {\"layer\": \"<id>\"}, or \"final\". The Stack row cannot be turned off, moved or removed.",
            "inputSchema": object(json!({ "instance": instance, "row": {} }), &["row"]),
        },
        {
            "name": "studio_set_split",
            "description": "Divides the canvas: one, with_picture, before_and_after, wipe or final (the final picture alone).",
            "inputSchema": object(json!({ "instance": instance, "split": { "type": "string" } }), &["split"]),
        },
        {
            "name": "studio_set_step",
            "description": "Changes a step: `settings` is merged into its settings, key by key (for a stretch, {\"model\": {\"target_background\": 0.12}}). A null removes its key, and a stretch whose `type` changes starts from that kind's settings, as the inspector's choice does ({\"model\": {\"type\": \"auto-mtf\"}} switches a stretch to automatic midtones). `enabled` turns it on or off, and `opacity` (0 to 1) sets how much of a layer's or the picture's step shows. The document is saved as Studio saves every edit. `combined` is Works on, for an adjustment of a group of inputs: true has it work on the group's inputs combined, where one group of layers shows them all; false on each input on its own.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "settings": { "type": "object" },
                "enabled": { "type": "boolean" },
                "opacity": { "type": "number" },
                "combined": { "type": "boolean" }
            }), &["step"]),
        },
        {
            "name": "studio_set_layer",
            "description": "Changes a layer: `patch` is merged into the layer as the document stores it, such as {\"opacity\": 0.5}, {\"visible\": false}, {\"blend\": \"screen\"} or {\"star_reduction\": 0.5}. A mono layer's {\"color\": [1, 0.5, 0]} is red, green and blue in Rec. 2020, the working space, so it may be wider than a display shows. On a layer that shows the stars of one input, {\"star_catalog_color\": 1} draws each star in the color the Gaia catalog measured, from 0 (off) to 2. {\"star_catalog_change\": \"hue_and_brightness\"} lets the color darken a red or blue star; the default, \"hue\", keeps each star's brightness. A null removes its key.",
            "inputSchema": object(json!({
                "instance": instance,
                "layer": { "type": "string" },
                "patch": { "type": "object" }
            }), &["layer", "patch"]),
        },
        {
            "name": "studio_undo",
            "description": "Undoes the last edit of the document, as Undo (Cmd+Z) does. Edits in quick succession, such as one slider drag, are one edit. Returns whether more can be undone and redone.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_redo",
            "description": "Makes the last edit undone again, as Redo (Shift+Cmd+Z) does.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_snapshots",
            "description": "Lists the picture's snapshots, oldest first. A snapshot holds the document and its whole history as they were when it was taken: the edits done, and the edits undone that Redo makes again, which a new edit would drop. Each has its `id`, `name`, `age`, how many edits it holds as `edits_done` and `edits_undone`, whether Studio took it itself (`automatic`), and whether the picture is at it now (`current`).",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_take_snapshot",
            "description": "Takes a snapshot of the document and its history as they are now, wherever Undo has gone back to. `name` names it; without one it is \"Snapshot 1\", \"Snapshot 2\" and so on. Take one before trying something, so the picture can go back to here whatever is edited or undone after. Answers as studio_snapshots does, with the new snapshot's id as `taken`.",
            "inputSchema": object(json!({ "instance": instance, "name": { "type": "string" } }), &[]),
        },
        {
            "name": "studio_restore_snapshot",
            "description": "Goes back to the snapshot `snapshot` (an id from studio_snapshots): the document and the history become what they were when it was taken. What is open now is kept first, as a snapshot Studio takes itself, unless a snapshot already holds exactly that. Answers as studio_snapshots does.",
            "inputSchema": object(json!({ "instance": instance, "snapshot": { "type": "string" } }), &["snapshot"]),
        },
        {
            "name": "studio_rename_snapshot",
            "description": "Names the snapshot `snapshot` (an id from studio_snapshots) `name`. Answers as studio_snapshots does.",
            "inputSchema": object(json!({ "instance": instance, "snapshot": { "type": "string" }, "name": { "type": "string" } }), &["snapshot", "name"]),
        },
        {
            "name": "studio_rename_input",
            "description": "Names the stack `input` (an input of studio_state, such as \"red.2\") `name` everywhere the picture shows it: \"R comet\", \"Ha 300 s\". The stars and line taken out of it read with the name, and layers named for it follow. An empty `name` gives back the default name. The input's own name, used by every other tool, stays. Answers with the label the picture now shows.",
            "inputSchema": object(json!({ "instance": instance, "input": { "type": "string" }, "name": { "type": "string" } }), &["input", "name"]),
        },
        {
            "name": "studio_delete_snapshot",
            "description": "Deletes the snapshot `snapshot` (an id from studio_snapshots). It cannot be brought back. The document and its history stay as they are. Answers as studio_snapshots does.",
            "inputSchema": object(json!({ "instance": instance, "snapshot": { "type": "string" } }), &["snapshot"]),
        },
        {
            "name": "studio_add_tool",
            "description": "Adds a processing tool as a step of its own: `band` is an input, such as \"luminance\", or a color group, \"rgb\" or \"lines\"; `provider` is a tool key from studio-tools, such as \"bxt\", \"sharpen-model\", \"nxt\", \"noise-model\" or \"sxt\"; `parameters` its settings. It goes after the band's tools of an earlier kind, else before Background extraction. Returns the step's id. It takes effect when the tools run again (studio_run_tools).",
            "inputSchema": object(json!({
                "instance": instance,
                "band": { "type": "string" },
                "provider": { "type": "string" },
                "parameters": { "type": "object" }
            }), &["band", "provider"]),
        },
        {
            "name": "studio_move_step",
            "description": "Moves a Linear step that changes an input, such as a tool or Background extraction, past the step before it (`later`: false) or after it (`later`: true) in `channel`'s list, as Move down and Move up do. Preparing the store runs the steps in that order, so a tool moved after Background extraction runs on the corrected stack. The tree lists a step that runs later above the steps before it. It takes effect when the tools run again.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "channel": { "type": "string" },
                "later": { "type": "boolean" }
            }), &["step", "channel"]),
        },
        {
            "name": "studio_add_step",
            "description": "Adds a step where a new step of its kind goes, as the inspector's menus do: among an input's steps for `stage` linear or stretch (with `band` an input, a group of inputs such as \"rgb\", or none for every input), as a layer's own step with `layer`, or on top of every layer for `stage` finish. `combined`: true makes an adjustment of a group of inputs work on them combined. `stage` is sources, linear, stretch, combine, finish or export; `operation` the step's name, such as \"Tone and color\", \"Tone curve\", \"Color mixer\", \"Color grading\", \"Multiscale HDR\", \"HDR to SDR\", \"Curves\" or \"Stretch\"; `band` the input it is for, when it is one input's; `layer` the layer's id for a layer's own step (stage combine); `settings` its settings (for a tool, {\"provider\": \"nxt\", \"parameters\": {}}: a tool step runs on that layer, or on the layers beneath it, when the tools run; for a Color mixer or Color grading, one number per control, keyed by group and name, such as {\"green_hue\": -0.5} or {\"shadows_hue\": 220, \"shadows_saturation\": 0.4, \"blending\": 0.5}; for a Tone curve, {\"shadows\": 0.5, \"darks\": 0, \"lights\": 0, \"highlights\": -0.3, \"splits\": [0.25, 0.5, 0.75], \"points\": [[0.2, 0.3]], \"channels\": \"luminance\"}, where a point is a brightness the regions give and the value it becomes; for a Multiscale HDR, {\"amount\": 0.5, \"starts_at\": 0.6, \"scale\": 64, \"detail\": 0.5, \"into_headroom\": 0.5}, and for an HDR to SDR, {\"starts_at\": 0.8, \"scale\": 64, \"detail\": 0}, where `starts_at` is a brightness of the picture and `scale` is in picture pixels); `mask` a mask as the document stores it, such as {\"kind\": \"range\", \"low\": 0.5, \"high\": 1.0, \"feather\": 0.1}. A finish step is added as an adjustment layer on top of every layer, which can then be moved anywhere in the stack; a star removal also adds a layer of the stars it took out. Returns the step's id and, for a finish step, its layer's id.",
            "inputSchema": object(json!({
                "instance": instance,
                "stage": { "type": "string" },
                "operation": { "type": "string" },
                "band": { "type": "string" },
                "layer": { "type": "string" },
                "settings": {},
                "mask": {},
                "combined": { "type": "boolean" }
            }), &["stage", "operation"]),
        },
        {
            "name": "studio_step_targets",
            "description": "Lists where a step can apply, as the inspector's Applies to does: each place as a `target` with its `label` and whether the step is there now (`on`), and `now`, where it is. A target is {\"input\": \"red\"}, {\"input_group\": \"rgb\"}, \"every_input\", {\"own\": \"<layer or group id>\"} or {\"beneath\": \"<group id>\" or null}. `input` is the input a step of the inputs is listed under; leave it out for a step in the layer stack.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "input": { "type": "string" }
            }), &["step"]),
        },
        {
            "name": "studio_set_step_target",
            "description": "Moves a step to apply to `target`, one of studio_step_targets, as a click on Applies to does. The step keeps its id, settings and mask. Returns the row now selected.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "input": { "type": "string" },
                "target": {}
            }), &["step", "target"]),
        },
        {
            "name": "studio_set_star_removal_runs",
            "description": "Moves a Star removal step to run before the stretch or after it, as the step's Removes stars choice does. `runs` \"before_stretch\": the tool reads the linear stacks when the picture is prepared, and the stars become inputs of their own. `runs` \"after_stretch\": the tool reads the layers as they are drawn; the step becomes a Star removal layer above the layers that show its inputs, with a layer of the stars it took out above it, screened back exactly (or the own step of the one layer that shows its input). The layers and steps of the stars inputs it made are removed. A step whose tool is starless-model, the Seiza star removal model, runs before the stretch only and is refused. Call studio_run_tools afterwards. Returns the row now selected.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "runs": { "type": "string", "enum": ["before_stretch", "after_stretch"] }
            }), &["step", "runs"]),
        },
        {
            "name": "studio_set_before_stretch",
            "description": "For a layer that shows an input, or a group, with an Output stretch of its own that is on: `before` true makes it show its input before the input's Stretch steps, so its own Output stretch is the only stretch it has. One input can then be stretched a second way on such a layer, for a bright core, behind a mask over the layer that has the first stretch. `before` false shows the input after its Stretch steps again. Returns the picture's second stretches. The partial recipe \"Second stretch for a bright core\" (studio_use_recipe) sets all of this up in the luminance part.",
            "inputSchema": object(json!({
                "instance": instance,
                "layer": { "type": "string" },
                "before": { "type": "boolean" }
            }), &["layer", "before"]),
        },
        {
            "name": "studio_match_edge",
            "description": "Starts Match at the edge for `layer`, a layer that shows its input before the input's stretch, has a Masked stretch as its own Output stretch, and has a mask. Studio measures the picture up to the layer and sets the Masked stretch's Background so that the layer is as bright as the picture beneath it where the mask is between 5% and 25%, so the join does not show as a ring. It runs in the background: call studio_wait_idle, then read `edge_match.status` in studio_state for what was set, or why nothing was. `stop` true stops the match under way and changes nothing.",
            "inputSchema": object(json!({
                "instance": instance,
                "layer": { "type": "string" },
                "stop": { "type": "boolean" }
            }), &[]),
        },
        {
            "name": "studio_set_stretch_place",
            "description": "For a group of layers that shows a whole group of channel stacks and nothing else (R, G and B, or the narrowband lines): `after` true stretches the group after its linear inputs are combined (each input's Stretch step is turned off and the group gets an Output stretch of its own); false stretches each input first. The group's Stretch choice in the inspector.",
            "inputSchema": object(json!({
                "instance": instance,
                "layer": { "type": "string" },
                "after": { "type": "boolean" }
            }), &["layer", "after"]),
        },
        {
            "name": "studio_link_stretches",
            "description": "Links the first Stretch steps of two or more inputs, such as [\"ha\", \"oiii\"]: their settings are worked out from the linked inputs together, as if they were one image, so an input that is brighter everywhere stays brighter. The linked steps share one kind of stretch and its settings, those of the first input given, and a later change to one reaches the others. An input already linked leaves its old group. studio_state lists the groups as `stretch_links`. The Link with control of an input's first Stretch step.",
            "inputSchema": object(json!({
                "instance": instance,
                "inputs": { "type": "array", "items": { "type": "string" } }
            }), &["inputs"]),
        },
        {
            "name": "studio_unlink_stretch",
            "description": "Takes one input out of the group its first stretch is linked in (studio_link_stretches), so it is stretched from its own samples again with the settings it has. A group left with one input ends.",
            "inputSchema": object(json!({
                "instance": instance,
                "input": { "type": "string" }
            }), &["input"]),
        },
        {
            "name": "studio_heal",
            "description": "Paints one heal stroke where the selection is, as the Heal tool does: on the selected input, on the selected layer alone (a stars layer included), right above the selected adjustment layer as a Heal layer on the picture as it leaves it (a star removal's starless picture, say), or on top of the picture. `points` are [x, y] in document pixels, `radius` the brush radius (20 when not given), `hardness` where the stroke's edge starts to fade as a share of the radius, from 0 to 1 (0.6 when not given), `offset` [dx, dy] where it copies from relative to each healed pixel (when not given, Studio chooses a nearby area like the stroke's surroundings, with no star in it), `matched` whether the copy is matched to the place healed along the stroke (true when not given; false copies the source as it is). Select the row first with studio_select. Returns the row the heal added. The match is measured in the background and the heal copies its source as it is until then: follow it with studio_wait_idle before reading the step or the picture.",
            "inputSchema": object(json!({
                "instance": instance,
                "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                "radius": { "type": "number" },
                "hardness": { "type": "number" },
                "offset": { "type": "array", "items": { "type": "integer" } },
                "matched": { "type": "boolean" }
            }), &["points"]),
        },
        {
            "name": "studio_set_heal",
            "description": "Changes a heal the document has, by its step id: `offset` [dx, dy] sets where it copies from relative to each healed pixel, the string \"auto\" has Studio choose a source, and `matched` says whether its copy is matched to the place healed (false copies the source as it is). What the heal adds to its copy is measured again, in the background: the step returned does not have the new match yet. Follow it with studio_wait_idle, then read the step with studio_state.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "offset": {},
                "matched": { "type": "boolean" }
            }), &["step"]),
        },
        {
            "name": "studio_paint",
            "description": "Paints one stroke of the mask brush on the selected row's mask, as the brush does: a layer's own mask (with the layer or its row in the Masks list selected), a step's mask, or a shared mask's touch-ups. `points` are [x, y] in document pixels, `radius` the brush radius (20 when not given), `hardness` where the stroke's edge starts to fade as a share of the radius (the brush's when not given), `opacity` how strongly it paints from 0 to 1 (1 when not given: an adding stroke raises the mask to that level, an erasing one lowers it by that much), and `erase` true to take away from the mask. Select the row first with studio_select; studio_state lists the mask rows under `masks` and `layer_masks`. Returns the selected row and how many strokes its mask has.",
            "inputSchema": object(json!({
                "instance": instance,
                "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                "radius": { "type": "number" },
                "hardness": { "type": "number" },
                "opacity": { "type": "number" },
                "erase": { "type": "boolean" }
            }), &["points"]),
        },
        {
            "name": "studio_remove_step",
            "description": "Removes a step from the document by its id.",
            "inputSchema": object(json!({ "instance": instance, "step": { "type": "string" } }), &["step"]),
        },
        {
            "name": "studio_set_headroom",
            "description": "Makes the picture HDR with this many stops of headroom above SDR white (0 to 4), or SDR with 0, as the Final picture's HDR setting does. `knee`, from 0.3 to 0.95, sets where every stretch but the HDR layered one continues into the headroom, as the stretch's output (0.75 when never set).",
            "inputSchema": object(json!({ "instance": instance, "stops": { "type": "number" }, "knee": { "type": "number" } }), &["stops"]),
        },
        {
            "name": "studio_color_space",
            "description": "Reads or sets the colors an export of the picture has, as Color space and Intent under Export do, and whether the canvas shows them, as Proof in the top bar does. `space` is \"display_p3\", \"srgb\", \"adobe_rgb\" or \"rec2020\". `intent` is how a color outside the space is brought inside it: \"relative\" keeps every color inside the space and moves each one outside to its edge, and \"perceptual\" compresses saturation near the edge, so saturated colors stay apart. `proof` true shows the canvas, and captures of it, in those colors. `screen_intent`, with the same two values, is how the canvas brings a color inside the screen's gamut; no export uses it. With no arguments it only reads. Answers with all of them, and with `screen`, the screen's space.",
            "inputSchema": object(json!({
                "instance": instance,
                "space": { "type": "string" },
                "intent": { "type": "string" },
                "screen_intent": { "type": "string" },
                "proof": { "type": "boolean" }
            }), &[]),
        },
        {
            "name": "studio_export",
            "description": "Exports the final picture to `path`, as Export… does, in `format` (tif, png, jpg, avif, fits or xisf; leave out for the picture's own: AVIF when it is HDR). `side` writes a smaller copy whose long side is that many pixels, sharpened a little, and null the picture's own size; the window keeps the size for later exports. A path with no extension takes the format's. Follow it with studio_wait_idle, then studio_state's export status.",
            "inputSchema": object(json!({
                "instance": instance,
                "path": { "type": "string" },
                "format": { "type": "string" },
                "side": { "type": ["integer", "null"] }
            }), &["path"]),
        },
        {
            "name": "studio_add_file_layer",
            "description": "Adds a layer on top of every layer that shows the image file at `path`, as Add › Layer › From a file… does: a TIFF, PNG, FITS or XISF file of the picture's size, or of its crop's, as an export is. `name` names the layer; left out, the layer takes the file's name. The picture keeps its own copy of the file, and the layer follows the file while it is there: a new save shows in the layer. Follow it with studio_wait_idle, then studio_state: `file_layers` lists the layer, and `status` says why a file was refused.",
            "inputSchema": object(json!({
                "instance": instance,
                "path": { "type": "string" },
                "name": { "type": "string" }
            }), &["path"]),
        },
        {
            "name": "studio_set_background_reference",
            "description": "Makes the image file at `path` (FITS, XISF or TIFF) the reference image of the Background extraction step `step`, whose method must be Multiscale (set it with studio_set_step: `{\"config\": {\"model\": {\"kind\": \"multiscale\", \"scale\": 0.125, \"smoothness\": 0.5, \"protection\": 1.0}}}`). The picture keeps its own copy of the file. A file whose header has no plate solution is plate solved from its stars before this answers, which can take a minute; one that cannot be solved is refused, and the error says why. The reference is used when the tools run (studio_run_tools): it is placed on the picture by its plate solution, and the background is fitted to what the picture has and the reference has not. Without `path`, the step's reference image is removed.",
            "inputSchema": object(json!({
                "instance": instance,
                "step": { "type": "string" },
                "path": { "type": "string" }
            }), &["step"]),
        },
        {
            "name": "studio_open_in_editor",
            "description": "Exports the final picture of the whole frame beside the document, in the format studio_editor_settings chooses (a 16-bit TIFF unless changed), and adds a layer on top of every layer that shows the file, as Open in external editor does; with `row` true, what the selected row's pane shows. With `layer`, a file layer's id, there is no export: the answer is the file that layer follows. The file opens in the app studio_editor_settings chooses, or its default app, only with `launch` true; without it, write the file yourself and the layer shows the new content. Answers with the file's path. Follow it with studio_wait_idle.",
            "inputSchema": object(json!({
                "instance": instance,
                "row": { "type": "boolean" },
                "layer": { "type": "string" },
                "launch": { "type": "boolean" }
            }), &[]),
        },
        {
            "name": "studio_editor_settings",
            "description": "Settings › External editor, which studio_open_in_editor follows and which Studio keeps for the next start. `format` is the format a picture is written in: tiff-16, tiff-32 (32-bit floats, which keep an HDR picture's values above white), xisf or fits (both 32-bit floats). `app` is the app the file opens in: on macOS the path of an application's .app, elsewhere a program's path; null for the file's default app. Leave both out to read the settings. Answers with `format` and `app`.",
            "inputSchema": object(json!({
                "instance": instance,
                "format": { "type": "string", "enum": ["tiff-16", "tiff-32", "xisf", "fits"] },
                "app": { "type": ["string", "null"] }
            }), &[]),
        },
        {
            "name": "studio_model_engines",
            "description": "Settings › Models: what the Seiza models run on, which Studio keeps for the next start. `both` true runs a model on Apple's GPU and Neural Engine at once, which is faster; false runs it on the GPU alone. Bright star cores can differ by about 1% between the two, so a picture's steps that run a Seiza model run again after a change. Leave `both` out to read the setting. Answers with `both` and `offered`, whether this computer has both engines: without them the setting has no effect.",
            "inputSchema": object(json!({
                "instance": instance,
                "both": { "type": "boolean" }
            }), &[]),
        },
        {
            "name": "studio_export_workspace",
            "description": "Writes the open picture as one stand-alone workspace file at `path` (.psfstudio is added when missing), as Export workspace… does: its document, history, the files its file layers show and its channel stacks. Follow it with studio_wait_idle, then studio_state's `status`.",
            "inputSchema": object(json!({ "instance": instance, "path": { "type": "string" } }), &["path"]),
        },
        {
            "name": "studio_import_workspace",
            "description": "Opens the workspace file at `path` as a new picture, as Import workspace… does: its files are checked and copied into the pictures folder, then its store is prepared from its stacks. Follow it with studio_wait_idle, then studio_state.",
            "inputSchema": object(json!({ "instance": instance, "path": { "type": "string" } }), &["path"]),
        },
        {
            "name": "studio_servers",
            "description": "The PSF Guard panel: the servers Studio is connected to, a connect under way (its code and approval page while it waits), and the databases, projects and targets listed for the chosen server, with each target's channel stacks.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_connect_server",
            "description": "Connects Studio to a PSF Guard server at `address`, as the PSF Guard panel's Connect does. A server with sign-in shows a code and opens its Connect PSF Studio page in the browser, where a signed-in person allows it; follow with studio_servers until the connect is gone from it.",
            "inputSchema": object(json!({ "instance": instance, "address": { "type": "string" } }), &["address"]),
        },
        {
            "name": "studio_browse_server",
            "description": "Chooses a connected `server`, a `database` id, a `project` id, a `target` id and a `document` (an id, \"latest\" or \"new\") in the PSF Guard panel, as clicking them does. Give the server first, then each next one once studio_servers lists it.",
            "inputSchema": object(json!({
                "instance": instance,
                "server": { "type": "string" },
                "database": { "type": "string" },
                "project": { "type": "integer" },
                "target": { "type": "integer" },
                "document": { "type": "string" }
            }), &[]),
        },
        {
            "name": "studio_open_server_target",
            "description": "Opens the target chosen in the PSF Guard panel, as Open does: the server's channel stacks are fetched with Studio's connection and prepared. Follow it with studio_wait_idle.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_save_picture_to_server",
            "description": "Puts the open picture on the target chosen in the PSF Guard panel as a new Studio document, as Save this picture to the target does. Studio then saves it there a few seconds after edits stop.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_save_as_variant",
            "description": "Saves the open picture as a new document in PSF Guard, on the same server target, named as a variant of the one it was (\"M 27 (variant)\"), as Save as a variant does. The document it was stays on the server as last saved; this computer goes on with the variant, which the next save creates. Refused for a picture on no server, and while a save is under way. Returns the variant's name with the servers' state.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_set_second_window",
            "description": "Opens or closes the second window, a second canvas of the open picture for a second display, and sets what it shows (macOS). `open` true opens it and false closes it. `shows` is \"selection\" (the row selected in the main window, followed as it changes), \"final\" (the final picture, whatever is selected) or \"pinned\" (what it shows now, kept while the selection changes). `split` divides its canvas as `studio_set_split` does the main one's, except a wipe. Each is optional. Returns the window's state, which `studio_state` also has as `second_window`; a window asked to open is open on the next call.",
            "inputSchema": object(json!({
                "instance": instance,
                "open": { "type": "boolean" },
                "shows": { "type": "string" },
                "split": { "type": "string" },
            }), &[]),
        },
        {
            "name": "studio_resolve_conflict",
            "description": "When another computer saved the picture's document first, keeps this computer's edits as a new document (`keep` \"copy\"), as Save as a copy does, or discards them and opens the server's newest revision (`keep` \"newer\"), as Open the newer version does.",
            "inputSchema": object(json!({ "instance": instance, "keep": { "type": "string" } }), &["keep"]),
        },
        {
            "name": "studio_sign_out_server",
            "description": "Signs Studio out of the server at `address`, as Sign out does: its token is revoked on the server and deleted from the Keychain.",
            "inputSchema": object(json!({ "instance": instance, "address": { "type": "string" } }), &["address"]),
        },
        {
            "name": "studio_show_clipping",
            "description": "Marks clipped pixels, as the Clipping toggle does, so they show in a capture: the picture is drawn gray and dim, a pixel with a channel at its pane's peak red, one pixel wider than it is, and a pixel with every channel at black blue. `on` false turns it off.",
            "inputSchema": object(json!({ "instance": instance, "on": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_signal_map",
            "description": "Measures the signal to noise of the picture's stacks, and colors the picture by it, as the Signal to noise toggle does. A pixel's signal to noise is how far the stack is above the sky there, in units of the sky's noise, before any step in this picture: below 1 it cannot be told from noise, from about 3 it shows real light, and from 10 it can take strong contrast. Answers with each stack's `sky`, `noise`, and the share of the picture above 3 (`above_3`) and above 10 (`above_10`); `stacks` is null while they are being measured, so ask again. `on` true draws the map of one stack over the picture, on the canvas alone, and `on` false takes it off; without `on` the canvas stays as it is. `input` picks the stack mapped, `strength` (0 to 1) how much of the picture the map covers. `loupe_numbers` true also shows each stack's numbers in the loupe, and studio_state then lists them under `loupe.stacks` (`sample`, `snr` of the pixel and `snr_around` of the mean of the square around it).",
            "inputSchema": object(json!({ "instance": instance, "on": { "type": "boolean" }, "input": { "type": "string" }, "strength": { "type": "number" }, "loupe_numbers": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_set_view",
            "description": "Moves the canvas's view, as panning and zooming do: `center` is the document pixel at the middle of each pane, `zoom` the screen pixels per document pixel (kept between half the fit and 8), and `fit` true shows the whole picture first: the crop, or while the Crop tool is in hand the whole uncropped picture. Answers with the view and its `turn`, the degrees a rotated crop turns the picture clockwise about the center.",
            "inputSchema": object(json!({ "instance": instance, "center": { "type": "array", "items": { "type": "number" } }, "zoom": { "type": "number" }, "fit": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_crop",
            "description": "Reads or drives the Crop tool, as the bar above the canvas and the pointer do, and answers with the crop. With no arguments it only reads. `tool` true takes the Crop tool in hand: the canvas then shows the whole picture, dimmed outside a frame that starts as the document's crop, and nothing is written to the document until `commit`. `ratio` is \"free\", \"original\", a listed ratio (\"1:1\", \"4:5\", \"5:4\", \"3:2\", \"2:3\", \"4:3\", \"3:4\", \"16:9\", \"9:16\") or any \"width:height\" such as \"2.35:1\", which is the custom ratio; the frame is fitted to it about its centre. `swap` true changes the ratio's width and height. `overlay` chooses the guides drawn inside the frame: \"none\", \"thirds\", \"grid\", \"diagonals\", \"golden_ratio\", \"golden_spiral\" or \"centre_cross\"; `flip_spiral` true turns the golden spiral to its next orientation. Guides are never exported. `angle` turns the picture under the frame, in degrees clockwise from -180 to 180, and the frame is made smaller where the turned picture does not fill it; `rotate` \"left\" or \"right\" turns it a quarter turn. `frame` is [x, y, width, height] in document pixels before the turn, or \"largest\" for the largest frame the picture holds at the angle and ratio; `move` is [dx, dy]; `drag` is {\"handle\": \"top_left\" | \"top\" | \"top_right\" | \"left\" | \"right\" | \"bottom_left\" | \"bottom\" | \"bottom_right\", \"to\": [x, y]}, a drag of that handle to a document point, which keeps the ratio and stays inside the picture. `commit` true writes the frame to the document as one edit and puts the tool down, as Return does; `cancel` true leaves the document's crop as it was, as Escape does; `tool` false puts the tool down, which commits. `set` \"automatic\", \"trimmed\" or \"whole\" sets the document's crop outright, as the Final picture's Auto, Trimmed and Whole do: automatic is the largest rectangle every input covers and keeps a turn of 90° or 180°; trimmed is the smallest rectangle that holds every pixel all inputs cover, so an edge that is not straight stays; whole is every pixel. Trimmed and whole show the picture upright. The answer's `kept` is what the picture then keeps, as left, top, right and bottom, or null for every pixel. `turn` \"left\", \"right\" or \"half\" turns the picture 90° left, 90° right or 180° as one edit, as the top bar's Turn buttons do: it needs no tool in hand, keeps the part of the picture the crop shows and resamples no pixel. `fit` true fits the view afterwards. `pointer` is a list of two or more [x, y] window points: a press of the mouse at the first, a move to each of the others and a release at the last, which the window takes after the answer, so a drag on a handle, inside the frame or outside it (which rotates the picture) is done as a person does it; aim it with `frame_in_window` from the answer, the frame's left, top, right and bottom in window points, and read the result with a second call. `key` \"enter\" or \"escape\" presses Return or Escape in the window, which commit and cancel the crop, likewise after the answer. Arguments are applied in this order: set, tool, ratio, swap, overlay, flip_spiral, rotate, angle, frame, move, drag, commit or cancel, fit, pointer, key. The answer has the document's crop (`document`, with `angle` when it is rotated), its frame, the frame being set and whether it differs from the document's (`setting`), the ratio, the overlay and the view with its turn.",
            "inputSchema": object(json!({
                "instance": instance,
                "tool": { "type": "boolean" },
                "set": { "type": "string" },
                "ratio": { "type": "string" },
                "swap": { "type": "boolean" },
                "overlay": { "type": "string" },
                "flip_spiral": { "type": "boolean" },
                "angle": { "type": "number" },
                "rotate": { "type": "string" },
                "turn": { "type": "string" },
                "frame": { "type": ["array", "string"], "items": { "type": "number" } },
                "move": { "type": "array", "items": { "type": "number" } },
                "drag": { "type": "object" },
                "commit": { "type": "boolean" },
                "cancel": { "type": "boolean" },
                "fit": { "type": "boolean" },
                "pointer": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                "key": { "type": "string" }
            }), &[]),
        },
        {
            "name": "studio_start",
            "description": "Reads or drives the start page, which Studio shows when no picture is open and which Open shows over the picture: `show` true shows it and false shows the picture again; `open` is the store path of one of the pictures Studio keeps, to open as a click on its row does. Answers with whether the page shows, whether a picture is open, and the pictures listed, newest first, each with its title, its store and document paths, the line under its title, and whether it is the one open. With no arguments it only reads.",
            "inputSchema": object(json!({ "instance": instance, "show": { "type": "boolean" }, "open": { "type": "string" } }), &[]),
        },
        {
            "name": "studio_scan_frames",
            "description": "Reads the headers of the frames in `inputs`, a list of folders and FITS or XISF files with a target's light frames and its calibration frames, and shows them under New picture from light frames on the start page, replacing the folders chosen there. Folders are read with the folders inside them. Answers with what the scan has found so far: `scanning` is true until every header is read and the calibration frames are matched; then `found` lists each target (the lights' OBJECT header) with its filters, frame counts and exposure time, under `telescopes` the telescopes and cameras a filter's lights are from when there is more than one, and under `matched` how many of a filter's lights have matching bias frames, darks, dark flats and flats; the light and calibration frames in each input; the calibration frames counted by kind; and the files left out. `stacked_lights` is true when the inputs have stacked images and no light frames: the stacked images are then the lights, stacked as they are with no calibration, and those of one OBJECT that point at different fields are targets of their own, named as panels (`M31 panel 1`). `stacks_set_aside` counts the stacked images left out because the inputs also have light frames. `target`, `panels` (the targets to stack as the panels of one mosaic, in place of `target`), `leave_out` (the filters not to stack) `calibration` (auto, on or off) and `stacking` set the choices the start page shows, and `request` is what Stack and open would stack. With no `inputs` it answers for the scan last started. Nothing is stacked: pass the request to studio_stack_frames.",
            "inputSchema": object(json!({ "instance": instance, "inputs": { "type": "array", "items": { "type": "string" } }, "target": { "type": "string" }, "panels": { "type": "array", "items": { "type": "string" } }, "leave_out": { "type": "array", "items": { "type": "string" } }, "calibration": { "type": "string", "enum": ["auto", "on", "off"] }, "stacking": { "type": "object" } }), &[]),
        },
        {
            "name": "studio_stack_frames",
            "description": "Stacks light frames into a picture, as Stack and open does on the start page. `inputs` is a list of folders and frame files with one target's lights and its bias frames, darks, dark flats and flats. Studio sorts the frames by their headers, matches the calibration frames to the lights, builds the masters, stacks each filter, and opens the stacks as a picture. `target` is the OBJECT header of the lights to stack, needed when the inputs have more than one target. `panels` lists the OBJECT headers of the targets that are the panels of one mosaic: a single-telescope mosaic needs aligned lights from at least two panels per filter and lists any omitted panels, so neighboring panels must overlap; with `panels`, `target` is the picture's name and can be left out. `leave_out` lists the target's filters that are not stacked, by their FILTER header, with `No filter` for lights without one. `calibration` is `auto` (apply every master that can be built, except a flat with no bias or dark master; the default), `on` (apply every master that can be built, and fail a filter whose calibration cannot be built) or `off` (stack the lights as they are). `stacking` sets how the lights are stacked: `method` (`normalization` local_background, global or local; `weighting` noise or equal; `registration` quadratic, affine or similarity; `interpolation` lanczos3 or bilinear; `final_pass` reintegrate or draft; `bayer_drizzle` true to integrate a one-shot color frame's photosites; `drizzle` {`scale` 1 to 4, `drop_shrink` above 0 and at most 1, or absent for automatic}, which needs the reintegrate final pass), and `selection` (absent stacks every light; otherwise {`minimum_relative_signal` and `minimum_relative_stars`, shares 0 to 1 of the median light's, `elongation_sigma` and `star_size_sigma`, robust spreads above the median}) to leave out poor lights, each listed with its reason under the run's `rejected`, and `telescopes` (`fuse`, the default: a filter's lights from more than one telescope or camera are stacked for each telescope and the stacks are fused, each counting by how sharp and how clean it is, which needs the star catalog, and a mosaic is stacked and fused the same way, with a stack for each group of a telescope's panels that touch; `together`: all of the filter's lights make one stack), and `cover`, the part of the sky a picture from several telescopes covers, where every filter is placed on the same pixels (`one_frame`, the default: the frame of the telescope with the finest pixels; `all_sky`: every telescope's frame; a mosaic always covers all of its panels). Fields left out keep their defaults. The run takes minutes for a few hundred frames: follow it with studio_wait_idle or studio_state, whose `stacking_run` lists each filter with what the run is doing to its stack, and `error` when the run did not finish. The same inputs, target and filters are the same picture, so stacking them again updates its stacks and keeps its edits.",
            "inputSchema": object(json!({ "instance": instance, "inputs": { "type": "array", "items": { "type": "string" } }, "target": { "type": "string" }, "panels": { "type": "array", "items": { "type": "string" } }, "leave_out": { "type": "array", "items": { "type": "string" } }, "calibration": { "type": "string", "enum": ["auto", "on", "off"] }, "stacking": { "type": "object" } }), &["inputs"]),
        },
        {
            "name": "studio_picture_files",
            "description": "Reads the stack files of the open picture as Picture setup lists them under Stack files: each file with its channels, whether the picture already has it (`in_the_picture`), what it holds (`holds`: stack, stars or comet) and whether that can change, with `changed` true when the list has changes the picture does not have yet, `problems`, the reasons the picture cannot be prepared from the list as it stands, `fusing`, a sentence for each channel with more than one stack on the list, which Studio fuses into one stack (this needs the star catalog), and `fused`, how each fused stack of the picture was made: each file's share and the pixels the stack is on. `cover` is the part of the sky a picture with fused stacks covers: `one_frame` (the frame of the telescope with the finest pixels; the default) or `all_sky` (every stack's frame). Changing it for an edited picture moves its crop and masks off their places. `add` puts FITS or XISF stack files on the list. `set` changes one listed file: `file`, with `holds`, and for a file the picture does not have yet `channel` (luminance, red, green, blue, ha, oiii or sii). `discard` true reads the list from the picture again. `apply` true prepares the picture again from the list, as Prepare the picture again does: call studio_wait_idle afterwards. A picture from a PSF Guard server has no stack files here.",
            "inputSchema": object(json!({ "instance": instance, "add": { "type": "array", "items": { "type": "string" } }, "set": { "type": "object", "properties": { "file": { "type": "string" }, "holds": { "type": "string", "enum": ["stack", "stars", "comet"] }, "channel": { "type": "string" } }, "required": ["file"] }, "cover": { "type": "string", "enum": ["one_frame", "all_sky"] }, "discard": { "type": "boolean" }, "apply": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_stacking",
            "description": "Reads how the open picture was stacked from light frames: the folders it reads (`inputs`), its target, and under `last_run` each filter's stack with the number of frames stacked, the frames left out and why, the stack's notes, under `fused` each telescope's share of a stack fused from several telescopes' stacks, and the calibration masters applied. Answers null for a picture that was not stacked in Studio. `folders` is Setup's sentence on whether the folders changed since the last run, `folders_changed` whether the stacks need a run to catch up, `folders_now` the frame files the folders have now (null while Studio is still looking: ask again; `check` true looks again), and `last_failure` a run that did not finish. `add_inputs` and `remove_inputs` change the folders the picture is stacked from, as Add folders and Remove do in Picture setup; nothing is stacked until an update. With `update` true it reads the folders again, adds new frames to the stacks they belong to, builds again a stack whose frames or calibration frames changed, and prepares the picture again with its edits kept, as Update stacks does in Picture setup. With `fresh` true it stacks every frame again, as Stack everything again does. `stacking` changes how the picture's lights are stacked, as Picture setup's Stacking buttons do, with the fields studio_stack_frames describes; it applies at the next update.",
            "inputSchema": object(json!({ "instance": instance, "update": { "type": "boolean" }, "fresh": { "type": "boolean" }, "check": { "type": "boolean" }, "add_inputs": { "type": "array", "items": { "type": "string" } }, "remove_inputs": { "type": "array", "items": { "type": "string" } }, "stacking": { "type": "object" } }), &[]),
        },
        {
            "name": "studio_server_stacks",
            "description": "Reads how the open picture's stacks from a PSF Guard server stand against the server's list now, as Picture setup shows: under `stacks` each stack's filter, whether WBPP made it, its frames and exposure, and `on_the_server` (Up to date, Built again, No longer listed, New, or empty until the server answers); `status` is Setup's sentence, `wants_update` whether an update has anything to do, `reframed` whether the stacks built again have another frame or size, and `both_makers` whether the target has stacks PSF Guard made and stacks WBPP made. Answers null for a picture no server sent. `asked` is false until the server has answered: read again. `check` true asks the server again. `update` true downloads the stacks the server built again and prepares the picture from them, keeping its edits. `wbpp` true or false opens the picture from the stacks WBPP made or the stacks PSF Guard made. An update is a run: call studio_wait_idle after it.",
            "inputSchema": object(json!({ "instance": instance, "check": { "type": "boolean" }, "update": { "type": "boolean" }, "wbpp": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_loupe",
            "description": "Turns the pixel loupe on, as the Loupe toggle does, and reads the picture's own pixels around document pixel `x`, `y` in pane `pane` (0, the first, unless given). `studio_state` then lists the reading under `loupe`: the pixel's red, green and blue in the working space, the pane's peak, its CIE coordinates (`cie`: 1931 `x`, `y` and `luminance`, and `lab`, for D65 white), how far its color is outside the picture's Color space and the screen's gamut (`gamut`; null for inside), and how many of the pixels read are clipped to white and to black. studio_signal_map with `loupe_numbers` true adds each stack's signal to noise there. `on` false turns the loupe off.",
            "inputSchema": object(json!({ "instance": instance, "on": { "type": "boolean" }, "x": { "type": "integer" }, "y": { "type": "integer" }, "pane": { "type": "integer" } }), &[]),
        },
        {
            "name": "studio_highlights",
            "description": "Lists the parts of the picture the person pointed at with the Highlight tool, so you know what they mean by \"this\" or \"here\", with any you added. Each has its `number` from 1 in the order drawn, who drew it (`by`: \"person\" or \"assistant\"), its `center`, and the rectangle around it as `x`, `y`, `width` and `height`, all in pixels of the picture, whose size is `picture`. Pass a highlight's rectangle to studio_sample to look at it at full resolution. `studio_state` lists the same under `highlights`. The window draws each highlight in yellow with its number; studio_capture shows the canvas without them. Read them again when the person says they highlighted something.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_highlight",
            "description": "Draws a highlight on the canvas to point something out to the person: the ellipse inside the rectangle at `x`, `y`, `width` by `height`, in pixels of the picture. `note` says what it shows, for your own later reading. A highlight changes nothing in the picture and is not saved. Answers as studio_highlights does. A window keeps 16 highlights; one more replaces the oldest.",
            "inputSchema": object(json!({ "instance": instance, "x": { "type": "number" }, "y": { "type": "number" }, "width": { "type": "number" }, "height": { "type": "number" }, "note": { "type": "string" } }), &["x", "y", "width", "height"]),
        },
        {
            "name": "studio_clear_highlights",
            "description": "Removes highlight `number` (from 1, as studio_highlights lists them), or every highlight when no number is given. Answers as studio_highlights does.",
            "inputSchema": object(json!({ "instance": instance, "number": { "type": "integer" } }), &[]),
        },
        {
            "name": "studio_resize",
            "description": "Resizes the window's content to `width` by `height` points (at least 400 by 300), as dragging its corner does, to check a layout at another size.",
            "inputSchema": object(json!({ "instance": instance, "width": { "type": "number" }, "height": { "type": "number" } }), &["width", "height"]),
        },
        {
            "name": "studio_hover",
            "description": "Moves the pointer to `x`, `y` in window points with no button held, as a hover does, so the control there shows its tooltip after the usual wait: its name and what it does. Follow it with studio_capture of the window to read the tooltip. The top bar is the window's first 44 points; the tool strip is the column at the canvas's left edge.",
            "inputSchema": object(json!({ "instance": instance, "x": { "type": "number" }, "y": { "type": "number" } }), &["x", "y"]),
        },
        {
            "name": "studio_brush",
            "description": "Sets the tool in hand and its brush, as the tool strip, the bar above the canvas and the pointer do, and answers with it: `tool` is \"pan\", \"brush\" (the mask brush, for a row that can have a mask), \"heal\" or \"highlight\"; `size` the brush's radius in points on screen (2 to 200); `feather` the share of the radius over which a stroke's edge fades (0 to 1); `opacity` how strongly the mask brush paints (0.01 to 1); `heal_offset` where the heal strokes made from now on copy from, as [dx, dy] in document pixels, or \"auto\" to have Seiza choose a source for each stroke; `heal_matched` whether those strokes' copies are matched to the place healed (Matched) or copied as they are (Exact); `at` the document pixel [x, y] the pointer is over, where the canvas draws the brush's outline, or null for off the canvas. Anything left out stays as it is. `studio_state` lists the same under `brush`, with the radius in document pixels at the current zoom and the Blur a painted mask has or will be made with.",
            "inputSchema": object(json!({ "instance": instance, "tool": { "type": "string" }, "size": { "type": "number" }, "feather": { "type": "number" }, "opacity": { "type": "number" }, "heal_offset": { "type": ["array", "string"], "items": { "type": "integer" } }, "heal_matched": { "type": "boolean" }, "at": { "type": ["array", "null"], "items": { "type": "number" } } }), &[]),
        },
        {
            "name": "studio_move_layer",
            "description": "Moves a layer one place up (`up` true, the default) or down the stack, as Move up and Move down do: a group's layer within its group, a top-level layer or group past the next one, a group with its layers.",
            "inputSchema": object(json!({ "instance": instance, "layer": { "type": "string" }, "up": { "type": "boolean" } }), &["layer"]),
        },
        {
            "name": "studio_use_recipe",
            "description": "Uses a recipe from the Recipe menu, by its name there. A recipe under \"Start again from a recipe\", such as \"LRGB\" or \"Narrowband with RGB stars\", makes the picture's parts again. A recipe under \"Add to this picture\", such as \"Super luminance\", \"RGB stars\", \"Emission lines\" or \"Masked stretch with a Curves layer\", changes only what it is for and returns each change as `changes`: `text`, and `replaces` true when the change removes or replaces something the picture had. With `preview` true nothing changes, and the answer is what the recipe would change. With `ask` true nothing changes either: the window shows the recipe's question, with its changes, and the person confirms or cancels there. A name that does not fit the picture is refused with the names that do. A recipe that shows stars apart has them separated, which runs the tools.",
            "inputSchema": object(json!({ "instance": instance, "name": { "type": "string" }, "preview": { "type": "boolean" }, "ask": { "type": "boolean" } }), &["name"]),
        },
        {
            "name": "studio_add_part",
            "description": "Adds a part, as the Add part menu does, by its name there: \"Nebula\", \"Color\", \"Luminance\", \"Super luminance\", \"Synthetic luminance from RGB\", \"Luminance from Ha\", \"Synthetic luminance\", \"Stars\", \"RGB stars\", \"Stars from Ha and OIII\" or \"Emission lines\". A part that shows stars apart has them separated, which runs the tools. \"Synthetic luminance\" adds an input of that name, made from Ha, OIII and SII when the tools run. \"Super luminance\" adds an input of that name, made from luminance, red, green and blue; \"Synthetic luminance from RGB\" does the same from red, green and blue in a picture with no luminance stack.",
            "inputSchema": object(json!({ "instance": instance, "kind": { "type": "string" } }), &["kind"]),
        },
        {
            "name": "studio_set_tool",
            "description": "Chooses an input's processing tool of one kind: `category` sharpen, denoise or star_removal, `provider` such as bxt, sharpen-model, nxt, noise-model, sxt or starless-model (leave out for none). starless-model, the Seiza star removal model, needs the star catalog and a plate solve of the first stack, which Studio makes before the tools run. Run the tools to apply it.",
            "inputSchema": object(json!({
                "instance": instance,
                "input": { "type": "string" },
                "category": { "type": "string" },
                "provider": { "type": "string" }
            }), &["input", "category"]),
        },
        {
            "name": "studio_settings",
            "description": "The Settings page's Catalogs and models: one row each for the Gaia DR4 catalogs (a set of the star catalog, the blind index, Gaia photometry and the star distances, in a smaller and a bigger size), each of those catalogs, Gaia spectra, the object catalog, the object distances, the Seiza noise model, the Seiza sharpen model, the Seiza star removal model and ONNX Runtime, with its state (installed, read_from_server, installing, not_installed or failed), where it is, its size, the install under way, how the last install ended, and the sources it can be installed from, the preferred one first; a source of the row gaia_dr4 has the `set` it installs. `detail` is what an installed row holds, such as Gaia DR4 to magnitude 17. Also the connected servers that were asked and the folders Studio installs into. `show` true shows the page and asks the connected servers again; false takes the page away.",
            "inputSchema": object(json!({ "instance": instance, "show": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_install",
            "description": "Installs one row of Settings, as its button does: `key` is gaia_dr4, gaia_photometry, gaia_spectra, star_catalog, blind_index, object_catalog, star_distances, object_distances, noise_model, sharpen_model, starless_model or onnx_runtime. The row gaia_dr4 installs a set of Gaia DR4 catalogs, which Studio plate solves and color calibrates with and reads star distances from: `set` \"smaller\" is stars to magnitude 13, about 1.6 GB, and \"bigger\" is stars to magnitude 17, about 17 GB; without `set`, the set the row offers first. The catalogs gaia_photometry, star_catalog, blind_index and star_distances come with a set; the public download of each of those rows is its Gaia DR3 catalog, which Studio reads when no set is installed, and for gaia_photometry also beside the smaller set. Without `source`, the row's preferred source is used; `source` \"server\" downloads a connected PSF Guard server's copy (`address` chooses the server), and \"public\" downloads from Seiza's catalogs, or for ONNX Runtime its release. A catalog is hundreds of megabytes or more. Follow with studio_settings until the row's state is no longer installing.",
            "inputSchema": object(json!({
                "instance": instance,
                "key": { "type": "string", "enum": ["gaia_dr4", "gaia_photometry", "gaia_spectra", "star_catalog", "blind_index", "object_catalog", "star_distances", "object_distances", "noise_model", "sharpen_model", "starless_model", "onnx_runtime"] },
                "source": { "type": "string", "enum": ["server", "public"] },
                "set": { "type": "string", "enum": ["smaller", "bigger", "deepest"], "description": "What the row gaia_dr4 installs: the smaller or the bigger Gaia DR4 set, or deepest, the star catalog to magnitude 20 with its blind index (about 12 GB), which adds to a set." },
                "address": { "type": "string", "description": "The server to download from, as studio_settings lists it." },
            }), &["key"]),
        },
        {
            "name": "studio_gaia_dr4",
            "description": "The Gaia DR4 block of the Color calibration step: `words` is its sentence and `button` its button (check, download, stop or calibrate_again), with `cells`, the Gaia DR4 sky cells the picture touches, and `working` while a check or a download runs. `shown` is false when the picture is calibrated against Gaia DR4 already, has no plate solve, or needs a catalog from Settings first. With `action`, clicks the button of that name when the block shows it: check reads what Seiza publishes for the picture's sky cell, download installs it (6 MB to 580 MB; the button's label has the size) and then calibrates the picture again. Follow with studio_gaia_dr4 until `working` is null.",
            "inputSchema": object(json!({
                "instance": instance,
                "action": { "type": "string", "enum": ["check", "download", "stop", "calibrate_again"] },
            }), &[]),
        },
        {
            "name": "studio_depth_planes",
            "description": "The nebulae and dust clouds that lie nearer or farther than the picture's main nebula, as From depth in the Masks section finds them: `main_nebula` with its distance in parsecs and how it was found, and `planes`, nearest first, each with its id, name, `distance_pc`, `side` (in_front or behind the main nebula), whether it is `dark`, and the `share` of the picture it covers. Distances come from the object catalog and from Gaia's star distances, not from the picture's brightness. The picture keeps what was found; with none kept, or with `again` true, Studio looks now, which renders the whole picture and takes about ten seconds, and this waits for it: `search` then has Seiza's notes. Needs a plate solve and the Object catalog, Object distances and Star distances from Settings. An empty `planes` means nothing on the picture lies at a distance of its own.",
            "inputSchema": object(json!({ "instance": instance, "again": { "type": "boolean" } }), &[]),
        },
        {
            "name": "studio_add_depth_mask",
            "description": "Adds a mask of depth planes, as From depth does, and selects it. `planes` lists the planes to cover by id or name, from studio_depth_planes; with none, the nearest plane. `side` (in_front or behind) makes one mask of every plane on that side of the main nebula instead. `layer` is put behind the mask when given, and `inverted` uses the mask's inverse. Answers with the mask's id. To stretch a plane on its own, put a layer that shows its input before the stretch, with its own Output stretch, behind this mask.",
            "inputSchema": object(json!({
                "instance": instance,
                "planes": { "type": "array", "items": { "type": "string" } },
                "side": { "type": "string", "enum": ["in_front", "behind"] },
                "layer": { "type": "string" },
                "inverted": { "type": "boolean" },
            }), &[]),
        },
        {
            "name": "studio_video",
            "description": "The picture's fly-through video: a camera that flies toward the main nebula, past the stars and the clouds in front of it, through a list of `stops`. Answers with the video's settings, each stop (its `id`, `name`, where it looks, `fly_in`, `zoom`, `turn`, `travel` and `hold` in seconds, and when the camera arrives and leaves), the `scene` (ready, preparing, or refused with `why`), what PSF Studio changed of the stops so the frame stays inside the picture (`notes`), and whether ffmpeg was found. With `open` true it opens the video mode and waits while the scene is prepared, which takes many seconds; false shows the picture again. `stop` selects a stop and `seconds` shows the frame at that time. A fly-through needs a layer of removed stars, a plate solve and the object and star distance catalogs. The picture has a second video, the steps video, which shows how the picture was processed: the stacked picture, then the picture after each step in the order the steps run, then the finished picture. `kind` (fly_through or steps) chooses which of the two the video mode shows, and the answer's `kind` is the one that shows. `steps` in the answer is the steps video: its settings, its `keys` (key frames, each with its `id`, `name`, what it `shows`, its `view` and what it `follows`, `title`, `aim`, `zoom`, `travel`, `hold`, `before`, and when the video arrives and leaves) and its `points`, the steps a key frame can show, grouped as `detail` says. A key frame's `settings` are the lines the video lists there, each with its `label`, `value`, the value a new step `started` with, and its `state` (as_started, changed, changing when this key frame makes the change, or not_yet when a later one does). `setting_changes` are the changes a key frame of those steps can make, in order, and `settings_made` is how many of them the key frame's picture has: null is all of them. A key frame's `change` is how much its steps change its picture, measured once the pictures are drawn: the mean over the picture of how far red, green and blue move, from 0 to 1, and null before that. A key frame that is still as planned is fitted to it: one that changes less than 0.001 is short and has no `before`, and a magnified one has its `aim` on the part that changes most. A key frame's `change` is how much its steps change its picture, measured once the pictures are drawn: the mean over the picture of how far red, green and blue move, from 0 to 1, and null before that. A key frame that is still as planned is fitted to it: one that changes less than 0.001 is short and has no `before`, and a magnified one has its `aim` on the part that changes most. A key frame with a `before` shows the picture before its steps first, in the same view (`before_shows`), for that many seconds, then changes to the picture with them, which shows from `shown_from`. While the steps video shows, `stop` selects a key frame, and `scene` has how many `pictures` were drawn and what they do not have (`not_drawn`). A steps video needs no catalogs.",
            "inputSchema": object(json!({
                "instance": instance,
                "kind": { "type": "string", "enum": ["fly_through", "steps"] },
                "open": { "type": "boolean" },
                "stop": { "type": "string" },
                "seconds": { "type": "number" },
            }), &[]),
        },
        {
            "name": "studio_set_video",
            "description": "Changes the picture's video, which the document keeps. Each setting given is changed: `frame` (hd 1920×1080, uhd 3840×2160, square, tall, or picture for the picture's own shape), `fps` (24, 30, 50 or 60), `looped`, `titles` (show each stop's title), `labels` (name the catalog's objects), `fine` (steadier fine detail, slower export) and `watermark`. `stops` replaces the list of stops, two at least. Each stop has `aim` ([x, y] in the document's pixels, or null for the middle of the picture), `fly_in` (0, the picture as taken, to 0.95), `zoom` (1 to 8), `turn` in degrees, `travel` (seconds from the stop before) and `hold` (seconds it stays), `title`, and `depth_pc` (the distance of what `aim` is on, such as a depth plane's). A stop that gives the `id` of one already there keeps whatever it does not give. `kind` (fly_through or steps) chooses the video the mode shows. `steps` changes the steps video, each setting when given: `frame`, `fps`, `change` (fade, the next picture comes in over the one before; or wipe, a line moves across the picture), `titles`, `watermark`, `settings` (which settings of a key frame's steps the video lists above the title: off, changed for those that differ from a new step's, or all), `each_setting` (true, as a video starts, plans one key frame of a step as it was added and one more for each of its changed settings, for the steps PSF Studio redraws from their settings: stretches, curves and the steps of layers; giving it plans the key frames again), `plan` (true replaces the key frames with one for the stacked picture, one for each point and one for the finished picture; a point of deconvolution, sharpening or noise reduction alone is planned at a zoom of 4 on the middle of the picture, so set its `aim` to a place with detail, and a point of color calibration or linear fit alone before the stretch is planned short, without a before) and `detail`, which groups the steps into the points and plans the key frames again: steps (each step), edits (an input's steps before its stretch, its stretch, its steps after it, each layer's edits, and the steps on the whole picture that run together) or parts (each input and each layer once). A picture with many steps starts with edits. `keys` in `steps` replaces the key frames, one at least. Each key frame has `shows` (stacks, finished, or the `step` of one of the `points` studio_video lists), `view` (edited follows the input, layer or matching star group. picture shows the whole picture. compare shows new picture defaults for stacks or a difference card for RGB calibration or background extraction. The default is edited), `mask` (when can_show_mask is true, set mask to true to show the layer mask. Follow it with the same shows and mask false to show the effect. Mask frames have no before), `title` (shown while the video is there; without one the key frame is titled with its step's name), `aim` ([x, y] in the document's pixels, or null for the middle), `zoom` (1 to 8), `travel` and `hold` in seconds, and `before` (seconds the key frame first shows the picture before its steps, such as an input before its stretch, which is drawn as it is, without the automatic stretch; 0 for none), and `settings_made` (how many of studio_video's `setting_changes` the key frame's picture has, the others with the value a new step starts with: 0 is the step as it was added, and null is every change; a key frame with a number above 0 makes that change as the video comes to it, and its before is the picture without it). A key frame that gives the `id` of one already there keeps whatever it does not give. Several key frames can show the same step, so the view can move to what a step changed. Answers as studio_video does.",
            "inputSchema": object(json!({
                "instance": instance,
                "frame": { "type": "string", "enum": ["hd", "uhd", "square", "tall", "picture"] },
                "fps": { "type": "integer", "enum": [24, 30, 50, 60] },
                "looped": { "type": "boolean" },
                "titles": { "type": "boolean" },
                "labels": { "type": "boolean" },
                "fine": { "type": "boolean" },
                "watermark": { "type": ["string", "null"] },
                "stops": { "type": "array", "items": { "type": "object" } },
                "kind": { "type": "string", "enum": ["fly_through", "steps"] },
                "steps": {
                    "type": "object",
                    "properties": {
                        "frame": { "type": "string", "enum": ["hd", "uhd", "square", "tall", "picture"] },
                        "fps": { "type": "integer", "enum": [24, 30, 50, 60] },
                        "change": { "type": "string", "enum": ["fade", "wipe"] },
                        "titles": { "type": "boolean" },
                        "watermark": { "type": ["string", "null"] },
                        "settings": { "type": "string", "enum": ["off", "changed", "all"] },
                        "each_setting": { "type": "boolean" },
                        "plan": { "type": "boolean" },
                        "detail": { "type": "string", "enum": ["steps", "edits", "parts"] },
                        "keys": { "type": "array", "items": { "type": "object" } },
                    },
                },
            }), &[]),
        },
        {
            "name": "studio_video_interest",
            "description": "Lists the parts of the picture worth a closer view in a video, to aim key frames and stops at. `detail` is the parts with the most detail, the one with most first: each has `x` and `y`, the pixel of the document at its middle (what a key frame's or a stop's `aim` takes), its `width` and `height`, and a `score`, which is 1 for the picture's average and 3 for three times that. Each part is as large as a frame shows at `zoom` (3 without it), no two overlap, and `count` is how many to give (6 without it). The detail is measured on the picture made small, so stars do not count; `measured_on` says which picture. `objects` is the catalog's objects on the picture, each with its `name`, `kind`, `center` and `radii`; `objects_missing` says why when there are none to give. `kind` (fly_through or steps) chooses the video to measure for, and the one that shows without it; the video mode opens and its scene is prepared first. For the fly-through, the detail is of the picture without its stars, and `tour_objects` are the objects studio_plan_video_tour visits without `places`. For the steps video, the detail is of the finished picture, and `key`, a key frame's id or its place counted from 1, adds `key.changes_most`: the parts that key frame's steps change most, in the key frame's view.",
            "inputSchema": object(json!({
                "instance": instance,
                "kind": { "type": "string", "enum": ["fly_through", "steps"] },
                "zoom": { "type": "number" },
                "count": { "type": "integer" },
                "key": { "description": "A key frame's id, or its place counted from 1." }
            }), &[]),
        },
        {
            "name": "studio_plan_video_tour",
            "description": "Replaces the fly-through video's stops with a tour: from the whole picture to each place and back. Without `places` the tour is of the catalog's objects on the picture, each stop titled with its object's name; `objects` is how many to visit, and without it every one worth a visit. With `places` the tour is of those: each has `x` and `y`, the pixel of the document at its middle, and may have a `radius` in those pixels (or a `width` and `height`, as studio_video_interest gives a part) and a `title`. The camera flies near enough that a place fills about three fifths of the frame's shorter side. Places are visited in a short round, not in the order given; the first three given stay half as long again. `hold` is the seconds at each place (1.5 without it) and `motion` how much the camera turns and pans on the way: 0 for none, 1 without it, 2 for twice that. A place is framed as a part of the main nebula, so one on a cloud in front of it is framed a little wide. Opens the video mode and prepares the scene first. Answers as studio_video does. Undo brings the stops back.",
            "inputSchema": object(json!({
                "instance": instance,
                "objects": { "type": "integer" },
                "places": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "radius": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" },
                            "title": { "type": "string" }
                        },
                        "required": ["x", "y"]
                    }
                },
                "hold": { "type": "number" },
                "motion": { "type": "number" }
            }), &[]),
        },
        {
            "name": "studio_video_frame",
            "description": "One frame of the video as an image: the frame at `seconds`, or the one in which the video reaches `stop`, the id of a stop or of a steps video's key frame, or its place counted from 1. For a key frame that shows a before, `before` true gives the frame of the picture before its steps. `side` is the frame's longer side in pixels (1280 unless given), and `path` a PNG file to save it as. Also answers with the video's length, the frame's number and when the video reaches and leaves each stop or key frame. `kind` (fly_through or steps) chooses the video; without it, the one the video mode shows. Opens the video mode and prepares the scene first.",
            "inputSchema": object(json!({
                "instance": instance,
                "kind": { "type": "string", "enum": ["fly_through", "steps"] },
                "seconds": { "type": "number" },
                "stop": { "type": ["string", "integer"] },
                "before": { "type": "boolean" },
                "side": { "type": "integer" },
                "path": { "type": "string" },
            }), &[]),
        },
        {
            "name": "studio_export_video",
            "description": "Writes the video and waits until it is written: to the video file `path` (`format` is h264, hevc, or hdr for an HDR10 video of an HDR picture), or as numbered PNG frames into `frames_folder`, which are SDR. Give one of the two. `encoder` chooses what writes a video file: ffmpeg (.mp4, .mov or .mkv; an HDR video needs an ffmpeg whose libx265 encodes 10 bits), or computer for the encoder of macOS (.mp4, .m4v or .mov) or of Windows (.mp4 or .m4v), which needs no ffmpeg; without it, the computer's own when it can write the video, else ffmpeg. On Linux a video file needs ffmpeg. `studio_video` answers with which the computer has. `kind` (fly_through or steps) chooses the video; without it, the one the video mode shows. A steps video draws each of its pictures at the video's size as it reaches them. Opens the video mode and prepares the scene first. Answers with how the export ended.",
            "inputSchema": object(json!({
                "instance": instance,
                "kind": { "type": "string", "enum": ["fly_through", "steps"] },
                "path": { "type": "string" },
                "frames_folder": { "type": "string" },
                "format": { "type": "string", "enum": ["h264", "hevc", "hdr"] },
                "encoder": { "type": "string", "enum": ["ffmpeg", "computer"] },
                "hevc": { "type": "boolean", "description": "The earlier way to ask for HEVC; `format` wins." },
            }), &[]),
        },
        {
            "name": "studio_stop_install",
            "description": "Stops the install of the Settings row `key`, or every install when `key` is left out, as the row's Stop does. A stopped install removes its partial files.",
            "inputSchema": object(json!({ "instance": instance, "key": { "type": "string" } }), &[]),
        },
        {
            "name": "studio_stop_run",
            "description": "Stops the run in hand, as Stop in the top bar does: the tool running is ended, the store and the picture stay as they were, and what finished is kept for the next run.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_tools",
            "description": "Lists the processing tools this computer has, as Studio's Tools controls list them: each provider with its kind, how many settings it has, and why it cannot run when it cannot; and where the rc-astro program was found.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_run_tools",
            "description": "Runs every input's processing tools and prepares the store again, as Run tools does.",
            "inputSchema": object(json!({ "instance": instance }), &[]),
        },
        {
            "name": "studio_wait_idle",
            "description": "Waits until the canvas shows the document as it is: scenes built, panes showing their places, tiles loaded, samplings read and no task running. Returns what it still waits for if the time runs out.",
            "inputSchema": object(json!({
                "instance": instance,
                "timeout_seconds": { "type": "number", "description": "Default 60." }
            }), &[]),
        },
        {
            "name": "studio_capture",
            "description": "Shows the canvas as drawn, one pane or all of them, as an image. An HDR canvas's values above SDR white clip unless `divide` (such as the picture's peak) scales them down first. Waits until idle first unless `wait` is false.",
            "inputSchema": object(json!({
                "instance": instance,
                "pane": { "type": "integer", "description": "The pane, from 0, as studio_state lists them. Leave out for the whole canvas." },
                "divide": { "type": "number", "description": "Divide the displayed values by this before showing them (default 1)." },
                "max_width": { "type": "integer", "description": "Widest image to return, in pixels (default 1200)." },
                "window": { "type": "string", "description": "\"second\" for the second window's canvas, while it is open. Leave out for the main window's." },
                "wait": { "type": "boolean" }
            }), &[]),
        },
        {
            "name": "studio_sample",
            "description": "Renders a region of the final picture on the CPU at full resolution, as an export does, and returns each channel's values (min, median, 99th percentile, max, the share above SDR white and at the picture's peak) and an image of it. Use it to check detail above SDR white, such as an HDR core. With `pane`, the region is of what that canvas pane shows instead of the final picture: with a mask's row selected, pane 0 is the mask in gray.",
            "inputSchema": object(json!({
                "instance": instance,
                "x": { "type": "integer" }, "y": { "type": "integer" },
                "width": { "type": "integer", "description": "Default 256, at most 2048." },
                "height": { "type": "integer", "description": "Default 256, at most 2048." },
                "pane": { "type": "integer", "description": "A canvas pane, from 0. When not given, the final picture." },
                "divide": { "type": "number", "description": "Divide the values by this for the image (default 1; the picture's peak shows everything)." }
            }), &["x", "y"]),
        },
    ])
}

#[derive(Default)]
struct Server {
    /// The windows this server opened, last opened last.
    opened: Vec<u32>,
}

impl Server {
    fn call(&mut self, params: &Value) -> Value {
        let name = params["name"].as_str().unwrap_or_default();
        let arguments = &params["arguments"];
        match self.tool(name, arguments) {
            Ok(content) => json!({ "content": content }),
            Err(error) => json!({ "content": [text(&error)], "isError": true }),
        }
    }

    fn tool(&mut self, name: &str, arguments: &Value) -> Result<Vec<Value>, String> {
        match name {
            "studio_list" => Ok(vec![text(
                &serde_json::to_string_pretty(&list()).unwrap_or_default(),
            )]),
            "studio_open" => self.open(arguments).map(|info| vec![pretty(&info)]),
            "studio_close" => self.close(arguments),
            "studio_state" => {
                let mut state = request(self.instance(arguments)?, "state", json!({}))?;
                if arguments["settings"].as_bool() == Some(false) {
                    strip_settings(&mut state);
                }
                Ok(vec![pretty(&state)])
            }
            "studio_select" => forward(
                self.instance(arguments)?,
                "select",
                json!({ "row": arguments["row"] }),
            ),
            "studio_set_split" => forward(
                self.instance(arguments)?,
                "set_split",
                json!({ "split": arguments["split"] }),
            ),
            "studio_set_step" => forward(self.instance(arguments)?, "set_step", arguments.clone()),
            "studio_set_layer" => {
                forward(self.instance(arguments)?, "set_layer", arguments.clone())
            }
            "studio_undo" => forward(self.instance(arguments)?, "undo", json!({})),
            "studio_redo" => forward(self.instance(arguments)?, "redo", json!({})),
            "studio_snapshots" => forward(self.instance(arguments)?, "snapshots", json!({})),
            "studio_take_snapshot" => forward(
                self.instance(arguments)?,
                "take_snapshot",
                json!({ "name": arguments["name"] }),
            ),
            "studio_restore_snapshot" => forward(
                self.instance(arguments)?,
                "restore_snapshot",
                json!({ "snapshot": arguments["snapshot"] }),
            ),
            "studio_rename_snapshot" => forward(
                self.instance(arguments)?,
                "rename_snapshot",
                json!({ "snapshot": arguments["snapshot"], "name": arguments["name"] }),
            ),
            "studio_rename_input" => forward(
                self.instance(arguments)?,
                "rename_input",
                json!({ "input": arguments["input"], "name": arguments["name"] }),
            ),
            "studio_delete_snapshot" => forward(
                self.instance(arguments)?,
                "delete_snapshot",
                json!({ "snapshot": arguments["snapshot"] }),
            ),
            "studio_add_tool" => forward(
                self.instance(arguments)?,
                "add_tool",
                json!({
                    "band": arguments["band"],
                    "provider": arguments["provider"],
                    "parameters": arguments.get("parameters").cloned().unwrap_or(Value::Null),
                }),
            ),
            "studio_step_targets" => forward(
                self.instance(arguments)?,
                "step_targets",
                json!({ "step": arguments["step"], "input": arguments["input"] }),
            ),
            "studio_set_step_target" => forward(
                self.instance(arguments)?,
                "set_step_target",
                json!({
                    "step": arguments["step"],
                    "input": arguments["input"],
                    "target": arguments["target"],
                }),
            ),
            "studio_set_star_removal_runs" => forward(
                self.instance(arguments)?,
                "set_star_removal_runs",
                json!({ "step": arguments["step"], "runs": arguments["runs"] }),
            ),
            "studio_set_before_stretch" => forward(
                self.instance(arguments)?,
                "set_before_stretch",
                json!({ "layer": arguments["layer"], "before": arguments["before"] }),
            ),
            "studio_match_edge" => {
                let pid = self.instance(arguments)?;
                if arguments["stop"].as_bool().unwrap_or(false) {
                    forward(pid, "stop_match_edge", json!({}))
                } else {
                    forward(pid, "match_edge", json!({ "layer": arguments["layer"] }))
                }
            }
            "studio_set_stretch_place" => forward(
                self.instance(arguments)?,
                "set_stretch_place",
                json!({ "layer": arguments["layer"], "after": arguments["after"] }),
            ),
            "studio_link_stretches" => forward(
                self.instance(arguments)?,
                "link_stretches",
                json!({ "inputs": arguments["inputs"] }),
            ),
            "studio_unlink_stretch" => forward(
                self.instance(arguments)?,
                "unlink_stretch",
                json!({ "input": arguments["input"] }),
            ),
            "studio_move_step" => forward(
                self.instance(arguments)?,
                "move_step",
                json!({
                    "step": arguments["step"],
                    "channel": arguments["channel"],
                    "later": arguments["later"],
                }),
            ),
            "studio_heal" => forward(
                self.instance(arguments)?,
                "heal",
                json!({
                    "points": arguments["points"],
                    "radius": arguments["radius"],
                    "hardness": arguments["hardness"],
                    "offset": arguments["offset"],
                    "matched": arguments["matched"],
                }),
            ),
            "studio_paint" => forward(
                self.instance(arguments)?,
                "paint",
                json!({
                    "points": arguments["points"],
                    "radius": arguments["radius"],
                    "hardness": arguments["hardness"],
                    "opacity": arguments["opacity"],
                    "erase": arguments["erase"],
                }),
            ),
            "studio_set_heal" => forward(
                self.instance(arguments)?,
                "set_heal",
                json!({
                    "step": arguments["step"],
                    "offset": arguments["offset"],
                    "matched": arguments["matched"],
                }),
            ),
            "studio_add_step" => forward(
                self.instance(arguments)?,
                "add_step",
                json!({
                    "stage": arguments["stage"],
                    "operation": arguments["operation"],
                    "band": arguments["band"],
                    "layer": arguments["layer"],
                    "settings": arguments.get("settings").cloned().unwrap_or(Value::Null),
                    "mask": arguments.get("mask").cloned().unwrap_or(Value::Null),
                    "combined": arguments.get("combined").cloned().unwrap_or(Value::Null),
                }),
            ),
            "studio_remove_step" => forward(
                self.instance(arguments)?,
                "remove_step",
                json!({ "step": arguments["step"] }),
            ),
            "studio_set_headroom" => forward(
                self.instance(arguments)?,
                "set_headroom",
                json!({ "stops": arguments["stops"], "knee": arguments["knee"] }),
            ),
            "studio_color_space" => forward(
                self.instance(arguments)?,
                "color_space",
                json!({
                    "space": arguments["space"],
                    "intent": arguments["intent"],
                    "screen_intent": arguments["screen_intent"],
                    "proof": arguments["proof"],
                }),
            ),
            "studio_export" => forward(self.instance(arguments)?, "export", arguments.clone()),
            "studio_add_file_layer" => forward(
                self.instance(arguments)?,
                "add_file_layer",
                json!({ "path": arguments["path"], "name": arguments["name"] }),
            ),
            "studio_set_background_reference" => forward(
                self.instance(arguments)?,
                "set_background_reference",
                json!({ "step": arguments["step"], "path": arguments["path"] }),
            ),
            "studio_open_in_editor" => forward(
                self.instance(arguments)?,
                "open_in_editor",
                json!({
                    "row": arguments["row"],
                    "layer": arguments["layer"],
                    "launch": arguments["launch"],
                }),
            ),
            "studio_editor_settings" => {
                let mut params = json!({});
                if let Some(format) = arguments.get("format") {
                    params["format"] = format.clone();
                }
                // `app` null chooses the default app; left out, it is kept.
                if let Some(app) = arguments.get("app") {
                    params["app"] = app.clone();
                }
                forward(self.instance(arguments)?, "editor_settings", params)
            }
            "studio_model_engines" => {
                let mut params = json!({});
                if let Some(both) = arguments.get("both") {
                    params["both"] = both.clone();
                }
                forward(self.instance(arguments)?, "model_engines", params)
            }
            "studio_export_workspace" => forward(
                self.instance(arguments)?,
                "export_workspace",
                json!({ "path": arguments["path"] }),
            ),
            "studio_import_workspace" => forward(
                self.instance(arguments)?,
                "import_workspace",
                json!({ "path": arguments["path"] }),
            ),
            "studio_servers" => forward(self.instance(arguments)?, "servers", json!({})),
            "studio_connect_server" => forward(
                self.instance(arguments)?,
                "connect_server",
                json!({ "address": arguments["address"] }),
            ),
            "studio_browse_server" => forward(
                self.instance(arguments)?,
                "browse_server",
                arguments.clone(),
            ),
            "studio_open_server_target" => {
                forward(self.instance(arguments)?, "open_server_target", json!({}))
            }
            "studio_save_picture_to_server" => forward(
                self.instance(arguments)?,
                "save_picture_to_server",
                json!({}),
            ),
            "studio_save_as_variant" => {
                forward(self.instance(arguments)?, "save_as_variant", json!({}))
            }
            "studio_set_second_window" => forward(
                self.instance(arguments)?,
                "set_second_window",
                json!({
                    "open": arguments["open"],
                    "shows": arguments["shows"],
                    "split": arguments["split"],
                }),
            ),
            "studio_resolve_conflict" => forward(
                self.instance(arguments)?,
                "resolve_conflict",
                json!({ "keep": arguments["keep"] }),
            ),
            "studio_sign_out_server" => forward(
                self.instance(arguments)?,
                "sign_out_server",
                json!({ "address": arguments["address"] }),
            ),
            "studio_show_clipping" => forward(
                self.instance(arguments)?,
                "show_clipping",
                json!({ "on": arguments["on"].as_bool().unwrap_or(true) }),
            ),
            "studio_signal_map" => {
                forward(self.instance(arguments)?, "signal_map", arguments.clone())
            }
            "studio_set_view" => forward(self.instance(arguments)?, "set_view", arguments.clone()),
            "studio_start" => forward(
                self.instance(arguments)?,
                "start",
                json!({ "show": arguments["show"], "open": arguments["open"] }),
            ),
            "studio_scan_frames" => forward(
                self.instance(arguments)?,
                "scan_frames",
                json!({
                    "inputs": arguments["inputs"],
                    "target": arguments["target"],
                    "panels": arguments["panels"],
                    "leave_out": arguments["leave_out"],
                    "calibration": arguments["calibration"],
                    "stacking": arguments["stacking"],
                }),
            ),
            "studio_stack_frames" => {
                let mut params = arguments.clone();
                if let Some(params) = params.as_object_mut() {
                    params.remove("instance");
                }
                forward(self.instance(arguments)?, "stack_frames", params)
            }
            "studio_picture_files" => {
                let mut params = arguments.clone();
                if let Some(params) = params.as_object_mut() {
                    params.remove("instance");
                }
                forward(self.instance(arguments)?, "picture_files", params)
            }
            "studio_stacking" => {
                let instance = self.instance(arguments)?;
                let changes = json!({
                    "add": arguments["add_inputs"],
                    "remove": arguments["remove_inputs"],
                    "check": arguments["check"],
                    "stacking": arguments["stacking"],
                });
                let wants = |name: &str| arguments[name].as_bool() == Some(true);
                if wants("update") || wants("fresh") {
                    // The folders and choices are changed first, then
                    // stacked.
                    if ["add_inputs", "remove_inputs", "stacking"]
                        .into_iter()
                        .any(|name| !arguments[name].is_null())
                    {
                        forward(instance, "stacking", changes)?;
                    }
                    forward(
                        instance,
                        "update_stacks",
                        json!({ "fresh": wants("fresh") }),
                    )
                } else {
                    forward(instance, "stacking", changes)
                }
            }
            "studio_server_stacks" => forward(
                self.instance(arguments)?,
                "server_stacks",
                json!({
                    "check": arguments["check"],
                    "update": arguments["update"],
                    "wbpp": arguments["wbpp"],
                }),
            ),
            "studio_loupe" => forward(self.instance(arguments)?, "loupe", arguments.clone()),
            "studio_highlights" => forward(self.instance(arguments)?, "highlights", json!({})),
            "studio_highlight" => {
                forward(self.instance(arguments)?, "highlight", arguments.clone())
            }
            "studio_clear_highlights" => forward(
                self.instance(arguments)?,
                "clear_highlights",
                json!({ "number": arguments["number"] }),
            ),
            "studio_resize" => forward(
                self.instance(arguments)?,
                "resize",
                json!({ "width": arguments["width"], "height": arguments["height"] }),
            ),
            "studio_hover" => forward(
                self.instance(arguments)?,
                "hover",
                json!({ "x": arguments["x"], "y": arguments["y"] }),
            ),
            "studio_crop" => {
                let mut params = arguments.clone();
                if let Some(params) = params.as_object_mut() {
                    params.remove("instance");
                }
                forward(self.instance(arguments)?, "crop", params)
            }
            "studio_brush" => {
                let mut params = arguments.clone();
                if let Some(params) = params.as_object_mut() {
                    params.remove("instance");
                }
                forward(self.instance(arguments)?, "brush", params)
            }
            "studio_move_layer" => {
                forward(self.instance(arguments)?, "move_layer", arguments.clone())
            }
            "studio_use_recipe" => forward(
                self.instance(arguments)?,
                "use_recipe",
                json!({ "name": arguments["name"], "preview": arguments["preview"], "ask": arguments["ask"] }),
            ),
            "studio_add_part" => forward(
                self.instance(arguments)?,
                "add_part",
                json!({ "kind": arguments["kind"] }),
            ),
            "studio_set_tool" => forward(self.instance(arguments)?, "set_tool", arguments.clone()),
            "studio_settings" => forward(
                self.instance(arguments)?,
                "settings",
                json!({ "show": arguments["show"] }),
            ),
            "studio_install" => forward(
                self.instance(arguments)?,
                "install",
                json!({
                    "key": arguments["key"],
                    "source": arguments["source"],
                    "set": arguments["set"],
                    "address": arguments["address"],
                }),
            ),
            "studio_gaia_dr4" => forward(
                self.instance(arguments)?,
                "gaia_dr4",
                json!({ "action": arguments["action"] }),
            ),
            "studio_depth_planes" => {
                let pid = self.instance(arguments)?;
                Ok(vec![pretty(&depth_planes(
                    pid,
                    arguments["again"].clone(),
                )?)])
            }
            "studio_add_depth_mask" => {
                let pid = self.instance(arguments)?;
                // The mask is of planes the picture keeps: find them first.
                depth_planes(pid, Value::Null)?;
                forward(
                    pid,
                    "add_depth_mask",
                    json!({
                        "planes": arguments["planes"],
                        "side": arguments["side"],
                        "layer": arguments["layer"],
                        "inverted": arguments["inverted"],
                    }),
                )
            }
            "studio_video" => {
                let pid = self.instance(arguments)?;
                let ask = json!({
                    "kind": arguments["kind"],
                    "open": arguments["open"],
                    "stop": arguments["stop"],
                    "seconds": arguments["seconds"],
                });
                let answer = request(pid, "video", ask)?;
                // An open mode prepares its scene and draws the frame
                // asked for on threads.
                let answer = if answer["open"].as_bool() == Some(true) {
                    wait_idle(pid, Duration::from_secs(900))?;
                    request(pid, "video", json!({}))?
                } else {
                    answer
                };
                Ok(vec![pretty(&answer)])
            }
            "studio_set_video" => {
                let pid = self.instance(arguments)?;
                let mut changes = arguments.clone();
                if let Some(changes) = changes.as_object_mut() {
                    changes.remove("instance");
                }
                request(pid, "set_video", changes)?;
                wait_idle(pid, Duration::from_secs(900))?;
                forward(pid, "video", json!({}))
            }
            "studio_video_interest" => {
                let pid = self.instance(arguments)?;
                video_ready(pid, &arguments["kind"])?;
                forward(
                    pid,
                    "video_interest",
                    json!({
                        "zoom": arguments["zoom"],
                        "count": arguments["count"],
                        "key": arguments["key"],
                    }),
                )
            }
            "studio_plan_video_tour" => {
                let pid = self.instance(arguments)?;
                video_ready(pid, &json!("fly_through"))?;
                request(
                    pid,
                    "plan_video_tour",
                    json!({
                        "objects": arguments["objects"],
                        "places": arguments["places"],
                        "hold": arguments["hold"],
                        "motion": arguments["motion"],
                    }),
                )?;
                wait_idle(pid, Duration::from_secs(900))?;
                forward(pid, "video", json!({}))
            }
            "studio_video_frame" => {
                let pid = self.instance(arguments)?;
                video_ready(pid, &arguments["kind"])?;
                with_image(request(
                    pid,
                    "video_frame",
                    json!({
                        "seconds": arguments["seconds"],
                        "stop": arguments["stop"],
                        "before": arguments["before"],
                        "side": arguments["side"],
                        "path": arguments["path"],
                    }),
                )?)
            }
            "studio_export_video" => {
                let pid = self.instance(arguments)?;
                video_ready(pid, &arguments["kind"])?;
                request(
                    pid,
                    "export_video",
                    json!({
                        "path": arguments["path"],
                        "frames_folder": arguments["frames_folder"],
                        "format": arguments["format"],
                        "encoder": arguments["encoder"],
                        "hevc": arguments["hevc"],
                    }),
                )?;
                // A long video at 4K takes a while to write.
                wait_idle(pid, Duration::from_secs(4 * 3600))?;
                let answer = request(pid, "video", json!({}))?;
                Ok(vec![pretty(&answer["export"])])
            }
            "studio_stop_install" => forward(
                self.instance(arguments)?,
                "stop_install",
                json!({ "key": arguments["key"] }),
            ),
            "studio_stop_run" => forward(self.instance(arguments)?, "stop_run", json!({})),
            "studio_tools" => forward(self.instance(arguments)?, "tools", json!({})),
            "studio_run_tools" => forward(self.instance(arguments)?, "run_tools", json!({})),
            "studio_wait_idle" => {
                let pid = self.instance(arguments)?;
                let timeout = arguments["timeout_seconds"].as_f64().unwrap_or(60.0);
                let waited = wait_idle(pid, Duration::from_secs_f64(timeout))?;
                Ok(vec![pretty(&waited)])
            }
            "studio_capture" => {
                let pid = self.instance(arguments)?;
                if arguments["wait"].as_bool() != Some(false) {
                    wait_idle(pid, Duration::from_secs(60))?;
                }
                let mut params = json!({
                    "divide": arguments["divide"].as_f64().unwrap_or(1.0),
                    "max_width": arguments["max_width"].as_u64().unwrap_or(1200),
                });
                if let Some(pane) = arguments["pane"].as_u64() {
                    params["pane"] = json!(pane);
                }
                if let Some(window) = arguments["window"].as_str() {
                    params["window"] = json!(window);
                }
                let answer = request(pid, "capture", params)?;
                with_image(answer)
            }
            "studio_sample" => {
                let pid = self.instance(arguments)?;
                let answer = request(pid, "sample", arguments.clone())?;
                with_image(answer)
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    /// The window a call is for: the one it names, the one this server
    /// opened last, or the only one running.
    fn instance(&self, arguments: &Value) -> Result<u32, String> {
        if let Some(pid) = arguments["instance"].as_u64() {
            return Ok(pid as u32);
        }
        let running: Vec<u32> = list()
            .iter()
            .filter_map(|window| window["pid"].as_u64().map(|pid| pid as u32))
            .collect();
        if let Some(pid) = self.opened.iter().rev().find(|pid| running.contains(pid)) {
            return Ok(*pid);
        }
        match running.as_slice() {
            [only] => Ok(*only),
            [] => Err("no PSF Studio window is running; open one with studio_open".to_string()),
            more => Err(format!(
                "{} Studio windows are running ({more:?}); name one with `instance`",
                more.len()
            )),
        }
    }

    fn open(&mut self, arguments: &Value) -> Result<Value, String> {
        let store = PathBuf::from(arguments["store"].as_str().ok_or("`store` is needed")?);
        if !store.is_file() {
            return Err(format!("no store at {}", store.display()));
        }
        let output = open_output(arguments)?;
        let document = arguments["document"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| store.with_extension("json"));
        let document = if arguments["copy"].as_bool() != Some(false) && document.is_file() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            let copy = document.with_extension(format!("mcp-{stamp}.json"));
            std::fs::copy(&document, &copy)
                .map_err(|error| format!("could not copy {}: {error}", document.display()))?;
            copy
        } else {
            document
        };
        let program = studio_program()?;
        let log = open_log(&control_dir(), &document)?;
        let mut command = Command::new(&program);
        command
            .arg("--open")
            .arg(&store)
            .arg("--document")
            .arg(&document)
            .arg("--output")
            .arg(output)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|error| error.to_string())?)
            .stderr(log);
        let child = command
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", program.display()))?;
        let pid = child.id();
        self.opened.push(pid);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            if let Ok(info) = request(pid, "info", json!({})) {
                return Ok(info);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(format!("Studio (pid {pid}) did not answer within a minute"))
    }

    fn close(&mut self, arguments: &Value) -> Result<Vec<Value>, String> {
        let pid = self.instance(arguments)?;
        if !self.opened.contains(&pid) {
            return Err(format!(
                "Studio {pid} was not opened by this server; it may be a window a person is working in, so it is left open"
            ));
        }
        // Asks the window to close, as a click on its close button does.
        #[cfg(unix)]
        let mut close = Command::new("kill");
        #[cfg(windows)]
        let mut close = Command::new("taskkill");
        #[cfg(windows)]
        close.arg("/PID");
        close
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .status()
            .map_err(|error| error.to_string())?;
        self.opened.retain(|opened| *opened != pid);
        let _ = std::fs::remove_file(socket_path(pid));
        Ok(vec![text(&format!("closed Studio {pid}"))])
    }
}

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn pretty(value: &Value) -> Value {
    text(&serde_json::to_string_pretty(value).unwrap_or_default())
}

/// A call's answer as text, and the PNG it names as an image.
fn with_image(answer: Value) -> Result<Vec<Value>, String> {
    let path = answer["png"].as_str().map(PathBuf::from);
    let mut content = vec![pretty(&answer)];
    if let Some(path) = path {
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        content.push(json!({ "type": "image", "data": base64(&bytes), "mimeType": "image/png" }));
    }
    Ok(content)
}

/// Sends a request and gives its answer as the call's text.
/// The picture's depth planes. Studio finds them on a thread when the
/// picture has none or `again` is true, so this waits for the search.
fn depth_planes(pid: u32, again: Value) -> Result<Value, String> {
    let answer = request(pid, "depth_planes", json!({ "again": again }))?;
    if answer["searching"].as_bool() != Some(true) {
        return Ok(answer);
    }
    wait_idle(pid, Duration::from_secs(300))?;
    request(pid, "depth_planes", json!({ "start": false }))
}

/// Opens the video mode on the video of `kind`, or on the one it showed
/// last when `kind` is null, and waits until its scene is prepared.
/// Answers with the video, or with why the picture cannot be made into
/// one.
fn video_ready(pid: u32, kind: &Value) -> Result<Value, String> {
    request(pid, "video", json!({ "open": true, "kind": kind }))?;
    wait_idle(pid, Duration::from_secs(900))?;
    let video = request(pid, "video", json!({}))?;
    match video["scene"]["state"].as_str() {
        Some("ready") => Ok(video),
        Some("refused") => Err(video["scene"]["why"]
            .as_str()
            .unwrap_or("the video could not be prepared")
            .to_string()),
        _ => Err("the video's scene is not ready".to_string()),
    }
}

fn forward(pid: u32, method: &str, params: Value) -> Result<Vec<Value>, String> {
    request(pid, method, params).map(|answer| vec![pretty(&answer)])
}

fn open_output(arguments: &Value) -> Result<&str, String> {
    let output = arguments["output"].as_str().unwrap_or(DEFAULT_OUTPUT);
    if SRGB_ONLY && !matches!(output, "" | "srgb8") {
        return Err(
            "The canvas uses sRGB on Windows and Linux. Set output to srgb8 or leave it out."
                .into(),
        );
    }
    Ok(output)
}

/// Studio may never have run, so create the control directory before opening
/// the log for the child. Its Windows permissions come from the parent folder.
fn open_log(dir: &Path, document: &Path) -> Result<File, String> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|error| {
        format!(
            "could not create control directory {}: {error}",
            dir.display()
        )
    })?;
    let stem = document.file_stem().unwrap_or_default().to_string_lossy();
    let log = dir.join(format!("studio-{stem}.log"));
    File::create(&log).map_err(|error| format!("could not create log {}: {error}", log.display()))
}

/// Where the Studio windows' sockets are.
fn control_dir() -> PathBuf {
    std::env::var_os("PSF_STUDIO_CONTROL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("psf-studio"))
}

fn socket_path(pid: u32) -> PathBuf {
    control_dir().join(format!("{pid}.sock"))
}

/// One request to a Studio window, and its answer.
fn request(pid: u32, method: &str, params: Value) -> Result<Value, String> {
    let path = socket_path(pid);
    let mut stream = UnixStream::connect(&path)
        .map_err(|error| format!("could not reach Studio {pid}: {error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(300)))
        .map_err(|error| error.to_string())?;
    writeln!(
        stream,
        "{}",
        json!({ "id": 1, "method": method, "params": params })
    )
    .map_err(|error| error.to_string())?;
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .map_err(|error| format!("Studio {pid} did not answer: {error}"))?;
    let answer: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
    match answer.get("error") {
        Some(error) => Err(error
            .as_str()
            .unwrap_or("Studio refused the request")
            .to_string()),
        None => Ok(answer["result"].clone()),
    }
}

/// The windows that answer. A socket nothing listens on any more, from a
/// window that closed, is removed.
fn list() -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(control_dir()) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(pid) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".sock"))
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        match request(pid, "info", json!({})) {
            Ok(info) => windows.push(info),
            Err(_) if UnixStream::connect(&path).is_err() => {
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    windows
}

/// Polls a window until it reports nothing busy twice in a row.
fn wait_idle(pid: u32, timeout: Duration) -> Result<Value, String> {
    let started = Instant::now();
    let mut quiet = 0;
    loop {
        let busy = request(pid, "busy", json!({}))?;
        let idle = busy["busy"].as_array().is_some_and(Vec::is_empty);
        quiet = if idle { quiet + 1 } else { 0 };
        if quiet >= 2 {
            return Ok(json!({ "idle": true, "seconds": started.elapsed().as_secs_f32() }));
        }
        if started.elapsed() > timeout {
            return Ok(
                json!({ "idle": false, "still": busy["busy"], "seconds": started.elapsed().as_secs_f32() }),
            );
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Removes every step's settings from a state, for a shorter answer.
fn strip_settings(state: &mut Value) {
    if let Some(inputs) = state["inputs"].as_array_mut() {
        for input in inputs {
            if let Some(steps) = input["steps"].as_array_mut() {
                for step in steps {
                    step.as_object_mut().map(|step| step.remove("settings"));
                }
            }
        }
    }
}

/// The Studio program: `PSF_STUDIO_BIN`, or `psf-studio` beside this one.
fn studio_program() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("PSF_STUDIO_BIN") {
        return Ok(PathBuf::from(path));
    }
    let beside = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name(format!("psf-studio{}", std::env::consts::EXE_SUFFIX));
    if beside.is_file() {
        Ok(beside)
    } else {
        Err("no psf-studio beside psf-studio-mcp; build it or set PSF_STUDIO_BIN".to_string())
    }
}

/// Standard base64, with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(ALPHABET[(value >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn every_tool_has_a_name_a_description_and_an_object_schema() {
        let tools = tools();
        for tool in tools.as_array().unwrap() {
            assert!(tool["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("studio_")));
            assert!(tool["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty()));
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn open_log_creates_the_control_directory_on_first_launch() {
        let temp = tempfile::tempdir().unwrap();
        let control = temp.path().join("local/psf-studio");
        assert!(!control.exists());

        let mut log = open_log(&control, Path::new("M44 copy.json")).unwrap();
        writeln!(log, "Studio started").unwrap();
        drop(log);
        assert_eq!(
            std::fs::read_to_string(control.join("studio-M44 copy.log")).unwrap(),
            "Studio started\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(control.metadata().unwrap().permissions().mode() & 0o077, 0);
        }

        assert!(open_log(&control, Path::new("M45 copy.json")).is_ok());
    }

    #[test]
    fn studio_open_uses_the_platform_output_default_and_honors_srgb() {
        let expected = if SRGB_ONLY { "srgb8" } else { "p3-extended" };
        assert_eq!(open_output(&json!({})).unwrap(), expected);
        assert_eq!(open_output(&json!({"output": "srgb8"})).unwrap(), "srgb8");
        let tools = tools();
        let open = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "studio_open")
            .unwrap();
        assert_eq!(
            open["inputSchema"]["properties"]["output"]["default"],
            expected
        );
    }

    #[test]
    fn studio_open_refuses_extended_output_where_the_canvas_is_srgb() {
        for mode in ["p3-8", "p3-float", "p3-extended"] {
            let arguments = json!({"output": mode});
            if SRGB_ONLY {
                assert!(open_output(&arguments).is_err());
            } else {
                assert_eq!(open_output(&arguments).unwrap(), mode);
            }
        }
    }

    #[test]
    fn settings_can_be_left_out_of_a_state() {
        let mut state = json!({
            "inputs": [{ "steps": [{ "name": "Stretch", "settings": { "model": {} } }] }],
        });
        strip_settings(&mut state);
        assert!(state["inputs"][0]["steps"][0].get("settings").is_none());
        assert_eq!(state["inputs"][0]["steps"][0]["name"], "Stretch");
    }
}
