# PSF Studio: design record

PSF Studio is the native editor for the pictures PSF Guard stacks. A person
combines channel stacks as layers, with masks, stretches and processing
tools, and every edit is kept as settings. This record keeps the decisions
and contracts the code follows, and one list of what is open. How to use
PSF Studio is in the [PSF Studio guide](../../studio/README.md).

The record was trimmed on 2026-12-15. Until then it also held each proposal
as first written, the measurements behind it and the order the parts were
built in. That text is in the file's history:
`git log --follow docs/design/psf-studio.md`.

## Goal

Turn the stack preview and its processing into a full interactive editor:

- pre-processing before the stack;
- layers that combine any set of bands, with masks and adjustments;
- painted masks and manual tweaks;
- a saved history of edits;
- every edit non-destructive, with results cached to files because memory is
  limited.

Performance and responsiveness are the main reason PSF Studio exists. A
design choice that makes a slider or a brush lag is the wrong choice.

## Decisions

These came from the project owner. Raise a conflict with one; do not work
around it.

| Subject | Decision |
|---|---|
| Purpose | Responsiveness first. See [Responsiveness targets](#responsiveness-targets). |
| Shell | PSF Studio is a native GPUI application. The web UI gets no layered editor. |
| Web UI | Keeps automatic previews, the processing forms and saved setups, on the shared engine. |
| Automatic previews | Move to the new engine, with good defaults. One pipeline, not two. |
| Catalogs | Studio is the next step of the stack and preview flow, but works without a PSF Guard catalog. It can save back to PSF Guard, and the same engine renders the result there. |
| Own masters | A person can bring their own masters into a document. |
| Bands | More than SHO and RGB: NII, He II and others, all handled the same way as layers. |
| Masks | Interactive manual masking, painted masks and manual tweaks, with undo, redo and saved history. |
| Step view | A view that moves forward and backward through the applied transforms, separate from history, to inspect what each step does. |
| Steps | A person can add a step where it matters. |
| Reuse | A layer from an earlier pass can be duplicated into the final assembly. |
| Remote use | Important, but only to serve images: sign in, fetch, work. It need not run in a browser. |
| Large mosaics | Must work. Loading a whole image at once is not always possible. |
| MCP | The editor must be drivable by an MCP client. |
| Launch | PSF Guard starts Studio. Studio is bundled with the PSF Guard desktop installer. |
| Documents | Several documents per project, one per processing attempt. |
| Export | Layered PSD/PSB export is wanted ("maybe"). |
| Color | The canvas is color managed on the display it is shown on, using that display's profile. |
| HDR | HDR is for high-brightness displays and is delivered as AVIF, most likely with Display P3 primaries. A document made for HDR is edited while shown in HDR, and has a fallback for displays that are not HDR. |

Directions given after the first decisions, which govern everything in this
record:

- **Seiza has the core operations, and Studio uses them.** Reading FITS and
  XISF, stretching, background, deconvolution, color calibration,
  composition and star handling are Seiza's. Studio does not copy or
  rewrite them.
- **Where a Seiza API does not fit, the API is fixed in Seiza,** on a
  branch, in the crate that owns the operation, by making it more flexible.
  Studio does not work around it with its own version.
- **A new document is PSF Guard's processing flow.** It starts as the steps
  PSF Guard's previews already apply, with the same results. What Studio
  adds is that every step is interactive, and that the final composition is
  far more adjustable.

- **Studio does all the color processing. It starts from PSF Guard's
  channel stacks.** PSF Guard stacks each channel; Studio fetches the
  stacks and does everything after. A first version sent the document's
  settings to the server as a color preview request and downloaded the
  result. That was dropped: it left Studio showing a finished picture with
  nothing to adjust.
- **The steps are one piece of code that PSF Guard's color previews also
  call.** A step holds the order of the Seiza calls and the rules around
  them, and knows nothing of jobs, caches or progress bars. The caller
  passes a function that hears what the step is doing and may stop it.
  For now only Studio gives interactive feedback; PSF Guard runs the same
  steps inside its jobs.

- **The existing PSF Guard flow does not change.** A routine is
  generalized so Studio can call it interactively; what PSF Guard's color
  previews do with it stays the same: the same results, progress lines and
  cache keys. Each move is checked with the existing tests and against a
  job PSF Guard recorded before the move.
- **Later, PSF Guard renders a Studio document with the same engine,**
  with no interface: the document's steps run headless in a job, so what a
  person adjusted in Studio can be reprocessed when the stacks change.
- **Larger additions start in this repository.** A piece moves to Seiza
  once its shape has settled against real steps. A change a Seiza step
  needs is a small pull request to the crate that owns the step.

Decided on 2026-12-09:

- **A star removal runs before or after its input's stretch.** The person
  chooses. Neither is the only correct order.
- **The Star stretch stays.** It is one way to stretch the stars
  differently from the rest of the picture. Other ways
  to stretch stars are added beside it and replace none of the ones a
  stars input has now.
- **A new step may start from values Studio measures on the picture,**
  where a rule of processing practice gives the value.
- **Studio does not blink or grade single frames.** PSF Guard does that.
- **A mosaic stays one canvas per filter.** See
  [Decided not to do](#decided-not-to-do).

## Where the code lives

| Part | Contents |
|---|---|
| `seiza-compose`, in Seiza | The description of a picture, its CPU render and its GPU render. Studio has no renderer of its own. |
| `crates/shared/psf-studio-core` | What PSF Guard and PSF Studio share: the document model, image steps, frame reading, tile stores, preparing a store, the processing tools and the downloads. |
| `crates/shared/psf-studio-scene` | A document and its tile store as a Seiza picture. It depends on no window toolkit. |
| `crates/shared/psf-stacking` | Calibration and stacking, for PSF Guard's builds and Studio's stacking workspaces. |
| `studio/app` | The GPUI application, program `psf-studio`. |
| `studio/render` | The canvas: tiles, panes and the present pass. |
| `studio/color` | ICC profiles, built with Little CMS. |
| `studio/mcp` | `psf-studio-mcp`, the Model Context Protocol server. |

`studio/` is a workspace of its own. PSF Studio contains no `psf-guard`
program and needs none.

Seiza draws the picture. `seiza-compose` holds
the description of a picture (`Picture`: layers reading inputs through
transfers, masks, heals and Finish steps), its tiled CPU render, and its
GPU render with the shaders. PSF Studio keeps its own view of a document
(`crates/shared/psf-studio-scene/src/canvas.rs`): layers that name a band and a stretch the
document resolves later. Once each band's stretch is known, Studio turns
that view into a Seiza `Picture`, with each stretch as a Seiza transfer.
The canvas (`studio/render`) chooses and uploads tiles, draws each pane
with Seiza's `GpuCompositor`, and applies the display transform as it
presents. An export and the parity report render the same `Picture` with
Seiza's CPU render. Studio has no shaders or CPU render of its own.

**One piece of code builds the picture.** `crates/shared/psf-studio-scene` holds
what turns a document and its tile store into a Seiza `Picture`. PSF
Studio's workspace and PSF Guard's workspace both build the crate, so PSF
Guard's server can render a Studio picture with the code PSF Studio's
export uses. It has:

- the scene a view of a document becomes (`scene`): layers, masks, heals,
  steps, and what is left out by name;
- the Seiza picture a scene becomes (`canvas`);
- a store's bands and their stretches, and the store as the source Seiza's
  CPU render reads (`store_tiles`);
- the planes worked out from the whole image (`derived`);
- each step's settings as Seiza's types (`output_stretch`, `tone_step`,
  `tone_curve_step`, `color_steps`, `multiscale_step`);
- a document rendered from its store on the calling thread, with every
  stretch resolved from the whole image (`render`): what PSF Studio's
  export and PSF Guard's server call;
- the image a late tool takes and the result it leaves (`late_tools`);
- a layer's image file as planes (`file_layers`);
- an export's region, file name, written file and preview (`export`);
- the samples the stretches are resolved from, worked out on the CPU
  (`sampling`);
- the tile pyramid and the source of tiles (`tiles`).

The crate depends on no window toolkit: not GPUI, not a windowing crate,
not `studio/render` and not `studio/color`. Seiza's GPU compositor needs no
window, so the crate's `gpu` feature may turn it on; PSF Studio does, and
PSF Guard builds the crate without it. `scripts/check-studio-scene-deps.sh`
checks the rule.

PSF Studio's app keeps what needs a window or a person: the GPUI panes,
the canvas and its samples read back from the GPU, the threads that build
scenes and work out planes while a person edits, and the ICC profiles a
TIFF and a PNG embed, which `studio/color` builds with Little CMS. The
export's pixels come from `render_document`, and so does the image a late
tool takes.

Both programs also run these through the shared crates:

- `late_tools::run_step` renders the image one late tool takes, runs the
  tool on a tool host (`psf_studio_core::tools::host::ToolHost`: this
  computer's tools in PSF Studio, the server's workers in PSF Guard) and
  keeps the result beside the store. PSF Studio's Run tools calls it for
  each step of `late_tools::to_run`. The app's own `run_step` is gone.
- `export::write_file` writes a rendered picture in each export format,
  one channel for a gray picture where the format has one. The caller
  passes a function that builds a space's ICC profile, or none.
  `export::save_hdr_avif` writes the HDR AVIF, behind the crate's `avif`
  feature, which both programs turn on.
- `prepare::planned_key` in `psf-studio-core` gives the parts of a store's
  key that are known before color calibration runs. It is built from the
  helpers `prepare_store` builds the key with, so the two cannot differ.

How PSF Studio ships and updates is in
[App and server updates](../UPDATES.md). On macOS it is inside the PSF
Guard desktop app, at `PSF Guard.app/Contents/Helpers/PSF Studio.app`, and
updates with it. PSF Studio installed on its own shows that a release is
out and does not install it.

## The document

A document is versioned JSON (`crates/shared/psf-studio-core/src/studio/document.rs`).
It has six stages in a fixed order, and each stage holds an ordered list of
steps:

| Stage | Works on | Typical steps | Panes |
|---|---|---|---|
| Sources | linear | choose stacks or masters, name bands, register, crop | source list with band records; coverage and registration check |
| Linear | linear | background, deconvolution, noise reduction, star separation, color calibration | step list; canvas with a temporary display stretch; full-resolution crop preview; measurements |
| Stretch | linear to display | one stretch per band or layer | histogram with the transfer curve; before and after |
| Combine | display | layers, each with its own color, mask, adjustments and blend; palettes; star recombination | layer list; the selected layer's adjustments and mask; band color assignment |
| Finish | display | adjustments to the combined image as a whole: curves, saturation, local contrast, retouching | adjustment list; mask list; before and after |
| Export | display | color space, standard and HDR renditions, file format | rendition previews side by side; file settings |

A mono document has one chain per band through Sources, Linear and Stretch,
and the bands meet in Combine. An OSC document was planned with one RGB
chain through those stages, which may split into bands by dual-band
extraction in Linear. It is built otherwise: a color stack is split into
channel stacks before the document is made, as red, green and blue or as
the lines of a dual-band filter, so an OSC document has one chain per
channel like a mono one.
[One-shot-color processing](osc-processing.md) gives the reasons and the
modes.

A color camera's stack is split into channel stacks before the document is
made, as red, green and blue or as the lines of a dual-band filter, so its
document has one chain per channel like a mono one. See
[One-shot-color processing](osc-processing.md).

The stages say when a step runs. Where a step may go, and what it applies
to, follows [one rule](#one-rule-for-where-a-step-goes).

The document records layers, with their blend mode, opacity, color, mask and
steps. A layer's color is in the working space, Rec. 2020; document format
1 kept it in Display P3, and `Document::from_json` carries such a document's
colors over (`adopt_working_space_colors`). A red, green or blue input's
layer of its own pure primary takes Rec. 2020's, since calibration carries
those channels into Rec. 2020.

### A new document is a Color processing setup

A new document is made from a Color processing setup, the settings PSF
Guard's color previews already use (`StackColorProcessing`).
`studio::document_from_color_setup` turns the settings into steps, and
`studio::color_setup_from_document` turns the steps back into settings.

| Setting | Stage | Step |
|---|---|---|
| A channel of the color card | Sources | Channel stack, one per channel |
| `background_extraction` | Linear | Background extraction |
| `input_processing` | Linear | Inputs follow their channel cards |
| `input_deconvolutions` | Linear | Deconvolution, one per channel |
| `input_rc_astro` | Linear | One tool step per tool of each channel's chain: Sharpening, Noise reduction, Star removal |
| `emission` | Linear | Subtract continuum |
| `color_rc_astro` | Linear | One tool step per tool, with the band of the color group it runs on (`rgb`, or `lines` without red, green and blue) |
| `color_calibration` | Linear | Color calibration |
| `input_stretches` | Stretch | Stretch, one per channel per stretch, in order |
| `narrowband` | Stretch | Narrowband balance and stars |
| `output_stretches` | Finish | Output stretch, in order |
| A channel of the color card | Combine | One layer per channel |

The rules the mapping keeps:

- **A step stores PSF Guard's settings unchanged.** The step's settings are
  the JSON PSF Guard saved. The settings read back from the document are
  equal to the settings it was made from, so the existing pipeline gives the
  same image and uses the same cache entries. Tests check this for the
  built-in default setup, in JSON and through `StackColorProcessing`.
- **A step that is off is left out of the settings,** which is how PSF Guard
  records a tool that is off.
- **A step Studio adds stays out of PSF Guard's settings.** A heal stroke or
  a Finish curve has no place there.
- **A setting this build does not know is kept,** in a step in the Export
  stage, and written back. A document opened and saved by an older Studio
  does not drop a newer PSF Guard's settings.
- **A channel the setup did not save takes the stretch the saved channels
  share,** when they all share one. NII gets the default stretch this way.
  A channel the setup saved and the card lacks keeps its stretch.
- **The order of steps does not depend on the order of keys in the file.**
  Channels sort by name. A first version showed this: its `serde_json` keeps key
  order and PSF Guard's sorts keys, and the two gave different step orders.

`studio_flow` is the typed side: it takes a `ProcessingSetupRecord` or a
`StackColorProcessing` and refuses a View setup and settings the color
pipeline would refuse.

### Manual edits

Painting a mask and healing are steps like any other, and are allowed in
every stage from Linear to Finish. Each is stored as strokes in document
coordinates, never as pixels, so the edit is small, can be undone, and is
drawn again at any zoom.

- **A painted mask** limits the step it is attached to. Strokes add to it or
  subtract from it, in order. Since 2026-11-28 a stroke has an opacity
  (the mask brush's **Opacity**): an adding stroke raises the mask to that
  level and lowers it nowhere, and a subtracting stroke lowers it to 1
  less that level, each once along the stroke's whole length (Seiza's
  `SegmentBlend::Raise` and `Lower`). A stroke saved before, and a heal's
  stroke, has none and is drawn as it always was.
- **The heal brush** copies from a nearby source area into the stroke and
  matches the brightness around the two areas, so the patch does not show as
  a step in the background. The difference is measured once, when the
  stroke is made, and stored with the stroke: since 2026-11-28 as a surface
  along the stroke (see "Healing blemishes"), before that as one brightness.
  A crop and the whole image then heal alike.

### Adjustment layers

An adjustment layer is a layer with no pixels of its own
(`LayerSource::Adjustment { operation, settings }`): an operation, its
settings, a mask, an opacity and a blend. It changes what is under it. A
step on the whole picture is an adjustment layer on top of every layer, so
there is one way to adjust and not two. Adjustment layers are Studio's and
stay out of PSF Guard's settings.

**Tone curve** is modeled on Lightroom's Tone Curve. Seiza's
`seiza_compose::curve::ToneCurve` draws
it; the step's settings are the curve as Seiza serializes it (`shadows`,
`darks`, `lights`, `highlights`, `splits`, `points`, `channels`), read and
written by `crates/shared/psf-studio-scene/src/tone_curve_step.rs`.

- **Regions:** Shadows, Darks, Lights and Highlights, each from -1 to 1,
  bend the curve within one part of the range, and three splits set where
  the parts meet (0.25, 0.5 and 0.75 at first). The curve meets the
  diagonal at each split, so a region changes nothing outside its part.
- **Point curve:** up to 16 points joined by a monotone curve, with no
  overshoot between points.
- **Order:** the regions apply first and the point curve to their result,
  on the canvas and in exports. The splits are then brightnesses the layer
  receives, where the editor's histogram shows them.
- **Applies to:** the luminance, with each pixel's color kept, or red,
  green and blue alike.
- **Above SDR white** the curve continues along its slope at white, at
  least 1, so an HDR picture's highlights keep their order.

The editor (`studio/app/src/controls/curve_editor.rs`) is a 256-pixel square: the
curve over a faint histogram, a vertical line at each split, and the
control points. A press takes the point under it or adds one on the curve
at that brightness; a drag moves it between the points beside it; a drag
well out of the square removes it. A press and its drag are one edit to
undo. A point is kept as the regions' value at its brightness and the
value it becomes, so the editor draws it where the regions give that
value (`ToneCurve::place_of`).

The histogram behind the curve is of the brightness the layer receives.
Studio samples the layer's result, not what it receives, so the editor
takes each bin of the result's histogram back through the curve at the
layer's opacity (`tone_curve_step::received_histogram`). That is exact for
the channel the curve maps while no mask limits the layer, and close
otherwise. Sampling the picture beneath the layer would replace it.

`Studio::add_curve_point_at_brightness` adds a point at a brightness the
layer receives, for the eyedropper and the control socket's `curve_pick`.

**Color mixer** and **Color grading** are modeled on Lightroom's color
panels. Seiza's
`seiza_compose::grade` does the work on the CPU and the GPU; Studio keeps
each control as one number in the step's settings, keyed by group and
name (`green_hue`, `shadows_saturation`, `blending`), in
`crates/shared/psf-studio-scene/src/color_steps.rs`.

- **Color mixer:** Hue, Saturation and Luminance, each from -1 to 1, for
  red, orange, yellow, green, aqua, blue, purple and magenta. A color
  between two of them takes a smooth mix of both, so a gradient shows no
  edge. Hue at 1 turns a color to the next one in the list and at -1 to
  the one before; Luminance changes the light by up to one stop and leaves
  grays as they are.
- **Color grading:** Hue (0 to 360 on the color wheel), Saturation (0 to
  1, the tint's strength) and Luminance (-1 to 1, up to half a stop) for
  Shadows, Midtones, Highlights and Whole picture; **Blending** (0 to 1,
  how far the three tonal ranges overlap) and **Balance** (-1 to 1, where
  the shadows end and the highlights begin).

Both work in OKLCh, so a change of hue or saturation keeps a pixel's
brightness, which HSV does not. Above SDR white no control clips: a
change of color keeps a pixel's lightness, and a luminance change
multiplies its light. Each maps a pixel alone, so the canvas draws it in
the layer pass like Curves, and an export renders the same step on the
CPU.

**Multiscale HDR** and **HDR to SDR** change the large-scale brightness of
the picture and keep its fine detail. Seiza's `seiza_compose::multiscale`
does the work on the CPU and
detail. Seiza's `seiza_compose::multiscale` does the work on the CPU and
the GPU as one operator; Studio keeps each control as one
number in the step's settings (`amount`, `starts_at`, `scale`, `detail`,
`into_headroom`, `protect_below`), in
`crates/shared/psf-studio-scene/src/multiscale_step.rs`. Multiscale HDR's `mode`
setting chooses bright areas or, since 2026-12-10, dark structure; see
[Dark structure and the size of detail](#dark-structure-and-the-size-of-detail).

- **Multiscale HDR:** where the large-scale brightness is above **Starts
  at** (0 to 0.98, default 0.6), it moves by **Amount** (0 to 1, default
  0.5). **Into headroom** (0 to 1, default 0.5) chooses where the change
  goes: at 0 the bright areas are compressed beneath white; at 1 they rise
  above white
  toward the picture's peak. A picture that is not HDR has no headroom, so
  the step compresses whatever Into headroom is, and the inspector shows a
  note that explains this.
- **HDR to SDR:** the large-scale brightness between **Starts at** (the
  knee, default 0.8) and the picture's peak is brought onto the range from
  the knee to white. Nothing beneath the layer is brighter than white
  after it, so it also brings back under white what Multiscale HDR or an
  HDR stretch lifted.
- **Scale** (4 to 256 picture pixels, default 64) is the size above which
  structure counts as large-scale. **Detail** (0 to 1; default 0.5 for
  Multiscale HDR and 0 for HDR to SDR) strengthens the detail where the
  brightness moved; at 0 the detail keeps the contrast it had.

**Starts at** is a brightness of the picture the layer receives, so it has
an eyedropper, and the control socket's `pick` takes `starts_at`. The
large-scale brightness is an edge-aware mean over two window sizes, so a
star's surroundings are not lifted into a halo. The windows are in picture
pixels: the canvas scales them by the zoom, so a view at any zoom and an
export show the same step. Zoomed in past the point where a window is
wider than 256 drawn pixels either side, the canvas draws the window at
256. Each such layer reads neighboring pixels, as a Tone and color layer
with local controls does: the canvas draws the layers beneath it first,
and one draw holds four such layers before the canvas draws in batches.

### Inputs, layers and palettes

The rules live in `crates/shared/psf-studio-core/src/studio/place.rs` and
`crates/shared/psf-studio-core/src/studio/palette.rs`, which know of no toolkit.

- An **input** is a channel stack, named as the store names it: `ha`,
  `oiii`, `sii`, `luminance`, `red`, `green`, `blue`. A person reads them
  as Ha, OIII, SII, L, R, G, B. A store that records no names gets them by
  its band count.
- A **layer** shows one input in one color with a blend mode. Several
  layers may show the same input: Ha as red and Ha as luminance, or RGB
  stars over a narrowband picture.
- A **palette** is a starting set of layers for the inputs a document has:
  RGB, LRGB, SHO, HSO, HOO, and two tonal variants (SHO in gold and teal,
  HOO in red and teal). A new document gets the palette that uses the most
  of its inputs. Choosing another palette replaces the layers that show an
  input, keeps each one's mask and own edits where the input matches, and
  keeps every other layer above them.
- A layer's color is **any hue and saturation**, not only pure red, green
  or blue. The color's brightness is the layer's share of the sum: a
  palette scales its layers so their sum is full scale in its brightest
  component.
- `BlendMode::Luminance` takes the layer's brightness and keeps the color
  beneath it, which is how the L of LRGB goes on.

### Palettes that follow the signal

Some narrowband palettes give a color to an input only where another
input is strong. Foraxx is the common one. Its SHO form is:

- red is SII where OIII is strong, and Ha elsewhere;
- green is Ha where both Ha and OIII are strong, and OIII elsewhere;
- blue is OIII.

"Strong" is the power of inverted pixels of the stretched samples: a
value `x` from 0 to 1 becomes `x^(1 - x)`, which lifts faint signal.

Studio builds this from layers and **shared masks**. A shared mask
(`SharedMask`) belongs to the document, not to one layer. At each pixel
it is:

1. the product of one or two inputs' stretched samples;
2. shaped by `MaskShape`, and raised to the mask's **reach**;
3. **smoothed** by a Gaussian blur, so the inputs' noise does not become
   speckle in the layers behind the mask;
4. **touched up** by strokes that set it to 1 or to 0.

A layer is behind a shared mask or its inverse (`MaskRecord::Shared`). A
Foraxx palette is then five ordinary layers and two masks: SII as red
behind the OIII mask, Ha as red behind its inverse, and so on. Because the
two layers use one mask, a change to the mask keeps them consistent: their
shares of red still sum to the whole. Two layers behind a mask and its
inverse keep their full color.

- **SHO, Foraxx** and **HOO, Foraxx** are offered with the other palettes.
  A plain palette stays the default.
- **Masks are remade from the palette's inputs.** A palette has slots,
  named after the inputs they show to start with. The document records
  which input each slot shows (`Document::palette`). Giving a slot another
  input (`Document::set_palette_input`) remakes the layers and the masks
  that use the slot. Each layer keeps its color, opacity, own edits and
  place; each mask keeps its reach, smoothing and touch-ups.
- **A mask follows its inputs without being remade.** It reads each input
  with the stretch the view gives that input, at every frame.
- **Tweaking a mask by hand:** a mask has its own row in the tree, under
  Masks. Its controls set the inputs, the shape, the reach and the
  smoothing. The mask brush adds to the mask or takes away from it. A mask
  a person gives other inputs is theirs: a palette no longer remakes it.
- Any layer, group or adjustment layer can be put behind a shared mask in
  its controls, under **Shared mask**.
- Choosing another palette removes the masks the old palette made and
  keeps painted masks.

A new shared mask is smoothed by 4 pixels. These palettes are meant for
stretched, starless inputs. With stars in the inputs, the stars take part
in the masks.

### One tree

The left pane is one tree that reads bottom to top, as a layer panel does,
under one rule: **a row uses everything below
it.** `tree_rows` in `studio/place.rs` gives the rows in the order they are
on screen, and the app's tree, its tests and the control socket's `tree`
all read that one list. Top to bottom:

1. **Picture.** The final picture; the Finish steps of a document from
   before steps on the picture were layers, the last to run on top; then a
   row for the combined picture, right above the layers it combines.
2. **Combine.** The layers, top first. An edit that belongs to one layer
   (an adjustment or a heal) is indented under that layer and reads
   “Ha as gold only”; a layer's edits are listed with the last to run on
   top. An adjustment layer sits between layers and reads “every layer
   beneath.”
3. **Masks.** Between the layers they limit and the inputs they are made
   from, which is where the rule puts them. A layer panel keeps a mask
   beside its layer; these rows are that list gathered in one place, so
   they stay next to the layers and not under the inputs.
4. **Stars and lines.** The stars and the lines the tools took out of the
   inputs, each a group as an input is. The bottom row of such a group
   says what was taken from which input: “Stars from Ha”, “Line from
   OIII” (`stack_label`). This part starts open; a person can fold it, and
   the choice lasts while the window does, as an input's fold does
   (`TreeFolds`).
   They are listed above the inputs, because a row uses the rows below
   it and these are made from the inputs.
5. **Inputs.** Each input is a group. Its own row (`Row::Input`) is the
   input as the layers receive it: after every step of its own that is on
   (`Place::InputResult`). Its steps follow, the last to run on top: its
   own steps, and the shared steps it has no own step in place of. A
   shared step's row reads “every input”; an own step's reads “Ha only.”
   Its bottom row, **Stack** (`Row::InputStack`), is the channel stack
   before any step. Stack has no switch and cannot be moved or removed:
   every step of the group starts from it. Its inspector shows what is
   known of the file (`prepare::stack_facts`); the input's own row is
   about the input as a whole: where it goes, its tools and the steps to
   add. An input's steps and its Stack are folded away until a person
   opens them or selects one.

A new step or layer runs after the ones its group has, so its row appears
at the top of the group, and the selection moves to it.

**Setup is not in this order.** It draws nothing, so it is not a row that
uses the rows below it. Its row is fixed at the foot of the pane and does
not scroll with the tree.

A selection stored before the Stack row existed, `{"input": "ha"}`, still
reads as the head of the input's group, which now shows the input after
its steps. A pane pinned to an input as stacked,
`{"input": {"channel": "ha", "after": null}}`, still shows the stack.

A person selects a `Row`. The right pane shows that row's controls, and
starts with the row's name and one line that says what the row applies to.

Two stages of the stored document have no rows. Steps on the picture are
adjustment layers, so a document an earlier build wrote with Finish steps
opens with each as an adjustment layer on top of the stack
(`adopt_adjustment_layers`), and `insert_step` refuses the stage.
`StageKind::Finish` remains: it is a stage of the stored document, the
name the control socket gives a step on the picture (`stage: "finish"`),
and the kind the scene gives an adjustment layer's step when it decides
how to draw it. `Row::Combined` and `Place::Combined` remain as values; a
remembered selection of Combined opens on Final picture.

### An adjustment applies to one layer or to the stack

- **One layer only:** the adjustment is a step of that layer
  (`LayerRecord::steps`). It changes the layer before the layer is blended,
  and moves with the layer.
- **Every layer beneath:** the adjustment is a layer of the stack
  (`LayerSource::Adjustment`). It changes the blend of the layers under it.

`Document::attach_adjustment` and `detach_adjustment` turn one into the
other, keeping the settings, the mask and the opacity. A step has an
opacity of its own for this. Dragging does the same: an
adjustment dropped on a layer becomes that layer's own; dropped between
layers, it changes every layer beneath. Any layer dropped between layers
moves there.

A heal belongs to where the selection is: the selected input, the selected
layer, or the whole picture. A heal of an input changes the input's samples
before its stretch, wherever that input is shown. A heal of a layer changes
the stretched layer before the layer's adjustments. On the canvas a layer
with heals of its own is first drawn into a surface-sized image of its
samples, so a heal can copy them from another place.

### Painted masks and manual tweaks

- A stroke is stored as a vector: points, radius, hardness, and whether it
  adds or subtracts. Coordinates are on the reference grid, so strokes stay
  aligned when a stack refreshes.
- The GPU rasterizes strokes into the mask.
- A manual tweak, such as a local brighten, is a painted mask with an
  adjustment.

### Groups and clipping

A **group** is a layer with no pixels of its own (`LayerSource::Group`).
Its members are the layers directly beneath it that name it in
`LayerRecord::group`. The members blend together on their own, starting
from nothing; the result is then treated as one layer, with the group's
opacity, blend mode, mask and own adjustments. An adjustment layer inside a
group changes the members beneath it and nothing outside the group.

- **Put in a new group** wraps one layer. The new group takes that layer's
  blend mode, so grouping one layer does not change the picture.
- A layer joins a group when it is dragged onto the group's row, or into a
  gap inside the group. It leaves when it is dragged to a gap outside.
  `Document::place_layer` does both, and moves a group with its members.
- **Ungroup** keeps the members where they are. The group's own mask and
  adjustments go with the group.
- The document keeps a group's members together after every change to the
  stack. A group holds no group.

The stack stays one flat list, bottom first, so finding, masking and
adjusting a layer work the same inside a group as outside. The view plan
marks where a group's members start and end (`StackEntry::GroupBegin`,
`GroupEnd`). A view that stops inside a group shows the group as far as it
goes; one member alone is shown as it is, not as its group blends it.

A palette's layers read top down in the palette's order, as the rest of
the flow does: R, G, B and Ha, OIII from the top. The palette lists them
bottom first, so each run of added layers is stacked in reverse; adding is
the same in any order, and a layer of another blend, such as luminance,
keeps its place on top. A document saved before stacks them the other
way; Studio turns such a run over as it opens the document
(`Document::list_palette_layers_top_down`) when the run is still in the
palette's order, all added, none clipped and with no clipped layer above.

A layer may be **clipped to the layer beneath it** (`LayerRecord::clipped`).
It then shows only inside that layer's mask, and not at all while that
layer is hidden. The layer beneath is the nearest one in the same group
that is not itself clipped and is not an adjustment; for a layer above a
group, that is the group. Every layer here covers the whole frame, so
clipping to a layer with no mask changes nothing.

**Every mask has a row.** The tree's **Masks** section lists the shared
masks first, then one row for each layer or group that a mask limits, top
of the stack first (`layer_masks`, `Row::LayerMask`):

- a layer with a mask of its own: "Ha's mask";
- a layer clipped to another: "Stars, clipped to Ha", or "Stars's mask,
  clipped to Ha" when the clipped layer has a mask too. The row's second
  line lists what the mask is made of. When the layer beneath has no mask,
  that line explains that the clip lets the layer apply everywhere, or,
  for a layer with a mask of its own, that the clip limits it no further.

A layer that nothing limits has no row. Selecting a row shows the mask in
gray, white where the layer applies, as the compositor applies it: the
layer's own painted strokes with their blur, times its shared mask, times
the painted and shared masks of the layer it is clipped to. The pane draws
it with the compositor itself, as one white layer over black with the same
mask entries the layer has (`Subject::LayerMask`, in `psf-studio-scene`'s `scene.rs`), so the
canvas and the engine agree and a clip is drawn as the product it is. A
brightness range follows the picture beneath the layer and is not drawn in
this view; the pane's "Not drawn" note lists it. **Picture** in the row's
controls shows the final picture instead, and **Mask** goes back.

A mask row is a row like any other (`Row::LayerMask`, `Place::LayerMask`),
not a view setting: a pane can be pinned to it, the pane's label shows
whose mask it is and what white stands for, Studio reopens a document on
it, and History returns to it. The row is gone once nothing limits the
layer. **Undo stroke** on a mask's only stroke leaves the pane on the layer,
white everywhere, so the next stroke starts a new mask; **Stop clipping**
on a layer with no mask of its own, and an undo in History that removes
the mask, select the layer.

### Several stacks of one channel

A target can have several current stacks of one channel, such as H-alpha
at two exposure lengths. A picture opens them all:

- The stack with the most integrated exposure is the channel's input by
  its plain name, `ha`. Each further stack is numbered: `ha.2`, `ha.3`.
  What a tool makes from one is named the same way: `ha.2@stars`
  (`studio/input_name.rs`).
- The stacks with one number are a set, with groups of their own:
  `red.2`, `green.2` and `blue.2` are `rgb.2`.
- A numbered stack is an input only. The default picture, its recipes and
  its layers are made from the first stack of each channel. A numbered
  input starts with a copy of the first stack's own steps, and its set
  with a copy of each step for the first set's group and for that
  group's stars (`Document::add_numbered_input`). The copies are the
  set's own from then on, so short exposures taken for the stars can be
  stretched another way than the long ones. A star removal is added to a
  group when a layer shows its stars, for any group; a numbered set has
  no layer by default, so a person adds the star removal to it.
- A picture's sources folder lists the stacks in order: the first of each
  channel, then the further ones. A picture opened again keeps that
  order, so an input keeps its name when the target gains a stack.
- A person reads a channel's stacks by what tells them apart. The
  document keeps a note for each stack (`Document::set_stack_notes`), and
  a stack with a note reads as its channel and the note, “Ha 60 s”, where
  it read “Ha 2”. The note is the exposure length of the stack's frames,
  which the sources folder records for a stack PSF Guard made in a
  project that separates exposure groups (`prepare::stack_notes`). A
  channel's stacks get notes only when each has a length and no two
  lengths are the same. The app reads the notes each time it shows a
  picture's store, so a picture saved before takes them the next time it
  opens. The stored input names (`ha.2`) do not change. A name a person
  gave a stack comes first, and the comet set's stacks stay “R comet”.

The store is prepared a set at a time (`prepare.rs`, `stack_sets`). The
preparation is keyed by channel role and takes one stack per role, so
each further set goes through the same code with its stacks standing in
for their channels, by their plain names (`Document::for_stack_set`). A
channel the set has no stack of is filled with the first stack, so a step
that reads another channel, such as continuum subtraction, has one to
read. Every set is registered onto the first set's grid
(`RegisteredChannels::prepare_on`). The set's own planes then join the
store under their numbered names, and the first set's planes it was
prepared with are dropped. Color calibration runs for each set.

### A comet's stacks

A comet target has two stacks of each channel: one made on the stars and
one made on the comet (see
[Comets](../STACKING_PREVIEWS.md#comets)). A picture opened from the server
takes the comet stacks as one more numbered set after the star sets, so
`red.2`, `green.2` and `blue.2` are the comet when the target has one star
stack of each channel. `Document.comet_set` stores which set is the
comet's; `comet_stacks_of_target` picks one comet stack for each channel
and leaves the set out when the channels have unequal numbers of star
stacks, since the comet's number would then differ between channels.
Pictures opened from files take no comet stacks.

`Document::input_label` is the name the picture shows for an input:
`red.2` is "R comet" when set 2 is the comet's and "R 2" otherwise, and a
person can name a stack (`Document::rename_input`, stored in
`input_names`). The tree, layer names and step descriptions read it there,
never `channel_label`, which knows nothing of the comet set. A rename
also renames each layer of the stack that still has its automatic name.

A comet stack cannot be registered on its stars: they are trails. Its
set is placed by its twins, the first set's stack of the same channel,
which holds the same frames stacked on the stars
(`channels::CometPlacement`). Each comet stack is first moved by the
comet's motion to where the comet was at the first comet stack's moment
(`CometMotion::shift_to`, from the stack's `CMTRATEX`/`CMTRATEY` and
`CMTJD` cards), then by its twin's registration onto the grid. The twin's
polynomial warp is not applied: it was fitted to the stars, not to the
comet.

The **Comet over its stars** recipe has two parts:

- **Comet**: the comet set's red, green and blue through the RGB
  palette, with a StarXTerminator star removal on the set's group and on
  `rgb`, so the trails leave both.
- **RGB stars**: the first set's stars (`rgb@stars`), over the comet.

It is listed first for a picture with a comet set, and refused for one
without (`Document::recipe_fits`). The server's own picture render reads
the same stacks: its catalog lists comet stacks in `comet_candidates`,
apart from the star stacks, and a stack fingerprint records whether it
was the comet's (`StackFingerprint.comet`).

### Pixel math masks

A shared mask can be an expression a person writes, and the Foraxx
palettes' masks are shown as expressions a person can change.

The language is `seiza_compose::pixel_math` (theatrus/seiza#546):
`Expression::parse` reads an expression into a short stack program,
`Expression::value` runs it for a pixel, and the layers shader runs the
same program (`run_program` in `layers.wgsl`), so a mask is drawn live.
A `seiza_compose::picture::ComputedMask` carries the expression in place
of the product of its reads and `power_of_inverse`; `reach`, the
smoothing, the touch-ups and the inversion apply after it as before. The
GPU draws four reads a mask and 256 program steps a draw.

In the document, `SharedMask::expression` holds the text, and
`SharedMask::inputs` the inputs it names in the order it first names
them, which is the order the scene hands their stretched samples over
(`Document::set_mask_expression`). A mask with no expression is the
product and `shape` as before, so documents and their renders are
unchanged; `SharedMask::pixel_math` writes that mask as the equivalent
expression for the inspector to show. The Foraxx blend factor
`p ^ (1 - p)` is `p ^ ~p`; a test holds the expression's render to the
built-in mask's.

A name is an input's role name in any case. `Ha stars` is `ha@stars`, and
red is `red`, since its label `R` is not its role name.

### The Pixel math adjustment layer

The layer reads the picture beneath it and the inputs its expressions
name, and is limited by a mask and a clip as other adjustments are.

The step is the operation `Pixel math`, with settings `red`, `green` and
`blue`, each an expression (`Document::set_pixel_math`). `r`, `g` and `b`
are the picture beneath; any other name is an input. It is one of
`PICTURE_STEPS`, so it is added as an adjustment layer and takes an
opacity, a painted mask, a shared mask, a range mask and a scope from the
layer, with no code of its own for those.

Seiza draws it as `FinishKind::PixelMath`
(`seiza_compose::pixel_math::PixelMath`, theatrus/seiza#546). The scene
builds the step with a stand-in read for each input its expressions name
(`pixel_math_step`), then, once the layers are laid out, gives each name
its band and a row of the stretch tables, as a shared mask's inputs get
theirs (`read_band!`, `Scene::math`). `canvas::picture` puts the real
reads in when it builds the picture, since a row's stretch is resolved
then.

The GPU reads a step's inputs from a computed mask's slot, so a draw
holds eight masks and steps with inputs together, and a mask or a step
reads eight inputs (`MAX_COMPUTED_READS` in Seiza's GPU compositor). A Finish step has only the picture, with no tiles, so the scene
keeps a Pixel math step that reads inputs in the stack and does not move
it to the Finish steps with the other steps on top.

The step's `mode` is `rgb`, one expression (`rgb`) run for each channel
with `t` as that channel beneath, or `split`, the expressions `red`,
`green` and `blue`. Each keeps what was written in it
(`pixel_math_expressions`, `Document::set_pixel_math_split`). A step with
no `mode` and a channel's expression is split.

**Result.** The result is kept as computed by default, with a true rescale
as the option when it leaves the range. The step's `result` is `computed` or
`rescale` (`Document::set_pixel_math_rescale`). Seiza's step takes `fit`,
the lowest and highest value of its result over the whole picture, and
maps the range from the lower of that lowest and 0 to the higher of that
highest and the picture's peak onto 0 to the peak (`PixelMath::rescale`).

The range is measured, every pixel read (`math_range`): the picture up
to the step, with the step unscaled, at full opacity and behind no mask,
is rendered on the CPU into a sink that keeps the extremes. A scene keeps
ranges by `Scene::range_key`, a hash of everything beneath the step, in a
cache its bands share (`Bands::math_ranges`), which is empty again when
the bands are read anew. `render_document` measures before it renders.
PSF Studio measures from `follow_derived`, one step at a time, and draws
the canvas again when a range arrives; until then the step is drawn as
computed.

The range is measured over the rectangle every input covers, the store's
automatic crop (`math_range::measured_region`). PSF Studio measures on the
GPU, from half floats, so its range is right to about one part in a
thousand; an export and the server measure on the CPU, exactly.

**The editor** (`studio/app/src/controls/math_editor.rs`, `MathEdit`) holds the
text, the cursor, a selection and its own undo history for a mask's
expression and for each expression of a Pixel math step. Seiza reads any
text, finished or not, into spans (`pixel_math::spans`); the editor
decides what a name is, since only it knows the picture. The offers for a
name being typed are the picture beneath, the inputs and Seiza's
`pixel_math::FUNCTION_HELP`. The templates are `PIXEL_MATH_TEMPLATES` in
the core crate; `Document::pixel_math_templates` lists those a document
can fill, a test parses every one, and a render test holds the Exposure
and Saturation templates to those adjustments. The document's history
changes only when Return applies an expression.

**Tone and color** has the Basic controls of Adobe Camera Raw, in its
order:

| Control | Range | What it does |
|---|---|---|
| Exposure | −3 to +3 stops | Multiplies the picture by 2^exposure. |
| Contrast | −1 to +1 | An S-curve around the middle, or a flattening one. |
| Highlights | −1 to +1 | Raises or lowers the bright areas' tones, most at two thirds of the way up, keeping the detail in them. |
| Shadows | −1 to +1 | Raises or lowers the dark areas' tones, most at a third of the way up, keeping the detail in them. |
| Whites | −1 to +1 | Moves the white point: up clips more of the brightest tones to white. |
| Blacks | −1 to +1 | Moves the black point: down clips more of the darkest tones to black. |
| Texture | −1 to +1 | Raises or lowers fine detail, over a few pixels. |
| Texture scale | 1 to 12 px | How large the detail is that Texture changes. Starts at 3. |
| Clarity | −1 to +1 | Raises or lowers the contrast of larger structures, most in the midtones. |
| Clarity scale | 8 to 256 px | How large the structure is that Clarity changes. Starts at 48. |
| Dehaze | −1 to +1 | Takes away a gray veil such as sky glow, keeping colored nebulae; negative adds one. |
| Vibrance | −1 to +1 | Saturation that changes muted colors more than vivid ones. |
| Saturation | −1 to +1 | Saturation of every color alike. |

Seiza's `seiza_compose::tone::Tone` does the work, on the canvas and in an
export. Each pixel's luminance changes with its color kept, scaled by one
factor and kept in gamut. Highlights, Shadows, Texture, Clarity and Dehaze
read the pixel's neighborhood, 97 pixels across for the area and 7 for
fine detail, through an edge-preserving base, so a star gets no halo; see
Seiza's compositor design record. Texture scale and Clarity scale change the
size of those two controls' neighborhoods alone. The sizes are in pixels of
the picture, at any zoom.

Studio measures the picture's noise from its samples, as the steps before
Tone leave them, and gives it to Tone, so Texture leaves noise alone and
raises detail above it.

### Steps on the picture are adjustment layers

- **The model.** `LayerSource::Adjust { step }` is an adjustment layer
  that holds one step: Exposure, Curves and Saturation as before, and also
  an output stretch, Tone and color, a heal or a tool. The layer's
  visibility, opacity and mask are the step's switch, opacity and mask;
  `set_step_enabled`, `set_step_opacity` and `clear_step_mask` change the
  layer for such a step. `Document::add_picture_step` adds one on top, and
  a star removal also gets a layer above it, “Stars it took out”
  (`LayerSource::Step`), with the screen blend. The old adjustment layer,
  which held an operation's name and settings, is still read.
- **Documents from before.** On open, each Finish step becomes an
  adjustment layer on top, in order, with its switch, opacity and mask; a
  star removal's “stars shown” becomes its stars layer's visibility. The
  ids are derived from the step's, so opening a document twice gives the
  same layers. A new document's output stretches, Curves and Saturation
  are layers too, so the Finish stage is empty; the tree shows it only
  for a document that still has Finish steps.
- **Drawing.** Seiza's picture has `LayerKind::Step`, a Finish step in the
  stack. The CPU render blends the layers up to each such step and
  applies it over the area it reads; steps on top of the stack draw
  exactly as Finish steps. The canvas gives Seiza the steps on top of the
  stack as Finish steps, and the others as step layers. The GPU applies a
  step layer that maps each pixel alone inside the layer pass. A heal or
  Tone's local contrast beneath other layers ends a stage: the GPU draws
  the layers beneath it to a texture, the step reads it around each pixel,
  and the layers above start from what the step made. Inside a group the
  step works on the group's members alone. A heal with a mask of its layer
  is listed as not drawn.
- **Healing blemishes.** The Heal tool has two choices beside the brush's
  Size and Feather.
  - **Source** is where a stroke copies from. With **Automatic**, Seiza's
    `heal::find_source` chooses for each stroke: among places near the
    stroke and clear of it, the one whose surroundings are most like the
    stroke's and whose own area holds nothing that stands out, such as a
    star. **Pick a point**, or an Option-click, sets the source on the
    picture; later strokes copy from the same distance and direction, and
    a second outline at the pointer shows where.
  - **Copy** is **Matched** or **Exact**. Matched adds what Seiza's
    `heal::fit_match` measures between the ring around the stroke and the
    ring around its source: a surface along the stroke, so the copy keeps
    the source's grain and takes the brightness and color of the place it
    heals all along it. Pixels far from the fit, such as a star in either
    ring, are left out of it. Exact copies the source as it is, as a clone
    brush does.

  The source and the match are found on the picture the heal reads,
  rendered on the CPU around the stroke when the stroke is made, and are
  stored with the step (`offset` and `matched`). The search renders at
  most 1.2 million pixels, so a wide brush is searched nearer the stroke,
  and a brush too wide for that copies from three radii to the side. A selected heal's
  inspector has the same choices: **Choose again** has Seiza choose its
  source, **Pick a point** sets it by a click on the picture (the place
  the start of the stroke copies from), and **Matched** or **Exact**
  changes its copy; each measures the match again on the picture beneath
  that heal. A heal saved before this has one brightness for its whole
  stroke and is drawn as before. A heal of an input copies the stacked
  samples, which Studio does not measure: its source is three radii to
  the side unless one is picked, and its copy is exact.

  A heal goes where the selection is: on an input, on a layer alone (a stars
  layer's heals fix its stars inside its group, before they are screened
  over the picture), right above a selected adjustment layer as a Heal
  layer on the picture as that layer leaves it (above Star removal, it
  heals the starless picture beneath the stars), or on top of the picture.
  The control server's `heal` method and `studio_heal` paint the same
  stroke, and `set_heal` and `studio_set_heal` change a heal's source and
  copy.
- **Output stretches.** The stretches are resolved in the order the
  picture is made, from samples of the combined picture without the
  stretches that read them. A stretch beneath other layers is resolved
  from the same samples, which include the layers above it.
- **Tools.** A tool layer runs on the stack beneath it, rendered at full
  resolution (`LateOn::Beneath`); its result's name follows those layers
  only. At full opacity with no mask the result covers every layer
  beneath; otherwise it is blended over them as a group with the layer's
  opacity and mask. A tool in a group is listed as not drawn.

### Cropping

(`Document.crop`): **Auto**, the largest rectangle every input covers,
which the preparation measures with Seiza's `crop_report` (the crop PSF
Guard's previews call "Inscribed") and records in `<store>.prepared.json`;
**Trimmed**, the smallest rectangle that holds every pixel all inputs
cover, which the preparation measures with Seiza's `covered_region` (the
crop "Bounds", PSF Guard's "Trim to covered box") and records as
`trimmed_crop`; **Whole**, the full grid with the empty edges registration
leaves; or the frame committed with the **Crop** tool, which stays inside
the automatic one. Set it on the Final picture, or with the tool.

A store prepared before `trimmed_crop` was recorded has it measured when
a picture first needs it (`prepare::measure_trimmed_crop`): the stacks are
read at full size, 512 rows at a time, and the record is rewritten with
what was found. The app does this off the window's thread when a person
chooses **Trimmed**, and the CPU render does it for a document that keeps
the crop. Until then, and when no pixel is covered, **Trimmed** keeps
every pixel. `CropRecord::Trimmed` is upright, as `Whole` is: turning the
picture gives it the automatic crop, turned. A document with this crop
does not open in a version from before it.

A committed frame is `CropRecord::Region`: `x`, `y`, `width`, `height`
and an `angle` in degrees. The picture is turned clockwise by the angle
under the frame, about the frame's centre, so the cropped picture is
`width` by `height` at any angle and the part of the document it shows is
the rectangle turned the other way. `x` and `y` are the rectangle's corner
before the turn and can be negative: a tall picture turned a quarter turn
has a wide frame whose corner before the turn is left of the document.
An angle of 0 is not written, so a document saved before the crop could be
rotated reads as it did and is written back unchanged, and no cache key
changes for an upright crop.

**The Crop tool** follows Photoshop and Affinity Photo. `crop_tool.rs`
holds the tool's state and its settings in the tool options bar;
`crates/shared/psf-studio-core/src/studio/crop.rs` holds the frame's geometry
(`CropFrame`), which has no window in it and is tested on its own.

- **The crop is written on commit.** While the tool is in hand a
  `CropSession` holds the frame and the crop the document had. The canvas
  shows the whole picture, dimmed outside the frame, and a fit fits the
  whole picture. **Commit crop** or Return writes the frame to the
  document, as one edit; **Cancel crop** or Escape leaves the document as
  it was. Both put the tool down, so the canvas shows the cropped picture.
- **Taking another tool in hand commits.** Photoshop asks; Affinity Photo
  commits. Studio commits, and the status line says the crop was committed
  because another tool was taken in hand and that Undo restores the crop
  the picture had. A change is then neither lost nor applied without a
  trace, and no dialog interrupts the change of tool.
- **A session follows the document.** `follow_crop_tool` runs before the
  canvas is drawn again. It starts a session when the tool is taken in
  hand, commits it when the tool is put down, and starts it again from the
  document when Undo, Redo or the Final picture's Auto or Whole changed the
  crop underneath.
- **The frame stays inside the picture.** The limit is the automatic crop,
  or the whole document when the store has not measured it. A frame is
  inside when its four corners are, as the document has them. A drag is
  worked out as a straight path from the frame closed onto the side that
  stays to the frame the pointer asks for; each side of the limit bounds
  how far along that path the frame may go, so a turned frame stops
  exactly where a corner reaches the picture's edge. An upright frame of
  any shape follows the pointer along each axis on its own.

**How a rotated crop is drawn.** Seiza's compositor draws a picture
upright: `GpuView` has a centre and a zoom and no angle. Studio does not
change that. The rotation is a view transform in Studio's own present
pass, and one resampling by Seiza for an export:

- **The canvas.** `Frame::turn` is the angle. For a turned picture the
  renderer has the compositor draw each pane upright into a square cell as
  wide as the pane's diagonal, which holds the pane at any angle
  (`studio/render/src/turn.rs`). The present pass reads each surface pixel
  from its pane's cell through the turn, with the GPU's bilinear filter,
  and draws nothing outside the frame, which is upright on the surface. An
  upright picture is drawn as before, pixel for pixel, with the compositor
  cutting it off at the crop. The cells take about twice the memory of the
  upright targets and exist only while a turned picture is shown. The
  view's centre stays the document point at the middle of a pane, so
  panning, zooming and every pointer position go through one function,
  `CanvasState::document_at`.
- **The crop frame, its handles and its guides** are drawn by the present
  pass too (`Frame::marks`), from the frame's rectangle on the surface and
  up to 64 line segments. They are on the surface only: a sampling of the
  picture, a preview and an export do not have them. The control socket's
  capture is of the surface, so it shows them.
- **An export.** The picture is rendered by Seiza on the CPU, upright,
  over the frame's bounds in the document plus three pixels
  (`CropFrame::rendered_region`, `TURN_MARGIN`). `CropFrame::turned_out`
  then turns the frame out of it with Seiza's
  `seiza_stacking::resample_affine`, with Lanczos-3 and on the CPU. The
  three pixels are what the kernel reads on each side of a sample; where
  the frame's edge is the document's, Seiza reads the edge's pixels again.
  - **The export is sharper than the canvas.** The canvas is a preview: its
    bilinear filter averages the four nearest pixels, and Lanczos-3 reads
    the 6 × 6 nearest. Through one turn of 7.5°, stripes one pixel wide
    keep 71% of their contrast in an export and 57% read bilinearly, and a
    one-pixel star keeps 87% of its height above the sky against 65%
    (`a_turned_export_is_sharper_than_bilinear_and_does_not_ring_beside_a_star`).
  - **It does not ring.** Seiza limits each sample to the lowest and the
    highest of the 36 pixels it was interpolated from, so a bright star
    gets no dark ring and no sample is outside the range of the picture
    around it. This limit takes no noise estimate and compares nothing
    with zero, which is why it suits a stretched picture where
    registration's Lanczos-3 clamp, built for a calibrated frame, does not.
  - **Quarter turns are exact.** A frame turned by quarter turns reads
    every sample from one pixel, which Seiza copies: the record keeps its
    width and height both even or both odd so that the turned rectangle
    starts on a whole pixel. An upright crop is not resampled at all.
  - **A picture is turned by 90° through the same record.** The top
    bar's **Turn 90° left** and **Turn 90° right** (`turn_picture`, the
    control socket's `crop` with `turn`) commit the quarter turns the Crop tool's own
    buttons make, without the tool: `turned_record` starts a crop from the
    document's, turns it, and records it. Nothing new is stored, so the
    canvas, exports, masks and heals follow as they do for any turned
    crop. A picture with nothing cut from it is turned from the whole
    limit each time, so the row or column a quarter turn gives up to
    start on a whole pixel comes back with the next turn, and a picture
    turned back upright has the automatic crop again. The Final picture's **Auto** sets the whole
    limit at the picture's quarter turn (`automatic_crop_as_turned`), and
    is shown selected for that record, so a turned picture is not shown
    as **Drawn** and **Auto** does not turn it back. History describes a
    change of quarter turns as a turn (`CropRecord::quarter_turns`).
- **What is stored in document pixels stays there.** Painted masks,
  heals, protected regions and file layers are in the uncropped, upright
  picture's pixels. They are composited upright with the picture and
  turned with it at the end, so none of them moves. A stroke painted on a
  turned canvas is placed through `document_at`. A file layer is the one
  case that cannot follow: a file of the rotated crop's size, as an export
  is, has no corner in the upright frame to be placed at, so Studio refuses
  it and says that only a file of the picture's whole size lines up. **Open
  in external editor** writes the whole frame upright, as before.
- **What is measured from the picture.** The stretches Seiza resolves from
  the picture, the histogram, the parity report and the server preview are
  measured over an upright rectangle of the document
  (`Studio::crop_rect`). For a rotated crop that is the largest upright
  rectangle inside the turned frame, about the same centre, which holds
  only pixels the picture keeps. The server preview of a rotated crop is
  therefore that part, not rotated.

### Mask editing and the brush

**Mask editing.** The brush paints or erases on any mask: a layer's, a
step's, or a shared mask's touch-ups. A layer's mask can be painted with
the layer selected or with its row under Masks selected, where the canvas
shows the mask itself. **Undo stroke** removes a mask's
newest stroke (`Document::remove_last_stroke`). A painted mask has a
**Blur**, in document pixels, that softens the edge of every stroke
without changing them (`PaintedMask::blur`, drawn by `Stroke::blurred` on
the canvas and in the engine alike). The Blur slider is there as soon as
the mask brush is selected: on a row with no painted mask yet, Studio keeps
the value and the row's first stroke makes the mask with it.

**Brush size and feather.** The mask brush and the Heal tool share one
brush (`studio/app/src/canvas_tools/brush.rs`). **Size** is its radius in points on
screen, from 2 to 200, so the same brush covers more of the picture when
the view is zoomed out; a stroke stores the radius in document pixels at
the zoom it was drawn at. **Feather** is the share of the radius over
which a stroke's edge fades, from 0% (a hard edge) to 100%; a stroke
stores it as its hardness, 1 less the feather. `[` and `]` make the brush
smaller and larger, and Shift with `[` or `]` raises and lowers the
feather by 10 points. While either tool is selected, the canvas draws the
brush at the pointer: a circle at its radius and, with a feather, a
fainter circle where the fade starts. With the Heal tool and a source
set, the same circle is drawn where the next stroke will copy from, with
a cross at its centre. The circles are part of the stroke overlay:
`refresh_canvas` keeps the overlay without them, and a pointer move
replaces the canvas's strokes with that overlay and the circles, without
building a scene. The control server's `brush` method and `studio_brush`
set the tool, the size, the feather and the pointer's place, and `heal`
and `studio_heal` take a `hardness`.

### Limits of a frame, groups and range masks

- A frame draws up to 24 layers, 15 masks and 12 layered stretches. Past
  those a layer is left out or drawn with its curve alone, and the pane
  says so.
- Groups nest up to four deep (Seiza's `MAX_GROUP_DEPTH` is five; deeper
  ones are refused by the document). A group's layers can pass through,
  each blending straight onto what is beneath with the group's opacity and
  masks. A group can be clipped and healed.
- A layer behind a shared mask keeps a painted mask (`painted_too`), which
  limits it as well, and a layer clipped to one behind a shared mask is
  behind it too. An entry behind two shared masks is listed as not drawn.
- **Mask by brightness** (Seiza's `RangeMask`) on a layer, an adjustment
  layer or a step on the layers or the picture sets From, To (the far end
  is “the brightest”, for HDR) and Softness. A layer that shows an input
  reads its own value; an adjustment, a step or a group's end reads the
  luminance of what it changes. An input's own steps take none, since they
  are baked into the input.

### Masks by color, grown masks and masks from the catalog

Both are settings of a shared mask, and Seiza's compositor does the
work in its CPU render and its GPU twin.

**By color.** Seiza's pixel math has `hue(r, g, b)`, in degrees on the
color wheel; `saturation(r, g, b)`, the spread of the three primaries
over the greatest; `near_hue(h, center, width, feather)`; and
`within(x, low, high, feather)`. A shared mask stores a `ColorRange`:
three inputs read as red, green and blue, a hue and a width, a range of
saturation, a range of brightness, and a softness. **Select a color**
writes the mask's pixel math from the range, so the scene, the server's
render and saved pictures read a mask by color as they read any mask.
The range stays with the mask while the pixel math is still the range's;
pixel math written by hand, or inputs or a shape chosen later, turn the
color controls off.

A range of hue and saturation alone selects large areas of dark sky:
there the three inputs differ only by their noise, so their hue is random
and their saturation is high. A new range therefore starts with brightness
from 0.25. That value is fixed, not measured from the picture.

Limits:

- The mask reads the color of three inputs after their own stretches,
  not the finished picture. Color steps that run after the inputs are
  combined do not move it. A computed mask has no picture beneath it to
  read.
- Hue and saturation are those of the hexagonal color wheel (HSV), not
  the OKLab hue the **Color mixer** changes. A range of hue here and a
  range in the mixer do not select exactly the same pixels.
- The mask is computed at the size the canvas draws. A view zoomed out
  reads averaged pixels, which have less noise, so the mask there is
  cleaner than the export's.

**Grow by.** `SharedMask::grow` is a number of pixels, positive to grow
and negative to shrink, up to 32 either way. Seiza takes the greatest
(or the least) value of the mask within an octagon of that radius, in
four passes along lines, before the mask is smoothed. A pixel that no
input covers does not count. The CPU and the GPU make the same passes;
input covers does not count. The CPU and the GPU make the same passes.
The octagon shows around single points at large radii.

A shared mask can list objects of Seiza's object catalog
(`SharedMask::objects`, an `ObjectMask`). Each object is kept in the
document as it lies on the picture: a center, two radii, a rotation and
its outlines, in picture pixels. The mask therefore needs the catalog
and the plate solve only when the objects are chosen, and the server
draws it without either.

- **Finding them** (`psf_studio_core::sky_objects::objects_on`): the
  plate solve kept with the picture's first stack places the catalog's
  objects on the picture. Studio solves the stack when nothing has.
- **Which outline.** The catalog gives some nebulae several outlines, at
  several brightnesses. The largest can cover the whole picture, which
  makes no mask. `one_outline` takes the largest group of outlines that
  covers at most 70% of the picture, counted on a grid of 40 by 40, and
  the ellipse when there is none.
- **Size** scales each object about its center, from 10% to 300%.
  **Soft edge** is a share of the object's radius.
- **Protected regions** of a Background extraction take the same
  objects, through **Add catalog objects**. PSF Guard's color previews
  keep the catalog's emission out by themselves
  (`protect_catalog_emission`). Studio does not, because the background
  is extracted before the stacks are plate solved, so there the regions
  are added by a click.

Limits: the catalog's sizes of a galaxy are those of its bright part, so
a faint halo needs a larger **Size**; a stack of small, distant objects
lists only tiny galaxies; and the web has no control for the mask,
though a server draws it.

## One rule for where a step goes

### Inputs and Combine differ in when steps run, not in what they hold

An input is linear data, one channel, as stacked. Most of its steps need
the whole image or take long: tools, deconvolution, background extraction,
color calibration. Preparing a picture runs them once and keeps the result
in the store; only the stretch, and in some cases the background's
strength, are drawn live. Combine is display values after each input's
stretch, and the compositor draws the whole stack again on every frame,
with each layer's steps, masks and blends.

An input and a layer are the same kind of thing: a source with a chain of
steps. An input's source is a stack; a layer's is an input's result, a
file, a tool's result, or, for a group, what its members make. A layer adds
what an input lacks: a color, a blend, an opacity and a place in the stack.
Star removal on an input makes a stars input; on a layer or a group it adds
a “Stars it took out” layer above. Decided on 2026-12-01: any adjustment
can go anywhere, and the tree keeps its sections, which read well, over
the one model. What stays apart is when steps run: an input starts from
linear samples, so its linear steps run when the picture is prepared, and
a change to it reaches every layer that shows it.

### The rule

Steps are of two kinds, by what they work on:

- **Linear steps** work on linear samples, before the stretch: tools,
  deconvolution, background extraction, color calibration, continuum
  subtraction. They run when the picture is prepared.
- **Display steps** work on display values, after the stretch:
  adjustments (Exposure, Curves, Saturation, Green reduction), Tone and
  color, the color mixer and grading, the Tone curve, white balance,
  unsharp mask. The canvas draws them live.

A tool is a linear step on an input, and a display step anywhere in
Combine: on a layer or a group it reads what that layer or group shows, as
it does now, and its result is kept as a late tool's is.

Every step can sit in each of these places, with an optional mask:

| Place | What it changes | Linear steps | Display steps |
|---|---|---|---|
| An input, before its stretch | The input, wherever it is shown | Yes | No |
| An input, after its stretch | The input, wherever it is shown | No | Yes |
| A layer | That layer only | Tools | Yes |
| A group | What its members make together | Tools | Yes |
| The stack, between layers | Everything beneath it in its group | Tools | Adjustments |
| The picture | The whole picture | Tools on top | Yes |

Inputs come in groups too: a color group such as red, green and blue
together, or the lines, and the stars a group's star removal took out (the
RGB stars). These groups take the same steps a group of layers does, each
with a mask: an adjustment or a tool in an input group changes what its
members make together, before any layer shows them. A group's linear step
runs when the picture is prepared; its display steps are drawn live.

### Masks on an input's linear steps

A linear step on an input takes the same masks as a layer's step: painted,
by brightness, or shared. Preparing the picture runs the step as now, then
mixes its result with the step's input through the mask:
`result = mix(after, before, mask)`, so where the mask covers, the input
keeps its pixels from before the step. A tool's kept result is the tool's
output before the mask, so changing the mask prepares the picture again
without running the tool. A mask by brightness reads the input's samples
before the step, on the step's own range. The mask is part of the input's
steps in the store's key, as a Background extraction's settings are.
Stars inputs are inputs, so a stars set's tools take masks too.

On the canvas, an input's step row offers the mask brush and the Range
mask controls, as a layer's step does; the painted strokes are in document
pixels, which an input's samples share since the stacks are registered to
the reference. Until the picture is prepared again, the input's pane shows
the result without the new mask, and its label says the mask is not
applied yet.

### Display steps on an input

An input's display steps come after its stretch and apply wherever the
input is shown: the canvas draws them as if each layer showing the input
had them first among its own steps. They are Stretch-stage steps with the
input's band, listed after its Stretch steps, so a document keeps one list
per input in run order. Saturation and the other color steps read the
layer's color, so on an input they are offered only where they make sense
for one channel (Exposure, Curves, Tone curve, unsharp mask).

### Tools between layers

A tool step between layers runs on what the layers beneath it, in its
group, make together, and its result replaces that, as an adjustment
between layers changes it. Its result is kept as a late tool's is, named by
the steps beneath it, so a change above it does not run it again and a
change beneath it does. Seiza's compositor already has `LayerKind::Step` for
a step in the stack; the scene builds its input from the stack beneath,
as for a group's tool.

### Moving steps

Every drag shows where the step will go and what it will change:

- A line in a gap: the step becomes a step of the stack there, changing
  everything beneath it in that group.
- A lit row: the step becomes that layer's or that group's own.
- A note beside the pointer says it in words, such as “R stars only” or
  “every layer beneath, in RGB stars”.
- A drop that changes nothing, such as a group's own step dropped on its
  group, is not marked.

A step keeps its place in its new owner's list by where it is dropped, as an
input's steps now do.

A right click on any step's row opens a menu with what the step can do
where it is: turn it off or on, add, edit or remove its mask, move it to
its layer, its group or the stack, duplicate it, and remove it. The menu
lists only the places the rule allows for the step's kind.

### Choosing what a step applies to

A layer's own adjustment or tool, an adjustment layer, and a step layer
such as Tone or a tool layer show **Applies to** in the inspector, with the
places the step can go from where it is:

- **<layer> only**: the own step of the layer it belongs to, or of the
  layer beneath it in its group;
- **All of <group>**: the own step of the group it is in, which changes
  the group's members blended together;
- **Beneath it in <group>**: a layer of that group, which changes the
  members beneath it;
- **Everything beneath**: a layer of the stack in no group, right above the
  outermost group it was in.

Every operation is offered all four (`can_be_own`). A step that reads more
than a pixel, such
as white balance, Tone or an output stretch, is drawn over its layer or
its group alone: the scene pushes it inside the group, before the group
ends, as it wraps a layer with such a step in a group of its own. The step keeps its
id, settings, mask and opacity; `Document::set_step_scope` makes each move
from `detach_adjustment` and `attach_adjustment`.

A step of the inputs shows **Applies to** as well, and the step menu lists
every choice but the one in use for any step (`studio/app/src/controls/scope.rs`).
A step's band holds the
choice (`InputScope`, `input_scope.rs`):

| Step | One input | Its group | Every input |
|---|---|---|---|
| Adjustment (Exposure, Curves…) after the stretch | Yes | Color group, or a group's stars (`rgb@stars`) | Yes, stars and lines too |
| Tool, Deconvolution | Yes, stars too | Color group or a group's stars: a tool runs on the inputs combined | Yes: on each input alone, stars too |
| Stretch, Background extraction, others | Their own choice: **Settings for** | No | No |

Decided on 2026-12-01: the stars and lines a tool took out are inputs like
any other, and differ only in where their samples come from. The stars a
star removal took out of a color group's inputs are a group of their own,
named by the group and `@stars`, so a step can apply to all of R, G and B
stars. An adjustment for every input adds to each input's own adjustments,
the stars' among them; it does not give way to an input's own one, as a
shared stretch does.

A star removal can keep parts of what it separates apart from the stars:
the Seiza star removal model's halos, spikes and galaxies are the inputs
`<input>@halos`, `<input>@spikes` and `<input>@galaxies` when the step's
**Separate halos**, **Separate spikes** or **Separate galaxies** setting
is on. The model's own shares decide the split: the starless image, the
stars and the parts kept apart add back to the input. A part differs from
the stars in two ways. No Linear step runs on it (`changes_input` is false
for `InputName::is_star_part`): a tool or a deconvolution is made for an
image of stars or of sky, and a part is neither. A Star stretch stretches
the stars alone. A part is stretched and scaled as the input it was taken
out of (`InputName::taken_out_of`), and its plane stretched for display is
made as the stars' is. The parts travel beside the stars as `StarParts`
(`star_parts.rs`) through the tool chain and its cache, where each is a
file beside `stars.fits`. A tool that separates nothing returns none, so
only the Seiza model fills them.

What a star removal took out has samples exactly where its stack has, so
`Bands::drawn_together` lists a color's channels by kind: the stacks in
one list, their stars in another, each part in its own. With one list of
them all, every layer of a three-stack color would need a sample of up to
fifteen channels to be drawn, and Seiza's GPU compositor checks at most
eight for a layer. A list that lacks one of the color's stacks takes a
channel of that stack, so each layer is still drawn only where every stack
of its color has a sample.

**Where things are (2026-12-01 refactor).** A new operation is one entry
in `STEP_OPERATIONS` (`studio/step_defaults.rs`): its name, where a new
step's settings come from, and what a render does for it; its controls and
starting settings are asked by name, and tests fail when either is
missing. What an input's name says, a stack or an input a tool made from
one, is asked through the `InputName` trait (`studio/input_name.rs`); no
code reads the `@stars` or `@line` suffix itself. What a step applies to
is a `StepTarget`, the only such type outside the core crate. Preparing a
store runs each kind of Linear step in a method of `Run`
(`channels.rs`). The scene's tests, star planes and masks are
`scene_tests.rs`, `scene_stars.rs` and `scene_masks.rs`; the inspector's
step controls, inputs and step panel are `inspect_controls.rs`,
`inspect_input.rs` and `inspect_step.rs`; the tree draws every step's row
with `step_row`. A document still keeps a step in three places (a step of the
inputs, a layer's own step, an adjustment layer), and that is kept on
purpose. The place is what the step applies to: an adjustment layer's place
in the stack is the layers beneath it, which no list of steps apart from
the layers can say. One record does hold every step, a `StepRecord`. The
one difference is that an adjustment layer keeps its step's switch,
opacity and mask as the layer's own, so every part that treats layers
alike (the eye, the masks section, clipping, the brush) treats it as a
layer. Moving them onto the step would put a special case in each of
those parts in place of the three that exist. The seam is closed in the
document instead: `set_step_enabled`, `set_step_opacity` and
`step_mask_mut` write to whichever keeps them, and `step_as_applied` reads
the step with the ones in force, so no caller adapts one form to the
other. The format is unchanged. The Linear fit
is still PSF Guard's and belongs in Seiza.

The control socket has `step_targets`, `set_step_target` and
`set_stretch_place`, and `combined` on `set_step` and `add_step`; the MCP
server has `studio_step_targets`, `studio_set_step_target` and
`studio_set_stretch_place`. For linked stretches it has `link_stretches`
and `unlink_stretch`, and `stretch_links` in `state`; the MCP server has
`studio_link_stretches` and `studio_unlink_stretch`. See
[Linked stretches](#linked-stretches). For a Star removal step's
**Removes stars** choice it has `set_star_removal_runs`, and the MCP server has
`studio_set_star_removal_runs`. See
[Star removal before or after the stretch](#star-removal-before-or-after-the-stretch).

**Linear combine.** A picture's inputs are usually stretched
one by one and then combined. The other order, combining linear inputs and
stretching the result, needed nothing new to draw: an input with no Stretch
step that is on stays linear under an Output stretch.

Two things make it a choice a person can make:

- `Document::set_stretch_after_combining` moves the stretch between the
  two places for a group of layers that shows a whole group of channel
  stacks and nothing else (`stacks_combined_by`). After combining, each
  input's Stretch steps are off and the group has an Output stretch of its
  own; the other way round, the reverse. Steps are turned off, not
  removed, so the choice goes back and forth. The group's inspector has
  it as **Stretch**: **Each input** or **After combining**.
- A **Linear fit** step (`flow_operations::LINEAR_FIT`, band a group of
  stacks, no settings) brings each input of the group to the levels of the
  group's middle input (`fit_reference`: green, or H-alpha). Preparing a
  store runs it on the reference grid (`LinearStep::LinearFit`), and every
  input of the group, the reference too, has a state after it.
  `crate::linear_fit` finds the line by least squares through the means of
  8 by 8 blocks, then again without the blocks far from it. Fitting the
  pixels was tried first and dimmed the fitted channel on a real picture:
  noise in the channel being fitted flattens a least-squares line.
  The line's gain is the least-squares one. Since 2026-12-10 its offset
  is the one that brings the channel's sky onto the reference's sky
  (`sky_level`: the level under which 2% of the block means lie, raised
  by 2.054 times the blocks' noise, which is measured from the
  differences of neighbouring blocks). See
  [The sky of a fitted line](#linear-fit-and-the-sky-of-a-fitted-line).
  The fit is PSF Guard's own until it has settled; it belongs in Seiza.

Color calibration adjusts after the fit. It measures red, green and blue
on the stacks, which have their stars, and its gain for a channel is what
that channel's light becomes, as stacked. A Linear fit multiplied the
channel's states from its step on by a gain of its own, so
`RegisteredChannels::scale_channel` multiplies those states by
calibration's gain over the fit's (`fitted_gains`): the fit's gain is
taken back out and its offset, which levels the sky, stays. With both on,
the colors are calibration's. The switch does not add a Linear fit; a
person adds it from **Step**.

**One way to add, scope and show a step (2026-12-01).** A document keeps a
step in three forms: a step of the inputs with a band, a layer's own step,
and an adjustment layer. `StepTarget` (`studio/step_target.rs`) covers all
three: one input, a group of inputs, every input, one layer or group of
layers, or the layers beneath. `Document::add_step` puts a new step where
one of its kind goes; `step_targets` lists where a step can apply, with the
labels a person reads, and `set_step_target` moves it. PSF Studio's menus,
**Applies to**, a step dropped on a layer, and the control socket's
`add_step` and `add_tool` call these, so none of them places a step by its
own rule. The inspector shows a step with one function (`inspect_step`),
whichever form holds it.

An input takes every step a layer takes after its stretch
(`addable_picture_steps`). The scene draws the canvas's own adjustments
(Exposure, Curves, Saturation, Green reduction) as own adjustments of the
entry, and every other one through `push_own_step_layer`, which a layer, a
group of layers, a file layer and an input share: the entry and its steps
are a group, and each step runs over what is in the group before it.

An adjustment for a group of inputs changes each input on its own unless
it is set to work on them combined (`StepRecord::combined`, **Works on** in
the inspector; off for a new step, decided on 2026-12-01 after trying it
always on). Set so, it is drawn once, on what the group's
inputs make together, where a group of layers shows them all and nothing
else (`Document::inputs_shown_together`): the scene pushes it at that
group's end, before the group's own steps, and leaves it out of each
member layer. A color step such as Saturation or
White balance then works on the color image, as a group of layers' own
step does and as a tool on a group of inputs does. Where no such group of
layers is drawn (the layers are apart, another layer shares their group,
or a pane shows one input alone) the adjustment is applied to each input
on its own, as before. The step's inspector says which applies. The tree
shows a shadow of such a step under the group of layers it is drawn on
(`Document::combined_steps_on`, `combined_step_shadows` in the app's
`tree.rs`): a dimmed row that selects the step under its first input, where
its settings are. The shadow is the app's alone and is no `Row` of the
tree.

Linear tools run their passes through one helper (`run_passes` in
`channels.rs`): one input, a group's inputs combined (`color_image`), and
stars. The mix through a step's mask is `keep_covered` for all three, and
a tool on a layer runs its passes through the same `tool_passes`. The
three branches of `prepare` remain, because what each result is kept
under, and whether a tool joins a chain in hand, differ by place.

One table says which stacks go together (`STACK_GROUPS` in
`studio/input_scope.rs`): red, green and blue, and the lines. Nothing else
names an input to decide what it is grouped with: code asks
`input_group_members`, `input_group_of` or `nesting_group`. An input a tool
made from a stack is grouped as its stack is, whatever made it: `rgb@stars`
is the stars of red, green and blue, and `lines@line` the lines with their
continuum subtracted. A group of two members is a group; a tool that runs
on a group's inputs combined repeats the last of two to fill a color
image.

A Star stretch is a step of the stars it stretches (2026-12-01): its band
is one stars input, or a group of stars, whose stars it stretches over one
range so each star keeps its color. Before, the step had no band and
belonged by rule to the stars of red, green and blue; a document read with
such a step gives it the band `rgb@stars`. `star_stretch_step` finds the
step for some stars, an input's own before its group's, and
`star_stretch_members` the stars a step stretches together. The plane of
stretched stars reads those inputs and their stars, however many there
are. **Applies to** on the step chooses one input's stars or the group's;
it is never for every input.

The tree nests a group's inputs as it nests a group's layers
(`nesting_group`, `Row::InputGroup`): the group's row, then each input,
indented. Each input lists every step that runs on it, in the order they
run, the group's and every input's among them, so position always means
run order. A shared step is marked with ⇉ in place of ↳ and says what it
applies to; selecting it under any input selects the one step. An earlier
build listed a group's steps once, above its inputs, which read as if
they ran after each input's stretch. A group of one input in the picture
is not drawn as a group. **Inputs follow their channel cards**, a setting
of PSF Guard's color previews that Studio only keeps, is no row.

**Stars from another program.** A stack's stars removed elsewhere become
the stack's stars input
(`<input>@stars`), as a Studio star removal's would, so every feature for
stars applies to them. `PrepareStack::stars` marks the file; the sources
folder records it (`"stars": true`), and a file named with the word
`stars` is marked by its name (`is_stars_file_name`). `prepare_store`
splits marked files from the stacks and `RegisteredChannels::prepare_on`
takes them as `StarsFile`s: each belongs to the stack of its role, must be
that stack's size, and is placed on the grid with the stack's transform,
so a stars file is the stars of a starless stack from the same run. Two
things follow from that:

- Registration measures the starless stack with its stars added back,
  since a starless frame has too few stars to match.
- A stack with no stars file is put first, so the grid and the plate
  solve come from a stack with stars; a stack named `starless` with no
  stars file goes after the others, and the error explains the pairing.

The stars become a track (`star_tracks`) as a star removal's would, so
steps on stars run on them; their store key is the file's
(`channel_keys` lists them as taken from "the stars file"). **Add input
from a file…** adds one to a picture opened from files;
`take_file_channels` refuses stars of a channel the picture has no input
for, or has stars for already.

A tool or a deconvolution runs on stars as on a stack. Preparing a store
keeps the stars a star removal took out of each channel as a track of
their own from that step on (`RegisteredChannels::prepare`), and a
`LinearStep` with `stars` set runs on those tracks: one set alone, or a
group's combined into one color image. The result is a state of the stars
channel, kept in the store as a stack's states are, so the canvas draws
the stars after it; the stars' store key adds their own steps to what they
were taken from (`channel_keys`). A step on stars placed before the star
removal that takes them out has nothing to run on and is passed over; a
new one goes after that removal (`new_tool_step_index`). A tool or a
deconvolution for every input runs on each stack and on the stars of each,
one at a time; PSF Guard's settings have no place for it, so it stays
Studio's own.

A tool on a layer reads the layer at full strength, without the layer's
mask, clipping, opacity or blend (`late_tools::tool_reads`), since they
decide how the layer joins the picture after the tool.

A mask stroke on any layer beneath a tool on the picture, or beneath a
tool layer, does change that tool's input, so automatic runs also wait
while the mask brush or a gradient is in hand on a row with a mask, or the
heal or protect tool is (`Studio::editing_by_hand`). The tools run once
when the tool is put down or another row is selected.

A change to a linear step prepares the picture again, keeping the tools'
results; a display step's change is drawn at once. The tree shows the two
kinds apart under an input: the linear steps, the stretch, then the display
steps.

## The tile store

A picture's prepared pixels are in one tile store, a `.pgtiles` file
(`crates/shared/psf-studio-core/src/studio/store.rs`).

One file per image.

- A short header in JSON: the image's shape and domain, the tile size, the
  sample format, a key for what the store was made from, and each level's
  size and offset.
- Then each level's samples, the image first. A level is stored tile by
  tile; a tile is 512 pixels a side, less at the right and bottom edges,
  with its samples row-major and channel-interleaved. A tile's offset
  follows from the level's size, so the file has no index.
- Each further level halves the one before it, leaving out samples that are
  not finite, so a registration border does not darken the pyramid. The last
  level fits in one tile.
- Samples are 32-bit floats, or 16-bit floats at half the size.

A store is written beside its final path and moved into place when it is
complete. A failed write removes the partial file and leaves an existing
store as it was.

- The pyramid costs one third more disk.
- 32-bit floats are for linear results, where faint signal matters. 16-bit
  floats hold about three significant digits.

### Memory and very large images

Nothing in the scaffolding takes a whole image. Three rules:

1. **Everything reads by region.** A source, a cached result, an edited file
   and a chain of steps all answer the same request: the samples of one
   region. A step applied to a source is itself such a reader. It asks its
   source for the region grown by its padding, applies, and cuts the padding
   off. Stages stack this way, and no stage holds more than the block it is
   working on.
2. **Every read has a price before it runs.** A reader reports the peak
   bytes a region will need: the block, the result, and the step's working
   copies. Seiza's deconvolution holds about eight copies of its input.
3. **A read over budget is cut into tiles.** Each tile is read with its own
   padding and written into the result, so the whole equals an uncut read.
   If one tile of the smallest size still exceeds the budget, the read is
   refused with both numbers. Nothing falls back to loading the image.

`crates/shared/psf-studio-core/src/image_steps/` has the types these rules use:
`ImageShape`, `Region`, `Domain`, `Mask`, and the `RegionOperation`
contract with `region_mismatch`, the check that a region's result equals
the same pixels of the whole image's result. A Seiza step is wrapped in a
`RegionOperation` and tested with `region_mismatch` before a region of its
result is relied on.

### Live background strength

A person moves the strength of Background extraction and the canvas
follows at once, with no refit:

- Preparation keeps two planes per channel on the reference grid: the
  channel before the step, and corrected in full. The tile store names the
  corrected plane after the step, such as `red@step-<id>` (see “Each tool
  is a step”).
- Seiza's correction changes each sample in proportion to the strength,
  in Subtract and in Divide, and resampling keeps proportions. So the
  channel at any strength is a blend of its two planes. A test compares
  the blend with correcting at that strength and placing the result:
  they agree to 2e-6 on samples near 0.2.
- The canvas blends the two planes in the layer shader, before the
  stretch. The slider writes `strength` into the step's settings, which
  are PSF Guard's, so the document still reads back as a setup.
- The stretch is analysed again from the blended samples when the
  strength changes, because the stretch is applied to corrected data.

The cost is memory and disk, and it covers one setting. A step whose
result is not in proportion to its setting cannot be made live this way.

## The canvas and the display

### Responsiveness targets

Performance is the main reason PSF Studio exists. These are the targets a
change to the canvas is held to:

| Action | Target |
|---|---|
| Light-step slider on a 4K view | every display frame, under 16 ms |
| Brush stroke to visible mask | under 10 ms |
| Pan and zoom on a 600-megapixel mosaic | no blank tiles at normal speed; sharp within 100 ms |
| Heavy-step slider on the preview crop | first result within 1 s where the tool allows |
| Step view change, cached | under 100 ms |
| Open a document, local | proxy visible within 2 s |

### How the canvas reaches the screen

The canvas has a surface of its own, apart from GPUI's. GPUI does not manage
color for an application and its own targets are 8-bit, so a canvas drawn
into GPUI's target could show neither a wide gamut nor HDR.

- **macOS:** a native Metal surface (GPUI's `NativeView`), 16-bit float in
  extended Display P3. The canvas converts from the working space to
  Display P3 only and the system converts to the display's profile, so
  moving the window between displays needs no work.
- **Windows:** the canvas presents to a swap chain of its own: half floats
  in scRGB, which Windows shows in HDR and in the display's whole gamut.
  The swap chain belongs to a DirectComposition surface that GPUI shows
  beneath the window's content wherever the canvas's element is painted
  (`composed_canvas.rs`). Upstream GPUI composites such a view only on
  macOS. Studio pins [GPUI 0.3.0 with the Windows patch](https://github.com/theatrus/gpui/commit/1c78f1024afcc6884fa678842778eb06697e57f5).
  The patch attaches the surface to the window and clips it in the
  Direct3D 11 renderer. The render
  thread reads the display's state once a second: SDR white is drawn at
  the display's SDR white level, and the picture is mapped into Display P3
  when the display is in HDR mode and shows that gamut, into sRGB
  otherwise.
- **Linux**, a GPU without DirectX 12, a window GPUI does not draw through
  DirectComposition, and `--output srgb8`: wgpu renders into an offscreen
  sRGB texture, and the render thread reads the latest frame back as BGRA
  for GPUI to draw.

The canvas is drawn on a thread of its own. Drawn on GPUI's thread, each
frame waited up to 15 ms for the display inside GPUI's paint, and tile
uploads ran there too.

### Findings a display transform must follow

Measured on macOS on 2026-11-24, for a transform from the working space to
a display's ICC profile done in the canvas's shader:

- **Curve, matrix, curve is exact enough,** and both display profiles here
  are of that kind. The curves need 32-bit float textures with linear
  filtering, which is an optional GPU feature; this Mac has it.
- A display profile built on a lookup table instead of curves, as some
  calibration tools write, still needs a 3D table, with shaping curves
  before and after it. That was not built.

Cost in the live canvas at 3840 × 2160: the transform adds 0.4 to 0.9 ms of
GPU time per frame (0.4 to 0.6 ms without, 0.8 to 1.6 ms with). A float
surface adds nothing measurable over an 8-bit one. The median frame interval
stayed at 16.7 ms in every mode.

1. **Color engines disagree near black.** Little CMS and macOS ColorSync
   agree to within rounding on the Pro Display XDR profile. On the 27GN950
   profile, whose curves are a plain power of 1.96, they differ by up to 4
   levels in dark channel values: for an sRGB value of 3, Little CMS gives 7
   and ColorSync gives 3. ColorSync appears to limit the curve's slope near
   black; that reading was not confirmed. Faint signal near black is what an
   astrophotographer stretches, so this is visible in exactly our images. If
   macOS converts for the surface and our own shader converts on other
   platforms, the same document will show different shadows on each.
2. **An 8-bit Display P3 surface clips.** Colors are cut to Display P3
   before the system converts them. For sRGB, Display P3 and Adobe RGB
   working spaces this changed no test color by more than one level on
   either display. For ProPhoto it changed 7% of the test colors on the Pro
   Display XDR (by up to 5 levels) and 25% on the 27GN950 (by up to 36),
   because that display shows colors outside Display P3. An extended-range
   float surface does not clip.

### A pane shows a place

A canvas pane shows a `Place`: the result up to and including a row. A
pane follows the selected row unless it is pinned, so there is one choice
to make, not one for what to edit and another for what to look at.

- An input's own row shows the input after every step of its own that is
  on (`Place::InputResult`); a step row shows the input after that step;
  the input's Stack row shows it as stacked (`Place::Input` with no step).
  An input with no steps is drawn the same on its own row and on Stack.
  The row before an input's own row, for a before and after, is its Stack.
- A layer row shows the stack up to that layer, or that layer alone.
  **Show: Stack | Only**, first in the layer's inspector, chooses which.
  A layer of one input shown alone is drawn in gray at full strength,
  without its color, opacity or blend mode, so its tones can be judged as
  the input's own. A group shown alone keeps its colors, as its members
  blend together (`ViewPlan::gray`).
- A row for one layer's own edit shows that layer alone, with its own
  edits up to and including that one (`Place::LayerEdit`). The row before
  it is the same layer without the edit, so a before and after of one edit
  compares like with like.
- A place before an input's stretch is drawn with the view stretch, and
  the pane's label has a marker that says so (`Place::stretch_shown`): see
  "Which stretch draws a pane". There is no separate stretch choice.

### Split panes

`Split` divides the canvas, and `panes` chooses each pane's place from the
selection:

| Split | Panes |
|---|---|
| Selected row and final picture (the default) | The picture as the selected row leaves it, and the final picture. |
| Before, selected row and final picture | The picture one row before the selected row, the picture as the selected row leaves it, and the final picture. |
| Wipe between before and selected row | Both in one pane, with a divider a person drags: one row before the selected row on its left, the selected row on its right. |
| Selected row only | The picture as the selected row leaves it. |
| Final picture only | The final picture, whichever row is selected. Added 2026-12-02; its stored value and control socket name is `final`. |

The stored values and the control socket's names (`one`, `with_picture`,
`before_and_after`, `wipe`, `final`) do not change with the labels.

Every split but Selected row only and Wipe ends with the final picture,
so an edit's effect on the result is always in view; the panes before it follow
the click. A pane is not repeated: with the final picture selected,
Selected row and final picture is one pane. Pinning a pane keeps it on a
place of the person's choice.

### The second window

Both windows draw from one renderer (`psf_studio_render::CanvasId`), so a
tile is loaded and uploaded once for both, and a frame of one canvas
keeps the tiles the other asked for. Each canvas has its own targets and
display transform.

One render thread draws both canvases. On Windows it reads each canvas's
SDR sRGB frame back and sends it to that window as a GPUI image. Each
window has one pending frame, which the render thread replaces if GPUI
has yet to take it.

On macOS the render thread draws a canvas's frame into a
texture of that canvas, the front, in one submission, and a present
thread per window copies the front to the window's surface
(`render/src/present.rs`). Taking a surface's next texture waits for its
display's refresh, so only that window's present thread waits, and a
60 Hz display does not slow a 120 Hz one. The render thread draws a
canvas again once its last frame is presented, or a quarter of a second
after it drew it when the window is covered and nothing is presented.

`wgpu` refuses to configure a surface while another thread submits work.
The render thread and the present threads therefore take turns
(`GpuTurn`): a thread holds the turn while it submits, a present thread
holds it while it configures its surface, and nobody holds it while
waiting for a display.

A surface whose window is covered has no texture. The present thread
then tries the same front again every 100 ms, so the frame shows as soon
as the window is uncovered.

### Which stretch draws a pane

Each pane's label has a marker of the stretch the pane is drawn with
(`StretchShown`):

| Marker | When | Look |
|---|---|---|
| **Document stretch** | Every input the pane draws has a Stretch step at that place, or is under an Output stretch the pane draws | Quiet |
| **View stretch** | No input the pane draws is stretched there, so each is drawn with the view stretch | Lit; click to open the View stretch panel |
| **Document + view stretch** | Some inputs are stretched there and some are not | Lit; click to open the View stretch panel |

A pane that draws no input, such as a mask, has no marker. The marker's
tooltip says how many inputs the view stretch draws and that the view
stretch is not saved or exported.

The panes are one size and share one pan and zoom: up to three in a row,
more in two rows. Each pane has a label in its corner and a Pin button that
keeps its place while the selection moves. The label also lists what the
pane leaves out, in a few words: the tools that have not run for the
current edits as “To run: …”, what else the pane does not draw as “Not
drawn: …” with the reason in brackets, and how many parts only an export
draws.

On the canvas, the panes share the uniform buffer, the stretch table and
the mask textures, so the renderer writes and submits each pane in turn
with a viewport and a scissor. The two are the same rectangle for a pane of
its own; for a wipe both scenes are laid out over the whole canvas and each
is cut at the divider. Each pane keeps its own stretch
analyses, because a pane before the background step and a pane after it
stretch different samples.

### The working space

Studio composes every picture in Rec. 2020's primaries on the sRGB curve
(Seiza's `WorkingSpace::Rec2020`), so no color a display can show is lost
before the picture reaches it: Saturation, Vibrance and narrowband hues
may go past sRGB and Display P3. A layer's color multiplies its band's
stretched values and the layers add, so layers whose colors add up to
white still do, and a calibrated picture keeps its balance. The canvas
maps the picture into the surface's primaries with Seiza's
`DISPLAY_SHADER`. On macOS the attached displays decide the surface
(`output_for` in `studio.rs`): `p3-extended` when one of them shows HDR,
`p3-8` when one shows Display P3, and `srgb8` otherwise; `--output`
chooses it instead. A color the display cannot show is desaturated toward
the gray of its own luminance until it fits, so it keeps its luminance and
hue.

### The histogram

The top of the inspector shows a histogram of what the selected row's pane
shows (`Studio::histogram_place`). The render thread samples that place on
the GPU, every step drawn as the canvas draws it, at the full-resolution
patches the combined picture is sampled at, and Studio only counts the
samples. Set `PSF_STUDIO_TIMING` to print where an edit's time goes.

### The tile cache keeps what a frame needs

**The tile cache keeps what a frame needs.** The GPU keeps at most 2 GB of
tiles. A tile takes 0.5 MB for each band at 16 bits and 1 MB at 32 bits, so
a picture with 30 bands on a 32-bit canvas has room for 68 tiles, fewer
than a large window shows with the ring of tiles around it. Until
than a large window shows with the ring of tiles around it.
`studio/render/src/plan.rs` sorts each frame's tiles:

- The cache never drops a tile the frame needs: the visible tiles, their
  coarser fallback, the tiles a sampling holds and the preview's. They may
  take the cache over its budget. A sampling holds the tiles of the next
  patches it reads, 16 at most, until it has drawn them.
- The ring past the view's edge is loaded only while the needed tiles
  leave room for it in the budget, and is the last thing dropped.
- Every other tile is dropped first, least recently drawn first.

The activity mark lists the tiles still loading by what waits for them: the
canvas, the sampling of the picture, the histogram, the loupe or a preview.
While the histogram waits, its line and the inspector show how many patches
are read, or that the canvas is not drawing. Set `PSF_STUDIO_TILE_CACHE_MB`
to try the canvas with a smaller cache.

### Scenes are built off the UI thread

An edit hands a copy of the document to the scene thread and returns at
once. That thread makes each band's stretch analysis, a layered stretch's
maps, Texture's noise measure and the output stretches resolved from the
picture, lists the planes the scenes read and wait for, then writes the
scenes for the render thread to draw. A newer edit replaces one the thread
has not started. Each scene records the place it was built for, and a
pane's label names that place, so the label matches the picture while a
newer scene is built.

- A row selected again draws with what it had before. The UI keeps the
  last four samplings of the combined picture. A plane worked out from the
  whole image that no scene reads any more stays for ten minutes after it
  was last read, as long as those planes together take no more than 1 GiB.
- The UI takes in what runs off its thread at a tick: built scenes, a
  sampling of the picture, a plane worked out. The tick runs every 250 ms,
  and at once when one of those has results (`TickWake`).
- A store a tool run prepared opens on a thread of its own. The canvas
  shows the picture it had until the store is open, then the new document
  and store together.

### The canvas corrects itself from the whole picture

**The canvas corrects itself from the whole picture.** The canvas keeps
its fast samples while a person edits. Once the picture and its steps
have stayed as they are for 0.7 s, Studio measures the whole picture in
the background (`studio/app/src/canvas/exact_resolve.rs`): the shared crate
renders the picture beneath the steps on the CPU and resolves the same
Output stretches and Texture's noise from every pixel. It then compares
the two:

- two resolutions of a stretch, by the largest difference between what
  they give for 4,096 grays from 0 to 1;
- two measures of the noise, by their difference as a share of the whole
  picture's.

When a stretch differs by more than 1/255, one step of an 8-bit display,
or the noise by more than 10%, the canvas draws with the whole picture's
values. They stay until the sampled picture or a step of the picture
changes, so the canvas does not go back and forth. Otherwise the canvas
keeps what the patches gave and nothing on screen changes. A measure for a
picture that has changed since is stopped. The control socket's
`resolve_parity` reports the last comparison. Not corrected yet: an Output
stretch with layers above it, whose canvas samples are already rendered on
the CPU, at the patches.

A measure belongs to what was measured: the sampled picture, the
picture's steps and the bands' samples. Which rows the panes show is not
part of it, so selecting another row does not render the whole picture
again. Studio keeps the measures of the last four pictures:

- When the panes change, a thread builds their scenes from the patches and
  from the kept measure and compares the two. This takes milliseconds, and
  the activity mark says “comparing the patches with the whole picture's
  measure”.
- Panes compared before, such as a row selected a second time, need no
  thread: the kept comparison stands.
- The whole picture is rendered again only when a pane asks for a resolve
  the kept measure lacks, such as the chain of Output stretches up to a
  step no pane showed before. What that render gives is added to the kept
  measure.
- A picture returned to, as after Undo, is compared with its kept measure.

**A sampling that the GPU does not return stops.** The canvas reads each
sampling's patches back from the GPU. A readback that fails is drawn
again; after three failures in a row, or three waits of 10 s with no
answer, the sampling stops (`Sampled::Failed` in
`studio/render/src/renderer.rs`) and the render thread draws nothing more
for it. The activity mark then reads **Not up to date** with the reason,
the histogram's note says why it is of the picture before the last
change, and the control socket's state lists it in `sampling_failed`. A
change to the picture starts a new sampling.

`psf-studio --parity-report <file>` writes how far Seiza's CPU render of
the combined picture is from the canvas's samples of the same 64 patches
on a real store. The difference is half-float rounding: a half float's
step at 0.5 is 4.9e-4.

### Finding clipped pixels, the loupe and the signal map

Two toggles in the toolbar show where the picture is clipped. Both count a
pixel as the histogram does: clipped to white when one of its channels is
within 1/1024 of the pane's peak, and clipped to black when every channel
is within 1/1024 of 0.

- **Clipping** draws each pane's picture gray and dim, with pixels clipped
  to white in red and pixels clipped to black in blue, so the two colors
  are the only ones on the canvas. A red mark is one screen pixel wider
  than what is clipped, so a single clipped pixel shows as three by three.
  The area around the picture is not marked. The marks are of the screen's
  pixels: zoomed out, several of the picture's pixels share one, and a
  small clipped core can average below the peak. Zoom in, or use the
  loupe, to check one.
- **Loupe** follows the pointer over a pane with a panel of the picture's
  own pixels: an 11 by 11 square around the pixel under the pointer, each
  drawn 12 points wide in its color, with a red edge when it is clipped to
  white and a blue edge when it is clipped to black. Beside it are the
  pixel's place in the document, its red, green and blue in the working
  space (a clipped channel in red or blue), whether it is clipped, and how
  many pixels of the square are. A click places the loupe as well. The
  render thread reads the square from the scene of the pane the pointer is
  over, at full resolution (`Renderer::sample_picture`, as the histogram's
  samples are read), so the values are the picture's at any zoom and
  follow a slider as it moves. It draws 257 pixels across and keeps the
  middle 11, so a step that reads other pixels, such as a heal or
  Clarity, has 128 pixels around the loupe to read; a heal that copies
  from further away reads as not healed, and a step with a Scale above
  128 reads what there is. They are what the canvas draws; an export
  draws on the CPU and can differ from the GPU in the third decimal place.
  A pixel whose color the picture's Color space lacks has a green edge and
  one only the screen lacks a yellow edge, by the Gamut view's rule
  (`psf-studio-scene`'s `pixel_color.rs`), and the pointed pixel's warning
  says how far past the gamut's edge it is.
  **Loupe numbers** adds the pixel's brightness, hue and saturation, its
  CIE 1931 x, y and Y and CIE 1976 L*, a* and b* for D65 white, the
  square's mean and spread, and a line for each stack with its sample and
  its signal to noise, which the render thread reads from the store's
  full-resolution file.
- **Signal to noise** draws a map of one stack's signal to noise over the
  picture in false color. The ratio is the sample less the sky, over the
  noise of one pixel: Seiza's `frame_noise` of the middle of 64 squares,
  and Seiza's `sky_level` of the quarter-resolution plane. Both are of the
  stack before any tool, or after background extraction when that comes
  first; noise reduction lowers the noise that can be measured and adds no
  light. A thread of its own measures them when a store opens. The map is a
  Pixel math step of Seiza's compositor that reads the stack's plane
  (`psf-studio-scene`'s `signal_map.rs`), so it follows the zoom, crop and
  turn. The canvas adds it to the picture it packs for the GPU and to
  nothing else: the document, the histogram, the loupe's own colors and
  exports do not have it. The loupe reads a second packing without it.

## Stretches and the range above white

### Above a stretch's white

A stack holds physical values, and a stretch works on values from 0 to 1.
Seiza's default range puts 1 at the 99.9th percentile, so one pixel in a
thousand is above it: the cores of stars and of a bright nebula.

The range stays where it was, so a curve means what it did. What changed
is what happens above the picture's Knee. Outside HDR the first stretch of
an input now continues as Seiza's tail with no headroom: a roll-off that
reaches white at the band's brightest sample. In an HDR picture the same
tail reaches the top of the headroom, as before.

- **The canvas** (`BandStretch::transfer_noting`) draws the first stretch
  as a `TailedCurve` whether or not the picture is HDR. The tail's white is
  the scale the band's tiles are divided by, which bands stretched together
  share. A generalized hyperbolic stretch's own HDR settings are left out
  of the roll-off: they have no sliders outside HDR.
- **Layered stretches.** The HDR layered stretch runs with no headroom, in
  a store's stretched planes and in PSF Guard's previews
  (`StackStretchRequest::config`). Seiza ended its tail at the brightest
  large structure, measured at a quarter of the resolution, which star
  cores are far above; theatrus/seiza#546 ends it at the brightest sample.
  The plain layered stretch runs as the HDR one without core compression,
  unless it compresses star cores itself, which the HDR one cannot do.
- **The turn.** With no headroom the tail turns from the curve's slope to
  its own within `seiza_stretch::ROLL_OFF_RELAX`, a quarter of a
  natural-log unit, and under a steep curve within less. At Seiza's
  default of 1 the tail was within a ten-thousandth of white for nearly
  every pixel above the range's white.

### The Star stretch's Preserve highlights

Seiza's star stretch, `g x / (1 + (g − 1) x)` with `g = 3^amount`, is run
on each channel. At the starting amount of 5 a star a tenth as bright as
the brightest is at 0.96 in every channel, so every bright star was white.

`preserve_highlights`, from 0 to 1 and 0.5 when a step does not give it,
keeps the curve up to a knee at `0.95 − 0.65 · preserve` of white and
rolls off above it to white at the brightest star
(`derived::star_sdr_curve`, the same tail with no headroom). At 0.5 a star
a tenth as bright as the brightest is at about 0.8. It is one curve per
channel, so it is drawn live on the canvas like the amount, and the plane
of stretched stars that Star reduction and the HDR boost read holds it too.

The curve is still run on each channel. It keeps the channels' difference
in a core, and it flattens a bright star's glow toward gray at a high
setting.

### Keep star color

A curve run on each channel draws a bright star's channels together, so
its core is white whatever its color. `keep_color` on a Star stretch, off
when a step does not give it, runs the curve on the brightest channel at
each pixel and gives the star one color (`derived::stretched_stars`):

1. The stars are found with Seiza's `StarPatches`, on the brightest channel
   as Seiza's star stretch draws it at its starting amount, so the same
   stars are found at any setting.
2. A star's color is the sum of each channel over all of the star but its
   core, the pixels above half of its peak, as shares of the brightest.
3. Every pixel of the star is the curve of its brightest channel times the
   star's share for the channel. A pixel of no star keeps its own
   proportion.

It is one color per star and not per pixel because of what three real
stacks, registered by PSF Studio, measure: red stars are 7% narrower than
green ones (10th to 90th percentile 0.75 to 1.19), red sits 0.35 px inward
of green at the left and right thirds of the frame, with 0.61 px RMS over
7,534 stars, and a core that clipped has the gains' tint. Per pixel, each
of those shows as a colored ring or a pink or cyan core.

The plane is worked out from the whole image, as with a Star reduction,
so the curve is not drawn live while this is on. Faint stars inside a
bright star's glow are part of its patch and take its color.

### Clipped star cores after color calibration

A star's core clips in the frames, at a different level in each channel
once the stack scales them, and color calibration's gains tint it.
`calibration::recolor_clipped` gives each clipped pixel the color of the
unclipped light around it (`seiza_compose::recolor_clipped`).

### A view with no stretch

A view stretch of None is now `Stretch::Unstretched`: the band after its
range's black, divided by its brightest sample, with no roll-off
(`BandStretch::transfer_noting`). `layer_stages` makes it only for
`PlannedStretch::Preview`; a Stretch step of None in the document is drawn
as before, since changing it would change pictures.

### The HDR range: mask, overlay and Compress highlights

Three parts treat the range above SDR white as part of the picture.

- **A mask by brightness** takes From and To up to `Document::peak()`:
  1 for an SDR picture, and for an HDR one the extended sRGB value of its
  headroom. The stored numbers are brightnesses of the picture, as
  before, so an SDR document reads the same. The sliders, the
  eyedropper, `set_range_mask` and the browser page all scale by the
  peak; the page's answer carries it as `range_mask.peak`.
- **In HDR range**, beside Clipping while HDR is on, draws the picture
  gray and colors each pixel with a channel above 1, amber just above
  white to magenta at the pane's peak. The present shader draws it
  (`display.x` is 2), as it draws Clipping; the two are not shown
  together. The control socket's name is `show_hdr_range`.
- **Compress highlights** is an adjustment drawn by Seiza's roll-off with
  a ceiling (`seiza_compose::roll_off::RollOff::ceiling`): everything
  above the knee comes under **Compress to**, a brightness of the
  picture from 0.25 to the peak of the most headroom, and each pixel
  keeps its color. **Knee** is a share of that level, from 0 to 0.99.
  It is for a bright range the Layered stretch's HDR controls do not
  bring down, and a mask by brightness limits it further. Its settings
  are `ceiling` and `knee` (`detail_steps.rs`).

### Above white: clip or roll off

A stretch ends under white, but the finished picture can still go past
it: layers that add, an Exposure, a white balance. The render clips each
channel at the picture's peak, which turns such a star core white.

The clip is the default. `Document::roll_off` is `None` for the clip, or the knee of a
roll-off as a share of the peak (0.3 to 0.95, 0.8 when turned on). The
inspector shows it as **Above white** under **HDR**, with a **Knee** slider
when it is **Roll off**; the control socket's `set_roll_off { knee }` sets
it, and `null` clips.

`Scene::picture` appends Seiza's `FinishKind::RollOff`
(`seiza_compose::roll_off`, theatrus/seiza#546) after the document's
Finish steps, so the canvas and `render_document` draw the same thing. The
pixel's brightest channel follows `start + room * (1 - exp(-(v - start) /
room))`, which leaves the knee with slope 1 and never reaches the peak,
and the other two channels are scaled by the same factor. Seiza sets the
peak the step works up to, so in an HDR picture the roll-off approaches
the top of the headroom.

Only the finished picture has the step. A view of an input, of a layer or
of the picture before a step does not, and neither does the scene the
canvas samples for output stretches and Texture, which come before it.

The web page for a Studio picture has no control for it and no edit
command; a picture saved with the roll-off is rendered with it.

### An input's stretch is a chain of Seiza's stretches

An input's stretch is its Stretch steps, in order. Each step holds one of
Seiza's stretches with its settings, in the JSON Seiza reads
(`seiza_stretch::StretchModel`): automatic midtones, median anchor,
masked, generalized hyperbolic (GHS), linear, asinh, asinh by percentiles,
midtones and none. An input may have several, such as an automatic stretch followed
by two GHS steps.

- **The canvas resolves the whole chain through Seiza.** Each stage is
  resolved from the input's samples as the stages before it left them,
  which is what Seiza's stretch stack does, and the chain becomes one
  lookup table per input. Nothing here reimplements a stretch.
- A shared mask reads each input through its whole chain.

### One source of starting values for every step

Every step takes its starting values from one module of the core crate,
`crates/shared/psf-studio-core/src/studio/step_defaults.rs`. The module answers
three questions for each operation:

- `starting_settings(operation)`: the settings a new step is written
  with, every setting written out.
- `filled_settings(operation, settings)`: a stored step's settings, with
  each setting the step leaves out given the value the step runs with.
- `step_setting(operation, settings, path)`: the value a step runs with
  for one setting. A slider shows this value.

Where Seiza defines a default, the module reads it from Seiza: it builds
Seiza's type, or reads the settings as Seiza's type, and writes the type
back as JSON. The module holds a table only for a value Seiza has no
default for, such as the amount of a Star stretch, and each table says why
it exists. Stretch models keep their own module, `stretch_defaults.rs`,
which the step module calls.

`STEP_OPERATIONS` lists every operation with where its values come from.
A test in the core crate and a test in PSF Studio fail when an operation
PSF Studio adds is not listed.

To add an operation, add it to `STEP_OPERATIONS` and to `fill_for`, and
make new steps with `starting_settings`. Do not write a default in an
inspector, in the canvas or in the code that runs the step.

The module also has the kind a new stretch starts as, which Seiza has no
default for:

- **An input's first Stretch step** starts as Layered, HDR
  (`STARTING_STRETCH_KIND`, `layered-hdr`) with Seiza's values. A new
  document's stretches are changed to it by
  `Document::use_starting_stretch`. In a picture with HDR off the stretch
  reaches no headroom: the canvas runs it with a headroom of 0, so the
  curve rolls off to SDR white, and clamps the result at white.
- **A Stretch step added after another stretch of the same input, and an
  Output stretch,** start as Generalized hyperbolic
  (`STARTING_LATER_STRETCH_KIND`, `ghs`). A layered stretch reads maps of
  the input as stacked, so the canvas draws it only as an input's first
  stretch and never as a stretch of the combined picture.
  `Document::new_stretch_settings(band)` chooses between the two, for the
  inspector's **Add stretch** and the control socket's `add_step`.

The view stretch is not a step and stays Automatic midtones.

Filling never rewrites a stored document. A store's record of the steps
it was prepared with is made from the settings as stored, so a document
saved with settings left out keeps its records.

PSF Guard's web UI reads the same values. It draws a control before it
can ask the server, so it reads them from a file in the frontend,
`static/src/generated/stepDefaults.json`, which `crates/guard/studio-pictures/src/web_step_defaults.rs`
writes from the core: the kind a new stretch starts as
(`stretch.starting_kind`), each stretch kind's starting model, deconvolution,
the Star stretch amount, continuum subtraction, background extraction and
each background model, color calibration and the narrowband balance. The
file holds no value of its own. The test
`the_committed_step_defaults_match_the_core` fails when the committed file
differs from the core, and its message gives the command that rewrites the
file:

```bash
PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults
```

The frontend reads the file only through `static/src/api/stepDefaults.ts`.
Its test fails when the web UI offers a stretch kind or a background model
that the file lacks. To give the web UI a new step, add the step's
starting settings to `web_step_defaults()`, rewrite the file, and read the
value through that module. Do not write a starting value in a component.
The server's stretch for a stack with none stored,
`default_linear_config()`, also reads the core's Auto MTF model. That
stretch and the stored default Color setup stay Auto MTF, so pictures that
already exist do not change; only a stretch a person adds starts as
Layered, HDR. PSF Guard's previews and color builds are SDR, so
`StackStretchRequest::config()` runs a Layered, HDR model with a headroom
of 0, as the canvas does with HDR off.

### One control schema for Studio and the web

The controls a person sets without a canvas tool are listed once, in
`crates/shared/psf-studio-core/src/studio/controls.rs`. PSF Studio's inspector
and PSF Guard's page for a picture both read it, so a control has one
label and one range.

- `step_controls(operation)` lists an operation's controls, or says why it
  has none (`StepControls::NoControls`). A control has an id, the key path
  of its setting (as `step_setting` takes one), a label, a heading, a kind
  and the conditions it is shown under.
- The kinds are a slider (`min`, `max`, `step`, the decimals and unit its
  value is shown with, whether it moves by ratio, whether it is a
  percentage), a choice (its values and labels) and a switch.
- A control is shown when every one of its conditions holds: another
  control of the step has, or has not, one of some values; a slider is
  above a value; a switch is on; the picture is HDR; the step is its
  input's first Stretch step. A choice can have conditions too: a layered
  stretch is offered only for an input's first Stretch step.
- `layer_controls()`, `opacity_control()`, `picture_controls()` and
  `range_mask_controls()` list a layer's controls, a step's opacity, the
  picture's HDR controls and the numbers of a mask by brightness.
- `shown_controls(operation, settings, context)` gives the controls a step
  shows now, `control_value` the value each shows, and `set_control` the
  step's settings after one is set. `set_control` writes a setting as the
  inspector's sliders write it: a stretch of another kind starts with that
  kind's values, a generalized hyperbolic stretch stays in the order Seiza
  asks for, a Deconvolution step is written whole, and the narrowband
  balance starts with Seiza's values when it is turned on.

The tables PSF Studio's sliders read are in the same file and nowhere
else: `STRETCHES`, `stretch_settings`, `amount_range`, `BALANCE_CONTROLS`,
`DECONVOLUTION_SETTINGS`, `COLOR_STRATEGIES`, `CURVE_CHANNELS`,
`MIXER_GROUPS`, `GRADING_GROUPS`, `HEADROOM`, `HDR_KNEE`, the range mask's
limits, and `PICTURE_STEPS`. `psf-studio-scene` re-exports them under the
names the inspector used, so the inspector's code did not change where it
reads a table. Where Seiza has a table of its own (Tone and color, the
color mixer and grading, the multiscale steps, a tone curve's regions),
the schema is built from Seiza's and holds no copy. Background
extraction's method and model settings come from
`psf_studio_core::background_method`.

`every_operation_has_controls_or_a_reason_for_none` fails when an
operation of `STEP_OPERATIONS` has neither controls nor a reason, and
`a_new_step_s_values_are_within_their_sliders` when a new step's value is
outside its slider.

The web reads the schema from `static/src/generated/stepControls.json`,
which `crates/guard/studio-pictures/src/web_step_defaults.rs` writes from `control_schema()` with the
step defaults file. `the_committed_step_controls_match_the_core` fails
when the committed file differs, and the same command rewrites both:

```bash
PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults
```

The frontend reads the file only through `static/src/api/stepControls.ts`.
The server lists, for each row, the ids of the controls the row shows and
their values; the page draws each from its entry in the file and does not
evaluate the conditions. To give a step a control, add it to
`step_controls`, teach `set_control` how the setting is written if it is
not a plain value at its key path, and rewrite the file. Do not write a
label or a range in the inspector or in a component.

The schema has no color control. A layer's color is set in PSF Studio.

### Output stretches

PSF Guard's output stretches stretch the combined picture, after the
layers are blended. Studio draws them as Finish steps, in their place among
the other Finish steps. **Add adjustment › Output stretch**, in the
layers list, adds one, a
generalized hyperbolic stretch to start with, and its controls are those of
an input's Stretch step with one more choice, **Channels**:

- **Linked:** one curve for red, green and blue.
- **Each channel:** a curve resolved for each channel, which neutralizes a
  colored background.
- **Luminance:** one curve for the Rec. 709 luminance; each pixel is scaled
  by one factor, kept in gamut, so its color holds.

These are Seiza's three color strategies. Seiza resolves each stretch; the
canvas draws the result as three rows of the stretch table, and the Finish
pass applies them. The luminance strategy's per-pixel scaling is the only
part the shader does itself, as Seiza's `map_luminance_pixel` does.

A stretch with explicit settings is resolved without the picture. One that
Seiza resolves from the picture's statistics (automatic midtones, median
anchor, asinh by percentiles) needs samples of the combined picture at full
resolution: a reduced level's samples are means, and a stretch resolved
from them would clip the shadows in the wrong place. The canvas first
resolves such a stretch from an eight-by-eight grid of 128-pixel patches,
and the whole-picture measure corrects it; an export measures the whole
picture. Each output stretch after the first is resolved from the samples
as the stretches before it left them, as Seiza's stretch stack does. A
layered stretch reads maps of an input as stacked, so it is never an
output stretch.

### HDR is a mode of the picture

**HDR.** HDR belongs to the whole picture: the top bar and the Final
picture's inspector have an HDR switch and a Headroom, 0 to 4 stops (2 to
start), and the inspector a Knee, which the document keeps. With HDR on, every stage may be brighter than
SDR white up to the headroom: the stretches, the combined picture and every
Finish step, and every view of the picture shows it so (Seiza's
`Picture::headroom`). HDR is a mode of the picture, not of one stretch:
every input's stretch follows it. Layered, HDR puts the brightest structure
there with its core compression; plain Layered becomes Layered, HDR
without core compression; any other stretch continues above the picture's
knee, three quarters of its output unless the Knee moves it, along Seiza's
`HdrTail`, up to the peak at the band's brightest sample. That brightest
sample is the scale the canvas draws the band with (bands stretched
together share theirs). It is usually far above the 1 of the stretch's
range, which a percentile sets, so a tail that ended at that 1 would put
every brighter pixel at the peak, flat. A lower knee gives a bright core
more of the headroom. While HDR is on, each Stretch step but Layered, HDR
and an input's first GHS step shows the Knee too.

A generalized hyperbolic stretch has HDR settings of its own (Seiza's
`GhsParams::headroom_start` and `headroom_strength`, read by
`HdrTail::resolve`). On an input's first Stretch step, while HDR is on, a
GHS stretch shows them under **HDR** in place of the Knee:

- **Headroom from**, 0 to 1, is a brightness the stretch receives,
  between its Black point (0) and its White point (1), like the Symmetry
  point, so its eyedropper sets it from the picture. Up to that brightness
  the curve is the GHS curve. Above it the curve continues into the headroom
  with the same value and slope, up to the input's brightest sample. Until
  it is set, the stretch leaves at the picture's Knee, and the slider shows
  the brightness where the curve reaches that Knee. Once set, it takes the
  Knee's place for this stretch: the two never both apply. **Use the
  picture's Knee** removes it.
- **Headroom amount**, 0 to 1 (1 to start), is the share of the picture's
  headroom, in stops, that the input's brightest sample reaches: 1 reaches
  the top, 0.5 half of the stops, and at 0 the sample ends at white and
  nothing in the input is brighter than white.

Neither is written until it is set, so a document from before them draws as
it did. They do not apply to a later Stretch step of the input, which
shapes the range up to white, or to a GHS output stretch, which stretches a
picture whose inputs are already in the headroom; those show no sliders for
them. The view stretch has none either. While HDR is off the step shows a
line that the two settings need an HDR picture.

A stretch after an HDR one shapes the range up to white and
keeps what is above it (`TransferStage::BelowWhite`). Tone and color keeps
the headroom, and Exposure and Whites put more there; the **Clipping**
toggle in the top bar marks what reaches the peak (see
[Finding clipped pixels, the loupe and the signal map](#finding-clipped-pixels-the-loupe-and-the-signal-map)). A document from when HDR was a switch of the Tone and color step
opens with that step's headroom as the picture's.

Above SDR white a value continues on the extended sRGB curve that macOS's
extended color spaces use, so two stops of headroom peaks at the value
whose light is four times SDR white's, about 1.82. Seiza's `Picture::peak`
gives the picture's peak. The canvas, the histogram and every export clip
values at the peak, so an SDR picture never shows above white, whatever
its blends or Saturation give. Curves shapes the values up to SDR white
and keeps what is above it (Seiza's `contrast_curve`). On an EDR
surface (`p3-extended`, as on a Pro Display XDR or a MacBook Pro's built-in
display) the canvas shows values above 1 brighter than white. Where the
canvas cannot, because its surface is SDR or the window's display does not
show HDR, an HDR picture has **Shown in SDR** beside the **HDR** button and
a note under the HDR controls (`Studio::hdr_warning`): the highlights are
clipped at white on screen and kept in the picture.
Export to a name ending `.avif` writes an HDR AVIF: the picture in linear
Rec. 2020 through the working space's ICC profile, PQ, 10 bits, with its
content light levels. A 32-bit float TIFF keeps the values above 1 as
they are. The histogram of an HDR picture counts clipping at the peak and
gives the share above SDR white apart.

### The layered stretch

Seiza's layered stretch treats large and fine structure apart, so it
needs more than each pixel. The canvas draws it live, through Seiza's
compositor: when Studio opens a store it reads every band at a quarter of
the resolution from the store's pyramid, and a layered stretch measures
its maps from that copy (the HDR core compression's base and the contrast
recovery's large-scale layer), again only when a setting that moves them
changes. The curve, the core compression, the HDR tail and the detail gain
are worked out per pixel, on the GPU for the canvas and on the CPU for an
export, so moving Black point, Background or Core compression redraws at
once. The HDR layered stretch reaches as far as the picture's headroom;
in an SDR picture it rolls off to white. Each band is stretched on its
own, so calibrated red, green and blue keep their balance through their
shared statistics. Two things a layered stretch reads need the whole
image at full resolution, so Studio works them out as tasks while a
person edits, with their progress in the status line: the fine blur that
star-core compression measures detail against, and, for red, green and
blue calibrated together, their luminance, which the stretch reads and
each channel then follows. Until a plane is done the canvas draws without
it; when it is, the canvas draws from a source that adds it to the
store's channels, its tiles load again, and exports read it too. On the
store's channels, its tiles load again, and exports read it too.

A band's stretch is resolved from samples of the band. When Studio opens a
store it reads patches spread across the image, which are fast but can
miss a small bright object, and then samples every band evenly over the
whole region every input covers as a task. When that is done the stretches
are resolved again from it and the canvas redraws.

### Sky floor and core compression on any stretch

- An input's stretch of any kind but the layered ones has a **Sky floor**,
  kept beside its model as `sky_floor` and applied after it:
  `(x − floor) / (1 − floor)`, the layered stretches' floor in an SDR
  picture. After an HDR stretch it shapes the range below white and keeps
  the headroom. PSF Guard's settings leave it out.
- A Stretch step that is not layered has **Core compression** (Amount,
  Threshold in sigmas, Size in pixels), kept beside its model as
  `core_compression`. Seiza's `ResolvedCore` takes the HDR layered
  stretch's compression on its own, and `TransferStage::Core` applies it
  before whatever stretch follows, reading a map of the blurred log
  measured from the band's quarter-resolution copy. With HDR the tail
  reaches the peak at the brightest value after the compression. The
  compression reads the input as stacked, so only an input's first Stretch
  step has it; the layered stretches, which read maps of the input too,
  are offered only there as well.
- The narrowband balance is drawn live: the scene thread resolves it from
  H-alpha, OIII and SII at a quarter of the resolution through their
  stretches, with Seiza's `balance_narrowband`, and each balanced
  channel's stretch ends with it (`TransferStage::Balance`). The green
  reduction is an adjustment layer (`Adjustment::GreenReduction`).

### The masked stretch

A masked stretch brightens an image in many small passes. Each pass
applies a midtones curve through a mask made from the image as the pass
found it, so a sample that is already bright moves less than a dark one:

```text
mtf(m, x) = (m − 1) x / ((2m − 1) x − m)
x ← x · x + (1 − x) · mtf(m, x)        one pass, on one channel
```

The faint parts rise about as far as an ordinary stretch takes them. The
bright parts never reach white, so a galaxy's core and the bright stars
keep their color and their structure. The result has less contrast than
an ordinary stretch, and a bright star is drawn as a small core in a wide
halo. It is rarely the only stretch of a picture.

- A new `seiza_stretch::StretchModel` kind, `masked`, with the
  settings `target_background` (the level the background is brought to,
  0.125 to start with), `iterations` (the number of passes, 100 to start
  with, at most 1,000), `clipping_fraction` (the share of samples the
  black point clips, 0.0005) and `background_low` and `background_high`
  (the background is the median of the samples between them once the
  black point is taken off, 0 and 0.05).
- Seiza resolves the stretch from samples of the whole image, as it
  resolves every other kind.
- Each pass sets its own strength. With a background `b`, a target `T`
  and `n` passes, pass `i` aims the background at
  `a = b + (T − b) / (n − i)` and uses the midtones value that takes `b`
  to `a`. The mask holds the background at `b · b + (1 − b) · a`, and
  the next pass starts from there.
- On one channel the mask is the channel, so the whole stretch is one
  curve of the sample's value. The resolved form is four numbers
  (`black`, `background`, `target`, `iterations`) and stays `Copy` in
  `ResolvedCurve`. On a large image Seiza reads the curve from a table.
- When the image has no sample between the background limits, or its
  background is already at the target, the curve only clips at the black
  point.

Because the stretch is a curve, Studio draws it live from the stretch
table like a generalized hyperbolic stretch. It can be an input's first
Stretch step, a later one, or an Output stretch. It does not need the
maps a layered stretch reads.

**A very dark background runs more passes.** A pass that lifts the
background too far at once falls where it should rise, and midtones come
out darker than the tones below them. A pass rises everywhere when its
midtones value is at least `(11 − 6√3) / 13`, about 0.0467. With 100
passes and a target of 0.125, the first pass is under that value once
the background is under about 0.000065 of white after the black point.
Seiza therefore runs the fewest passes with
which every pass rises, up to 1,000, so `iterations` is the least number
of passes and the resolved curve holds the number that runs. 1,000
passes rise everywhere down to a background of about 0.000006.

**Masked** is a kind of Stretch step: an input's first stretch, a later
one, or an Output stretch. Its controls are **Background**
(`target_background`, 0.05 to 0.5) and **Iterations** (`iterations`, 10
to 1,000, written as a whole number). The clipping fraction and the
background limits are stored with the step and have no control: their
ranges are too fine for a slider.

- **A first Masked stretch works on the input's whole range.** Every
  other kind resolves on a range whose white is the input's 99.9th
  percentile, which suits a curve that takes the brightest stars to
  white. On that range the sky of a deep stack is often above the masked
  stretch's target, and every bright star is already at white, so the
  stretch would only clip. A first Masked stretch divides the range by
  the input's brightest sample (`TransferStage::Scale`), and Seiza
  resolves it from the samples on that range
  (`BandStretch::masked_white`, `masked_analysis`). No sample of the
  input is then above white. Red, green and blue calibrated together
  share one range, whose white is the brightest sample of the three.
- **Red, green and blue calibrated together follow their luminance.**
  The curve is resolved from the luminance of the three inputs and maps
  that luminance. Each channel is then scaled as the luminance was, so a
  bright star keeps its color. An input that
  is not calibrated with the other two, and a later Masked stretch, are
  mapped by the curve itself. The other plain kinds on calibrated red,
  green and blue still map each channel by one shared curve. In the sky
  each channel follows the plain mean of the three instead, as under a
  Layered stretch. Luminance weighs green most, so green's noise moves
  with it while red's and blue's do not, and a gray sky came out with
  about 2% less green than red and blue, more where a channel is noisier.
- **It takes no core compression.** The stretch holds bright cores back
  itself, so the core compression controls are hidden for it
  (`takes_core_compression`).
- **In an HDR picture** a first Masked stretch continues above the
  picture's knee as every plain curve does, with its white at the
  picture's knee as every plain curve does, with its white at the
  brightest sample.
- **As a later Stretch step or an Output stretch** it resolves from what
  the steps before it drew, on the range they left, as every plain curve
  does.
- **The CPU and the GPU draw it alike.** The canvas reads it from the
  stretch table. The CPU compositor maps samples through Seiza's
  `PreparedCurve`, which reads the curve's table for a tile's worth of
  samples and keeps the newest tables, so a picture drawn tile by tile
  builds its table once.
- **On the web** a Studio picture's Stretch step offers Masked with the
  same controls, from `static/src/generated/stepControls.json`. The
  stretch stages of a processing setup do not offer it: PSF Guard's own
  color builds stretch a stack on the 99.9th percentile range, where a
  masked stretch only clips. They need the whole range first.

Keeping a bright area's color is the main reason to use the stretch on
color. On red, green and blue calibrated together, a Masked stretch
follows their shared luminance, as a layered stretch does. Passes masked
by each pixel's own intensity or value were measured, keep less color,
cost a step for each pass on each pixel, and are not planned.

The stage is `seiza_compose::TransferStage::LuminanceCurve`
(`LuminanceCurveStage`), with a GPU twin. A plain curve maps the
luminance held in another input, and the channel's sample is scaled as
the luminance was, both measured from the curve's black. Two limits
follow the layered stretch's color channel:

- Within one noise sigma of black the stage divides by that sigma, so
  the sky's noise is not multiplied into color.
- A channel that would pass the stage's peak is held at the peak. In an
  HDR picture the peak is above white, which gives a channel brighter
  than its luminance room.

Without the luminance input, a sample is mapped by the curve itself.
`BandStretch::transfer_noting` builds the stage for a first Masked
stretch of linked inputs, from `LinkedLuminance::masked_analysis`.

Masked color under a Layered, HDR luminance kept less color than
Layered, HDR color: a luminance layer scales each color pixel to the
luminance's brightness, and in a star or a bright core the Layered, HDR
luminance is brighter than the Masked color, so the scaled color passes
white in a channel. So the **LRGB** and **LRGB with emission lines**
recipes keep starting color inputs as Layered, HDR, and a person who wants
Masked on all four inputs chooses the recipe below.

#### The LRGB with a Masked stretch recipe

The recipe makes the parts of **LRGB**, then:

- changes the first Stretch step of luminance, red, green and blue to
  Masked with a Background of 0.20 (`MASKED_RECIPE_BACKGROUND`), every
  other setting at its starting value;
- adds a Curves layer on top of the picture at the amount a new Curves
  layer has, 0.5.

A new Curves layer darkens the tones below mid gray, and takes a sky of
0.20 to about 0.15, where the other kinds of stretch start the sky. A
Background of 0.125 under the same curve left the picture too dark, and
0.25 left the sky gray.

A first stretch that is already Masked keeps its settings, and a picture
with a Curves layer in no part gets no second one, so choosing the
recipe twice changes nothing the second time. Choosing another recipe
afterwards changes no step: the stretches stay Masked and the Curves
layer stays, as a star removal step stays when a recipe that needed it
is replaced. The recipe is the first that changes steps
(`RecipeSteps::MaskedWithCurves`; every other recipe is
`RecipeSteps::Kept`).

**Choosing a recipe asks first.** A recipe replaces layers, and this one
changes steps too, so Studio no longer applies a recipe on the first
click. In Picture setup each recipe is a card that is clickable as a
whole, and the card of the recipe in use shows **In use**. A click on a
card, or a pick in the **Recipe** menu above the layers, shows what the
recipe replaces (`Recipe::step_changes` adds the steps it changes) with
**Use this recipe** and **Cancel**. The web's **Recipe** dialog works the
same way: a click selects a recipe and **Use this recipe** sends
`choose_recipe`. The MCP server's `studio_use_recipe` and the
`choose_recipe` edit command still apply at once: the caller has already
chosen.

After a masked stretch the picture usually needs contrast. A person who
chooses Masked in a Stretch step gets no contrast step automatically.

### A second stretch under a mask

A core needs two stretches of the same linear input, joined through a
soft mask: the ordinary stretch outside the core and a gentler stretch
inside it. It is a layer, not a second curve in the Stretch step
(`second_stretch.rs` in `psf-studio-core`, `edge_match.rs` in
`psf-studio-scene`).

**A layer shows its input before the input's stretch.** A layer that
shows an input, or a group, has the setting **Input shown**
(`LayerRecord::before_stretch`). With **Before stretch**, and an
Output stretch of its own that is on, the layer is drawn with that
stretch alone:

- The plan marks the layer's channel (`ChannelPlan::before_stretch`)
  and leaves the input's Stretch steps out of it. The layer's own
  Output stretch then stretches the linear channel, as a group
  stretched after combining is stretched.
- The input's steps after its stretch are not drawn on the layer. They
  were set for the first stretch.
- With the layer's own stretch off, nothing would stretch the layer, so
  it shows the input after its Stretch steps as any layer does, and the
  setting is not offered.

A picture's layers already hold one plan for each layer, so two layers
of one input can be stretched differently with no second copy of the
input.

**The second stretch is the layer's own Output stretch, and the join is
the layer's mask.** The layer lies over the layer that shows the input
after its first stretch. The compositor mixes the two as
`(1 − w) · first + w · second`, where `w` is the layer's mask: any mask
a layer can have. The partial recipe **Second stretch for a bright
core** (`Document::add_core_stretch`) sets this up in the luminance
part:

- a layer right above the luminance layer, named for the input with
  "bright core", that shows the same input before its stretch;
- on it, an Output stretch that is a Masked stretch at a Background of
  0.125;
- a shared mask named "Bright core of" the input: the input as its
  first stretch draws it, at a Reach of 3, smoothed by 32 pixels. It is
  0.73 where the first stretch gives 0.9 and 0.13 where it gives 0.5.

A picture with no luminance part is not offered the recipe. The setting
works on a group too, so red, green and blue can be given a second
stretch by hand: a group of three layers with **Before stretch**
and an Output stretch of its own. No recipe makes that group yet.

When another partial recipe changes the luminance to another input, the
bright core layer and its mask change to that input with it.

**Match at the edge.** The two stretches must be equally bright where
the mask fades out, or the join shows as a ring. `match_at_edge` finds
the Background of the layer's Masked stretch at which they are:

1. It finds where the layer's mask is between 0.05 and 0.25. Smoothing
   the mask at full size would be most of the work, so it first renders
   the mask with no smoothing, shrinks it eight times, smooths that,
   and picks the 16 tiles of 256 pixels that look to have the most of
   the edge. It then renders the mask in those tiles as it is drawn,
   and keeps the pixels of the edge. It needs 64.
2. It renders those tiles of the picture up to the layer, with the
   layer at no opacity: the picture beneath. It takes the median
   brightness of the pixels it found.
3. It renders the same tiles with the layer over all of the picture, at
   one Background, and takes the median brightness of the same pixels.
   A higher Background gives a brighter layer, so the search narrows
   between a Background that was too dark and one that was too bright. It stops when the two medians are within 1/255 of each
   other, after eight Backgrounds, or at an end of the Background slider
   (0.05 to 0.50).

The stack is read and every stretch is resolved from the whole image, as
for an export, so the result does not depend on what the canvas shows.
That is done once for all the Backgrounds: a Background changes nothing
else that is resolved. A picture that is open in PSF Studio has most of
the stack read already, and the match starts from that
(`match_at_edge_of_open_picture`). The function changes nothing. PSF
Studio runs it only when a person or an assistant asks for it, on a
thread from a copy of the document, and sets the Background when it
ends; the line under the button shows the Background
and the brightness at the edge, or explains which way the layer still
differs when no Background in the slider's range matches. The control
socket has `set_before_stretch`, `match_edge` and `stop_match_edge`,
and `state` lists `second_stretches` and `edge_match`; the MCP server
has `studio_set_before_stretch` and `studio_match_edge`.

**A view of a layer's own step shows the layer without its mask.** The
samples a layer's own Output stretch is resolved from are read through
a view that ends at that step. That view used to apply the layer's
mask, so a masked layer's stretch was worked out from an image that was
black wherever the mask hid the layer. The scene now leaves the mask of
the layer out of any view that ends at one of the layer's own steps
(`without_the_mask_of_the_layer_edited`). This also changes what a
person sees when they select a layer's own step: all of the layer.

**Why a layer and not a second curve in the Stretch step.** The open
question was whether the second curve belongs in the Stretch step or in
a second stretch of the input that a layer shows through a mask. The
layer was chosen because:

- every kind of mask a layer can have joins the two stretches, with
  the mask's own controls and its own row in the tree;
- both stretches keep all of their settings, and each can be any kind;
- it needed no change to Seiza or to how a store is prepared;
- the first stretch, and everything that reads it, is unchanged.

What it costs: the input's steps after its stretch do not apply to the
second stretch, so a person adds the ones they want to the layer.

**Limits.**

- The web page does not offer the recipe, because Match at the edge is
  in PSF Studio only. A picture that has the layer is drawn the same
  on the web.
- Match at the edge sets one number, so the two stretches agree at one
  brightness. Across a wide edge they can still differ a little on
  either side of it.
- No recipe gives red, green and blue a second stretch as a group.

### Linked stretches

Any inputs can share one stretch, without being combined first.

A first stretch is resolved from its input's samples: its range and its
sky level are that input's. Linked inputs are resolved from their
samples together, so one range and one sky level serve them all, and an
input that is brighter everywhere stays brighter. This is the stretch of
a color image made from linear channels, for inputs that are still
apart.

**In the document.** Each linked input's first Stretch step lists the
group, itself included (`StepRecord::linked_inputs`,
`studio/stretch_links.rs`).

- `Document::stretch_links` gives the groups. An input is in a group
  while its first Stretch step is on and lists the group; a group has
  two or more inputs.
- `link_stretches` links inputs and gives every one the settings of the
  first input given: the kind of stretch, its settings, the sky floor
  and the core compression. An input already linked leaves its old
  group.
- `set_step_settings` on a linked step copies the new settings to the
  others (`follow_linked_stretch`), so the linked steps stay the same.
- `unlink_stretch` takes one input out. The input keeps its settings.
- History words the change once for the group: “Linked the stretches
  of Ha and OIII”, “Unlinked the stretch of SII”.

**Drawn.** `BandState::link` carries the group's number to the band
analysis. `Bands::stretches` pools the samples of bands with one number,
as it does for red, green and blue that color calibration matched, and
`range_reach` reads the same pooled range.

- A view of one linked input reads the other inputs' samples as well
  (`scene_sampled_at`), so an input alone is drawn as it is in the
  picture.
- A plane made from a band's samples, such as reduced stars or the
  luminance of calibrated color, is kept under the state without the
  link (`BandState::samples_state`), so linking does not make it again.
- Linked inputs share a range and a sky level only. Each keeps its own
  local maps for a layered stretch and its own brightest sample for a
  masked one, where calibrated red, green and blue share a luminance.

**In the app.** An input's first Stretch step has **Link with**: one
button for each other input, on while that input is linked. The control
socket has `link_stretches` and `unlink_stretch`, and `stretch_links`
in `state`; the MCP server has `studio_link_stretches` and
`studio_unlink_stretch`.

**Limits.**

- Red, green and blue that color calibration matched stay in that
  group. A link that includes one of them does not change how it is
  stretched.
- Only an input's first Stretch step is linked. An Output stretch is
  not.
- The stars a tool took out of an input are stretched as their input,
  linked or not.

**Decided 2026-12-10:** a link stays a list on each linked step, with
the settings copied so the steps stay equal. It does not become one
Stretch step for a group of inputs. Each input keeps a Stretch step of
its own under it in the tree, and unlinking leaves that step as it is.

### Faint light

A layered stretch places the median of an image at its Background, and
sets its black point by the lower-half noise: the spread of the samples
below the median. Measured on more than 50 real stacks, that spread is 1.1 to 1.6
times the noise of a pixel in most frames, and 2 to 12 times it where
nebulosity or a galaxy fills the frame. There the median lies in the
object, the spread measures the object's own structure, and the stretch
is weaker than the noise allows: faint light is drawn dark.

**Faint light** (`faint_light` of Seiza's `LayeredParams`, 0 to 1) moves
both numbers toward the sky: the median by its share of the way, and the
spread, on a logarithmic scale, toward that of the samples under the sky.
The sky is `seiza_stretch::sky_level`: the level 2% of the image's blocks
are under, with the blocks' noise added back. A sky at or above the
median changes nothing.

- Seiza's default is 0, and a stretch saved without the setting runs at
  0, so pictures that exist keep their look.
- A new layered stretch is written with 0.5
  (`stretch_defaults::STARTING_FAINT_LIGHT`), in PSF Studio and in PSF
  Guard's web editor.
- The scene reads each band's sky from the quarter-size plane it already
  keeps for the layered maps, in the state the stretch reads. Bands
  stretched together share the darkest of their skies, so one stretch
  still serves them all.
- A stretch of a whole image, as PSF Guard's previews and a preparation
  run it, measures the sky in Seiza.

Values tried on real stacks and kept: the Background stays 0.15 for a
faint object (at 0.20 and 0.25 the sky turned gray and bright cores
whitened); the Sky floor stays 0 (a floor clips what is under it before
anything else is done to the picture); and `scale_separation` is not set
by the object's size, since Contrast starts at 0.

## Processing tools

### Two rules from measuring a step on a crop

1. **`amount` is a blend.** The result at any `amount` equals the input plus
   `amount` times the difference to the result at `amount` 1, to within
   1.2 × 10⁻⁷. The canvas can apply `amount` as a light step from one cached
   result, so that slider never runs the step.
2. **A crop does not match the whole image.** The step takes its noise floor
   from the range of the samples it is given, and scales flux over those
   samples. A crop has a smaller range than the whole image, so the same
   settings damp it differently. On the test crop the preview differed from
   the same pixels of the whole-image result by 13% of what the step
   changed, and padding did not help. When the crop was given the whole
   image's noise floor, 8 pixels of padding brought the difference to 0.01%.

So a setting that only blends a step's output with its input belongs to the
live path, and a step is never resolved from a patch of the picture: its
statistics come from the whole image.

### Background extraction: one step with a method

Gradient correction is the Background extraction step, not a step beside
it. Both model the sky's background and subtract it while keeping its
level, and a second step would leave two that do one thing under two
names, each with its own protected regions, strength and place in the
order. The step has a **Method** instead:

- **Surface** is the fit PSF Guard has always made: a plane or a gentle
  curve through sample windows, chosen by held-out error.
- **Multiscale** is Seiza's `ModelConfig::Multiscale`: the background from
  the whole frame down to a scale, with stars and objects smaller than the
  scale left out. It follows a glow from one corner, which no low
  polynomial does. With a **reference image**, the model is of what the
  input has and the reference has not: see
  [A reference image](#a-reference-image).
- **GraXpert** is GraXpert's AI background model, run by GraXpert's own
  program: see [GraXpert as a method](#graxpert-as-a-method).

Surface and Multiscale are which model the step's `config.model` holds, so
nothing else about the step changes with either:

- The settings are PSF Guard's `StackBackgroundExtraction`, and
  `background_method` in the shared crate reads and writes them for
  Studio's controls. PSF Guard's color processing offers the same model
  under **Surface model**.
- The regions drawn with Protect are kept out of the cells the multiscale
  model measures, as they are kept out of the surface's samples.
- The fit is a `BackgroundFit` like any other: `backgrounds.json` records
  it, the store keeps the input before and after it, the canvas applies
  the strength, and an export renders the same planes.
- The step is part of an input's program (`changes_input`), and the
  program lists its settings, so the store's key changes with the method
  and with each of its settings. The model is in `seiza-background`, whose
  version the pinned Seiza gives.
- Changing the method or a setting is an edit of the step's settings: it
  is undone and saved like any other, and runs when the tools run.

The inspector shows three sliders for Multiscale, with Seiza's ranges:
Scale (1/64 to 1/2 of the frame's longer side, 1/8 to start), Smoothness (0
to 1, 0.5) and Object protection (0 to 1, 1).

GraXpert and a reference image are two keys beside PSF Guard's settings in
the step, `tool` and `reference` (`background_method::TOOL_KEY` and
`REFERENCE_KEY`). PSF Guard's `StackBackgroundExtraction` reads past both,
so its type, its validation and the identity of every color preview are as
they were. The step's program lists the whole settings, so the store's key
changes with either.

#### GraXpert as a method

GraXpert is both a method of the Background extraction step and a provider
of the processing tools. The two are one thing seen from two sides:

- **A provider**, because GraXpert is an external program, like RC-Astro's
  tools. `tools::steps` has a fourth category, **Background extraction**,
  which a chain runs first, with one provider, `graxpert`
  (`Engine::GraXpert`). Everything the tools already do then applies with
  no second mechanism: `LocalHost` and PSF Guard's workers find it, list
  it and say why it cannot run; a result is kept under
  `stack-previews/rc-astro/<id>`, by the image, GraXpert's version, its
  background model's version and the step's settings; a worker task
  carries it (`remote_work::graxpert`); and **Settings › Processing ›
  Processing tools** lists it.
- **A method**, because in a document the Background extraction step
  already has a strength, protected regions, a place in the order, and the
  input before and after it in the store. A separate tool step would be a
  second step that does the same thing under another name. So the step's
  method names the provider: its settings hold `tool: {"provider":
  "graxpert", "parameters": {...}}`, which is one step of a tool chain.
  When the store is prepared, each input the step is for runs through
  that one-step chain, in its own frame, and the result is the input
  corrected in full. The canvas blends it by the step's strength as it
  does a fit.

What follows from that:

- **Settings.** **Smoothing** (0 to 1, GraXpert's default 0) and
  **Correction** (Subtraction, or Division), which the schema lists as the
  parameters `smoothing` and `division`. PSF Guard's chain controls draw
  them from the schema: a number field and the checkbox **Correct by
  division**.
- **The exchange.** GraXpert rescales whatever it reads so its lowest
  sample is 0 and its highest 1, and clips its corrected image to that
  range. `tools::graxpert` therefore sends the input on that scale
  already, as a 32-bit FITS file, asks for the background model (`-bg`),
  and reads only the model back. It carries the model to the input's own
  scale and applies GraXpert's own rule there: subtract the model and add
  its mean, or multiply by the mean over the model. No sample of the input
  is clipped or rounded on the way. The run is `GraXpert -cli -cmd
  background-extraction <file> -output <name> -correction Subtraction
  -smoothing <0 to 1> -ai_version <version> -bg`; `-gpu` is left to
  GraXpert's own preference.
- **No download.** GraXpert downloads its background model from its own
  server the first time it needs one. PSF Guard and PSF Studio never start
  that: the provider is offered only when a model is in GraXpert's data
  folder (`bge-ai-models/<version>/model.onnx`), and a run asks for that
  version with `-ai_version`. Without one, the provider's reason says to
  run a background extraction in GraXpert once.
- **Finding it.** `PSF_GUARD_GRAXPERT` (a path, or `off`), then `PATH`,
  then the installers' own folders (`tools::graxpert::standard_installs`).
  A CLI worker also takes `--graxpert` and the `graxpert` key of its
  settings file.
- **Without tools.** A preparation with no tools leaves the step out, as
  it does a tool step, and the record beside the store does not list it,
  so Studio shows it as still to run. A picture whose GraXpert step this
  computer cannot run still opens.
- **Protected regions** do not apply: GraXpert's model takes no mask. The
  fit is not recorded in `backgrounds.json`; the step's two planes are.
- **In PSF Guard**, GraXpert is the **Background extraction** choice in a
  stack's processing tools and in each color input's. It is not offered
  for the color channels together. A document's GraXpert step converts to
  that chain step and back (`studio::tool_step`,
  `color_setup_from_document`).

#### A reference image

A Background extraction step with the Multiscale method can take a
reference image: another picture of the same sky that does not have the
picture's gradient, such as a wider field or a survey image. Seiza's
`fit_background_against_reference` then models what the input has and the
reference has not, so an object of any size stays, and the scale can be
much smaller.

- **The file.** A person chooses a FITS, XISF or TIFF file. Studio copies
  it into the picture's files folder under the name its content gives it,
  as a file layer's file is kept, and the step's settings record it as a
  `LayerFile` under `reference`. `Document::kept_files` lists it with the
  layers' files, so a workspace file and a picture saved to a server
  carry it.
- **Its plate solution** is the one in the file's header, when it has
  one. Otherwise Studio plate solves the copy from its stars when the file
  is chosen (`background_reference::solve`) and keeps the solve in the
  step's settings, under `reference.solution`, as a kept solve. The
  solution is then part of the document: undo, a workspace file and a
  server carry it with the file, and running the tools solves nothing. A
  file that has no solution and cannot be solved is refused when it is
  chosen, with the solver's reason, and leaves no copy.
- **The picture's plate solution** is the kept solve of its first stack,
  carried through the stack's layout, as color calibration reads it.
  Studio now also makes that solve when a step has a reference, where
  before it made it only for color calibration.
- **Placing.** `background_reference::place` resamples the reference onto
  the picture's grid with `seiza_stacking::reproject`, antialiased, with
  the pixels the reference does not cover left empty.
- **Fitting.** The fit is on the picture's grid, so an input still in its
  own frame is registered onto the grid first and stays there for the
  steps that follow. Both images are measured only on the pixels both
  have. The correction and its record are a `BackgroundFit` like any
  other, with the factor between the two brightness scales in
  `diagnostics.reference_scale`.
- **Which channel.** A mono reference is used for every input. Of a color
  reference, red, green and blue are each fitted against the channel of
  the same name, and every other input (luminance or a narrowband line)
  against the mean of the three (`ReferenceOnGrid::plane`). The fit finds
  the brightness factor itself, so the reference need not be taken
  through the input's filter.
- **Where the reference does not cover the picture**, Seiza leaves those
  cells out and continues the model from the nearest cells it measured,
  so a gradient there is corrected less well. A reference that covers
  none of the picture is refused.
- **What the reference must be**: the same sky, linear, and without a
  gradient of its own, because a gradient in the reference is added to
  the picture. Studio cannot check the last two, and the help text says
  so.

### How a late tool's result is named

A late tool's result is named by what it depends on: the versions of what
renders the tool's image (`SCENE_VERSION` and
`seiza_compose::OUTPUT_VERSION`), the store's key, which says what the
store was prepared from, the document up to the step, and the tool. The
name does not hold the store file's size and modification time, nor what a
file layer records of the computer it was added on: the path of the file it
follows and that file's modification time
(`late_tools::without_machine_paths`). A file layer's content, its SHA-256
and size, stays in the name. So a server's copy of a store and of a
document gives a result the same name.

A tool on a layer of one channel, an input or the stars taken out of one,
is named by that channel alone. In place of the store's whole key it holds
the channel's key from the store's record (`channel_keys`, written by
`prepare_store`): the channel's stack and its steps, with any channel a
shared step reads, color calibration and the baked stretches; the stars'
key stops at their star removal. Of the document, it holds the Linear steps
that change that channel, whose background strength the canvas applies as
it draws, and that channel's stretches, not the other inputs'. So a change
to another input, or a Background extraction after the stars were taken
out, keeps the result. A store with continuum subtraction records no
channel keys, and a tool on any layer of it goes by the store's whole key.
The name made from the whole key (`LateStep::identity_of_whole_store`) is
read too, so a result made before keeps.

A result under one of the three earlier names
(`LateStep::identity_before_versions`, `LateStep::identity_with_paths`,
`LateStep::earlier_identity`) is read only while the two versions are the
ones such results were made at (`late_tools::EARLIER_VERSIONS`). Those
names do not record the versions, so after a release that raises either
version the tool runs again.

The name does not record whether an earlier tool's result or a layer's
file was there when the tool's image was rendered. So `run_step` keeps a
result only of the step's whole input: when the image is without a tool's
result or a layer's file (`Rendered::awaited`), the tool does not run and
the error lists what is missing (`NotRun::Incomplete`). PSF Studio's Run
tools shows that error. PSF Guard's server stops at the first tool it has
no worker for and lists each later tool with the tool it waits for
(`late_tools::unavailable_in_order`).

### Tools are steps, run by a host

The tools are sharpening, noise reduction, star removal and background
extraction, each by a provider: RC-Astro's BlurXTerminator, NoiseXTerminator
and StarXTerminator, GraXpert, and Seiza's models (`tools::steps` lists
them). A provider is chosen by its key, so a Seiza model and an RC-Astro tool go the same way.

A tool takes seconds to minutes on a whole stack, so it is not live.
Studio runs the tools when a document's store is prepared, and keeps each
result.

- **Shared step.** `psf_studio_core::tools::chain::apply_chain` runs one
  chain on one linear image, and `tools::host::ToolChain::resolve` fills
  in a chain's settings and cache ids. PSF Guard's color previews call
  the same functions through `color_steps`; their behavior is unchanged. A provider is chosen by its key,
  so a Seiza model and an RC-Astro tool go the same way.
- **Preparing a store.** `psf-guard studio-sources --apply <document>`
  runs the Linear steps that change the inputs in the document's order.
  PSF Guard's own color setups put the tools before the background, as
  the color pipeline runs them.
- **What the store keeps.** Per input: the stack as it came; the input
  after each step that changed it (`<input>@step-<id>`); and the stars a
  star removal kept (`<input>@stars`).
- **Cache.** Each step's result is kept beside the downloaded stacks, so
  a chain that grew by one tool runs only that tool.

- `crates/shared/psf-studio-core/src/tools` holds what both programs run: the
  categories and providers (`steps`), a chain of tools over one image with
  the cache of each step's result (`chain`), deconvolution with its cache
  (`deconvolution`), finding the `rc-astro` program (`rc_astro_program`),
  and what offers and runs the tools (`host`).
- A `ToolHost` gives a provider's schema, or why it cannot run, and runs
  one step. PSF Guard's workers are one host. `LocalHost` is the tools on
  this computer: RC-Astro's through Seiza's `RcAstroCli`, found in
  `PSF_GUARD_RC_ASTRO`, on the `PATH` or in the installers' own folders,
  `PSF_GUARD_RC_ASTRO`, on the `PATH` or in the installers' own folders,
  and any other provider through a `ToolEngine` registered with it.
- On a host, `list_tools` gives the list a person chooses from,
  `HostTools` runs a document's tools while a store is prepared, and
  `run_tool` runs one tool on one image. The `psf-guard` commands of the
  same names print and run the same things on PSF Guard's workers.
- Results are kept where they were, under the picture's sources folder
  (`stack-previews/rc-astro` and `stack-previews/deconvolution`) and under
  the same identities, so a tool that ran through `psf-guard` before is
  not run again.

Studio reads the tool list on a thread when it starts. **Run tools**
saves the document and prepares the store again on a thread of Studio's
(`local_tools::prepare_again`): the stacks the sources folder lists
(`prepare::stacks_of_sources`), the document's tools and deconvolutions
on this computer, then the backgrounds and stretches. **Stop** ends the
tool in hand through the run's cancel signal. A picture opened from files
or a server whose tools this computer cannot run opens with those tools
still to run. Color calibration goes through `studio/app/src/processing/calibrate.rs`
when the store is prepared, with the Color calibration step's settings.
Those settings are part of what a store was prepared with
(`calibration_settings`: nothing for the default, so older stores stay
current): a change marks red, green and blue as not run, and the server
names the store for them (`planned_key`), so either prepares and
calibrates the picture again. The step's inspector shows the controls of
the shared schema (`color_calibration_controls`), as PSF Guard's page does.

Every processing tool is a step of its own, with a provider and its
settings, and the band of an input or of a color group. A step can be
turned off, moved and removed like any other, and an input can have a tool
before the background extraction and another after it.

- **Opening older documents.** A “Processing tools” or “Processing tools
  on color” step is split into one tool step per tool, in its place and in
  the chain's order. The first keeps the old step's id. PSF Guard's color
  tools, which had no band, take the color group they run on.
- **Order.** The up and down arrows on a tool, a
  deconvolution or a background extraction move it past the step before or
  after it in the input's list. A step shared by every input, such as
  Background extraction, moves for every input. A new tool goes after the
  input's tools of an earlier kind, and else before Background extraction.
- **Preparing.** `studio-prepare` reads the document's Linear steps and
  runs each one that is on and changes an input
  (`studio::changes_input`), in order: a tool on its input in the input's
  own frame, a color group's tool on the group's inputs registered and
  combined, a deconvolution, and each Background extraction, fitted with
  one model across the inputs it is for. A step after a background
  extraction takes its input at the step's strength.
- **What the store keeps.** For each input, its plane after each step
  (`<input>@step-<id>`, a background extraction corrected in full), and
  its record lists them in order (`"states"`) with the steps it ran
  (`"program"`, `studio::input_program`).
- **Canvas.** An input is drawn after the last step the view reached that
  the store holds. A background extraction there is blended into the
  state before it by its strength, at once. A step the store was prepared
  without is listed as left out, and the toolbar lists the inputs Run
  tools would update. A store prepared before this change keeps its
  `@tools` and `@background` planes, which stand for every tool step and
  for the background extraction.
- **Cache.** Tool steps that follow one another in a chain's order on one
  input (sharpening, then noise reduction, then star removal) run as one
  chain, so each tool's result is kept by the chain so far, as PSF Guard
  keeps a chain's. A tool after another kind of step is kept by that
  step's result. So a store prepared again from an older document finds
  every tool's result it ran before.
- **PSF Guard's settings.** An input's tool steps read back as its chain
  and a color group's as the color tools, one of each kind, in the
  document's order; PSF Guard runs them before the background. A color
  group's star removal stays Studio's.

### Tools on a layer or the picture

A tool step can go anywhere, not only among an input's linear steps. Such
a step runs on what Studio draws there:

- **What it runs on.** A layer's tool runs on the layer alone, in gray, as
  its stretch and its own steps before the tool leave it. A Finish tool
  runs on the picture as the layers and the Finish steps before it leave
  it, in the working space.
- **Running.** **Run tools** prepares the store first when an input's steps
  changed, then runs these steps in order, each layer's first, then the
  Finish steps: it renders the step's image at full resolution with
  Seiza's CPU render, as an export does, and runs the tool on it on this
  computer (with the shifted second pass when asked). The
  results are kept in `<store>.late/`, named by a digest of the store's
  version, the document up to the step and the tool, so an edit after the
  step keeps the result and an edit before it asks for a new one. A
  later step's image is rendered with the earlier steps' results.
- **Drawing.** A layer whose tool has run is drawn from the result, which
  holds its stretch and its own steps before the tool; its steps after
  the tool apply on it. A Finish tool that has run replaces the picture
  before it: the canvas draws the result, a channel at a time in the
  working space, and the Finish steps after it. A step that has not run
  for the document as it is, is left out and listed in the pane, and the
  toolbar lists it under “Tools to run”.
- **Opacity and masks.** A layer's own tool with an Opacity below 100%, a
  painted mask or a **Mask by brightness** is mixed with the layer as it
  was before the tool. The scene draws the two as a group in the layer's
  place: the layer before the tool with its earlier own steps, then the
  tool's result over it with a normal blend at the step's opacity and
  behind the step's mask, and the group ends with the layer's opacity,
  blend and masks. Moving the opacity or painting the mask needs no new
  run, since the result's name does not include them. Seiza's groups nest
  five deep and a document's four, so the group fits around any layer. A
  group is not healed, so a heal of the layer after the tool heals both
  members, which are then mixed as before. A document written before
  tools were layers has its Finish steps turned into layers as it opens
  (`adopt_adjustment_layers`), so a tool on the picture always has a
  layer's opacity and mask.
- **A heal's opacity.** A heal of one layer or of an input copies as much
  as its stroke's mask covers, so its Opacity is the strength its stroke
  is painted at: half heals by half.
- **New images.** A star removal's stars are a new image. In the Linear
  stage they become an input, “Ha stars”, with a layer of their own. On a
  layer or the picture they are kept beside the result and screened back
  right after the step: the tree shows them as “Stars it took out” under
  the step, with a switch that leaves them out, so the steps after it work
  on a starless picture.
- **HDR.** The tools clip at 1, so an image of an HDR picture goes to them
  scaled into 0 to 1 by its brightest sample and comes back at its own
  scaled into 0 to 1 by its brightest sample and comes back at its own
  scale.
- **Memory.** Each result is held whole, with its pyramid.

### Stars

When a star removal keeps the stars it took out (StarXTerminator's
“Generate Star Image”), the store holds them as `<input>@stars`. Studio
lists them as an input of their own, “Ha stars”, and adds a layer for
them on top with the screen blend, which puts stars back onto a starless
picture.

- The stars are stretched as their input is, from the input's own
  analysis, so the two go back together. Stretched on their own, a stars
  image is almost all background and the stretch blows it up.
- A palette leaves a stars layer where it is.
- PSF Guard's settings have no place for a stars input, so it stays out
  of them.

**Stars in the headroom.** In an HDR picture the Star stretch
has two more settings, `headroom_from` and `headroom_amount`
(`star_hdr`). The star curve is Seiza's RGB star stretch, a midtones
transfer with its midtones at
`1 / (1 + 3^amount)`. A star the curve draws brighter than Headroom from
(0.1 to 0.95, the picture's Knee until set) takes more light: its light on
the extended sRGB curve is multiplied by `2^(stops · s)`, with `stops`
Headroom amount times the picture's headroom and `s` rising smoothly from 0
at Headroom from to 1 a quarter of the brightness range above it
(`star_curve`). The value and slope stay continuous at the start, and a
value above the peak is held there. Headroom amount is 0
until set, so a picture made before keeps its stars at white. The plane of
stretched stars carries both in its key (`DerivedKind::StretchedStars::hdr`)
and its scale is the peak.

**Headroom outside HDR.** The two settings show
under **Headroom** in any picture. An SDR picture has no headroom of its
own, so its stars rise by Headroom amount times `DEFAULT_HEADROOM` (2
stops), exactly as in an HDR picture, and the plane then brings them back
under white (`DerivedKind::StretchedStars::under_white`): the brightest of
a pixel's stretched channels follows `seiza_compose::roll_off::RollOff`
from Headroom from, and the pixel's other channels are scaled by the same
factor. The star curve alone draws a bright star's channels all near
white. With the headroom each channel rises by its own brightness, so they
are further apart above white, and the scaling keeps that difference. The
plane's scale is 1 and nothing in it reaches white.

This is done in the plane and not left to the picture's **Above white**
roll-off, because a stars layer that blends with Screen is held to the
picture's peak when it is blended. With Headroom amount above 0 the plane
holds the stretched stars, so the curve is not drawn live.

A stars input can have a stretch of its own: in the stars input's
inspector, **Stretch on their own** copies its input's Stretch step for
`<input>@stars`, and **Follow the input's stretch** removes it again.

**Star reduction** on a stars layer, or on a group of stars layers such as
RGB stars, makes the stars smaller with Seiza's star reduction, as PSF
Guard's RGB star reduction does: `StarPatches` finds each star on the
brightest of the group's stars inputs, and each star is drawn again
smaller about its center, up to half its size at 100%, from its own
samples. Every input uses the same stars, so they keep their colors.
Bright cores are dimmed more than faint stars, and the faintest stars fade
out. A layer's own amount, above 0%, is used in place of its group's.

The reduced stars are planes worked out from the whole image at the
amount set, as the luminance of a layered stretch is. While the plane for
a new amount is worked out, the canvas draws the plane of the nearest
amount it has, or the stars unreduced if it has none. Stars under the
star stretch are reduced after it. Linear stars are found on their
brightest input stretched as Seiza's star stretch does by default, so the
star floor is set where stars show. A stars layer whose background
correction is blended in cannot be reduced too, and its pane says so.

**Catalog color** on a layer of one input's stars draws each star in the
color the Gaia catalog measured for it. The stars of one input, such as
`ha@stars`, have one channel and no color of their own. Set the layer's
color to white, then raise Catalog color: 0 leaves the stars as they are, 1
is the measured color, and up to 2 strengthens it. **Changes** chooses what
the color does to each star:

- **Hue**, the default: each star keeps its brightness. A red star's red
  rises above its value in the input, and its green and blue fall.
- **Hue and brightness**: each star keeps its brightest channel and loses
  some of the others' light, so a red or blue star is darker than a white
  one.

Seiza works the colors out (`StarTints`). `StarPatches::find_linear` finds
the stars on the input as the store holds it, and each Gaia star on the
picture is matched to the star within 2 pixels of it. A star's color is what
a camera with Chroma red, green and blue filters on an IMX571, calibrated
to draw a star like the Sun white, records of a star of that Gaia BP − RP,
with the brightest channel at 1. Where two Gaia stars share one blended
star, each part takes the color of the nearer one. The catalog lists stars
to magnitude 15; a fainter star takes the median color of the listed stars,
so the faint stars of a reddened field are not white beside the bright ones.

The colors are three planes of multipliers worked out from the whole image
at the amount and change set (`DerivedKind::StarTint`), 1 outside the
stars. With Hue, Seiza divides each tint by its luminance in Rec. 2020, the
working space (`TintChange::Hue`), so its multipliers go above 1. Canvas
tiles hold 0 to 1, and the canvas and the renderer read a plane alike only
over a scale of 1, so a Hue plane holds its multipliers divided by 8
(`star_tint_range`) and the scene multiplies them back through the layer's
color. The scene multiplies
the planes over the layer and its adjustments in the layer's own group,
before the layer's own steps. While the planes for a new amount are worked
out, the canvas draws the planes of the nearest amount it has with the same
change. The color says nothing of how bright a star is in broadband light,
which a narrowband input does not record: with Hue the stars keep the
brightness and size they have in the input.

Catalog color needs the plate solve the picture's sources folder keeps and
the Gaia photometry catalog. Run tools solves the first stack when a layer
has a Catalog color. Without the solve or the catalog the layer is drawn
without the colors, and Studio reports that the stars' catalog color
could not be worked out. A layer whose tool is mixed with the layer before
it, or one nested as deep as Seiza's groups go, is drawn without the colors
too.

### Star removal on a color group

Star removal runs on each input alone, or on a color group together:
red, green and blue, or the narrowband lines SII, Ha and OIII. The
person chooses. In the Tools block of an input with a star removal tool,
**Run on** offers **This input** or the group's inputs together. The
choice moves the tool and its settings between each input's Processing
tools step and one step for the group.

- The group's step is a Star removal step with the group's band, `rgb` or
  `lines`.
- When the store is prepared, the group's step runs where it is in the
  document: the group's registered inputs, as the steps before it left
  them, are combined into one color image, the tool runs on it, and the
  result is split back into each input's plane after the step and its
  `@stars`. A group of two inputs repeats the last one to make three
  channels. The steps after it on those inputs run on the reference
  grid.
- PSF Guard refuses star removal among its color tools (“Star removal runs
  on channel stacks, not on the color channels together”), so the group
  steps stay out of the exported color setup. A setup exported from such a
  document has no star removal.
- The cache key of a group's result includes each input's stack and the
  last tool that ran on it, so a change to an input's own tools runs the
  group's tools again.

A recipe or part that shows stars apart (RGB stars, Stars) needs them
separated, so choosing one sees to it: every input the picture shows gets
the first star removal tool this computer has, a color group's inputs
together so the stars keep their colors, and the store is prepared again.
Without a star removal tool the status line says what is missing.

### Color calibration against Gaia

Gaia calibration of R, G and B runs when the store is prepared, in the
crate both programs build: `psf_studio_core::calibration`, behind the
crate's `calibration` feature. `calibration::calibrate_colors` is the hook
`prepare_store` takes, on the shared step
`calibration::measure_color_gains`.

- `studio-sources` fetches the plate solve of the first stack's reference
  frame, asking the server to solve it when it has none, and keeps it in
  the sources folder as `reference-solve.json`.
- The preparation measures the gains on red, green and blue as stacked
  and registered, where they still have their stars, through the solve
  carried to the stacks' grid and the installed Gaia colors.
- The gains are applied to every state of a channel: as stacked, after
  its tools, its stars, and with its background corrected. Then the sky
  of red and blue is levelled to green's in every state that has a sky,
  because a gain scales the sky too.
- `<store>.prepared.json` records what happened. Studio reads it, and
  resolves the stretches of calibrated red, green and blue from their
  samples together, so one stretch serves the three and the balance is
  kept. A document whose Color calibration step is off is left alone.

A picture from stack files has no server to solve its first stack, so
`calibration::solve_stack_file` solves the file with Seiza
(`seiza::image_solve::solve_image`): around a pointing a person gives,
else with what the file's header says, else blind.

The catalogs are files on this computer, found in Seiza's standard places
(`seiza::data_paths`): the catalog's environment variable, beside the
program, then the folder `seiza setup` and PSF Guard's Settings install
into (`~/Library/Application Support/fyi.Seiza.seiza/catalogs` on a Mac,
or `SEIZA_CATALOG_DIR`). Calibration reads `stars-gaia-photometry.bin`;
solving a stack file reads a star catalog such as
`stars-deep-gaia17.bin`, and `blind-gaia16.idx` when the file records no
pointing. A PSF Guard that installed its catalogs with default settings on
the same computer is therefore found with nothing to set up. When a
catalog is missing, the reason names the file and the folders that were
searched, and the note that shows the reason has an **Open Settings**
button.

### Catalogs and models

**Catalogs and models (Settings).** Studio's **Settings** page, opened
from the top bar or the start page, lists Gaia photometry, the star
catalog, the blind index, the Seiza noise model, the Seiza sharpen model
and ONNX Runtime. Each
row shows what Studio uses the item for, whether it is on this computer,
its path and its size. A missing item has one button per source, with the
source Studio prefers first:

1. *A connected PSF Guard server on this computer* (`localhost`,
   `127.0.0.1` or `::1`). Studio asks the server which folders it reads
   (`GET /api/astrometry/catalogs/files`) and reads the files there. No
   file is copied, and there is no button to click. Studio checks that a
   listed file is on this disk at the listed size, so an address of this
   computer that forwards to another one is treated as a remote server.
   Studio keeps the two folders in `catalogs.json` in its settings folder,
   so the files are found while the server is not running. `calibrate.rs`
   and the plate solve read a catalog from Seiza's standard places when it
   is there and from the remembered folder otherwise
   (`settings::catalog_source`, `calibration::GaiaSource::At`); the
   models' folders are resolved the same way
   (`settings::noise_config_from`), each model on its own: Studio's own
   models folder first, then the server's (`Config::more_models`).
2. *A connected PSF Guard server on another computer.* **Download from
   *server*** downloads the server's copy
   (`GET /api/astrometry/catalogs/files/{key}`) into Seiza's standard
   catalog folder, or for a Seiza model into the noise model folder,
   through a partial file that is renamed once it is whole. A download
   whose connection broke off asks for the rest with a `Range` header, up
   to four times, and a later install goes on from the partial file. The
   partial file's name includes the size and the time the server listed,
   so a partial file of an older copy is never continued. **Stop** removes
   the partial file. The download is checked against the listed size; the
   server sends no hash.
3. *Seiza's public downloads.* **Install** runs the code PSF Guard's own
   installer runs, from `psf-studio-core`'s `downloads` feature:
   `catalog_install::install` for a catalog (verified against Seiza's
   manifest), `noise_model::install::download_model` for a model, and
   `noise_model::install::download_runtime` for ONNX Runtime (verified
   against its SHA-256). Studio has no async runtime, so
   `run_download::until_stopped` starts one for the download and drops the
   download when a person clicks **Stop**.

ONNX Runtime is built for one kind of computer, so Studio never downloads
a server's copy: it reads the copy of a server on this computer, or
installs the public release. After a model or ONNX Runtime is installed,
Studio reads its list of tools again. A process opens ONNX Runtime once;
when Studio already opened another copy, the Tools controls explain that
Studio must be restarted to use the new one.

The server lists and sends only the files in its fixed list: the three
catalogs it resolves, and the regular files under its noise model
folder's `models` folder, each model's under its own kind (`noise_model`
or `sharpen_model`, by the task its card gives). A request names a key from the list, never a path. Both
routes sit behind the API's sign-in; a Studio token may read them, as it
may read any other `GET`.

`PSF_STUDIO_SERVERS_ARE_REMOTE=1` makes Studio treat every server as a
remote one and read no server's folder in place, to test a download from
a server on this computer.

The control socket has `settings` (the rows and their states), `install`
(one row by key, with an optional source) and `stop_install`, and
`psf-studio-mcp` has the same three as `studio_settings`, `studio_install`
and `studio_stop_install`.

### When the tools run

**The tools run on their own** (`studio/app/src/processing/auto_run.rs`, 2026-11-28).
When the inputs to prepare, their tools or the tool steps on layers differ
from what the store holds, Studio starts the run 1.2 s after the last
change, and not while a slider is held, a run is under way or a store is
opening. A run is started once for the same tools: one a person stopped,
or one that failed, waits for **Run tools** or the next change. **Runs:
Automatically / When I click**, under an input's tools, turns this off.

**Tools not run yet.** Studio compares each input's tools, deconvolution,
color group tools and continuum subtraction with the ones the store was
prepared with. When they differ, the toolbar shows “Tools changed for Ha,
OIII, SII” and a **Run tools** button, and each affected input's row says
“tools not run”. A color group's tools count for each of its inputs, and
continuum subtraction for each line. The tools a store was prepared with
are kept beside it, in `<store>.tools.json`, with the store's size and
modification time, so the flag is still there after Studio restarts. A
record of another version of the store, such as one prepared outside
Studio, is not read; the document's tools are then taken as prepared.

A star removal in Studio always keeps the stars it removes, linear, with
Unscreen Stars off (`rc_astro::keep_linear_stars`), and Studio does not
show those settings. A store's
new stars become inputs; they get a layer of their own only when the
picture has no stars layer yet, so the stars are not added twice.

### Continuum subtraction and deconvolution

**Continuum subtraction** runs when a store is prepared, when the document
has the step "Subtract continuum" (Continuum › Subtract on an Ha, OIII or
SII input). The fit is `color_steps::fit_continuum_line`, which PSF Guard's
color previews call too; Seiza's `subtract_continuum` then removes the
continuum. The fit measures stars, so it runs on the stacks as they came;
the subtraction is applied to each input in its last linear state (with its
background corrected, else after its tools, else as stacked), after the
background step. The line and its references must agree on their stars:
all starless or all with their stars, or the subtraction is skipped with
that reason, since otherwise the line would keep or lose the stars of its
references. OIII's continuum comes from G and B, the others' from R. The
result is a new input, `<line>@line` ("Ha line"), stretched as its channel
is, and the Emission lines part uses it when it is there, at half opacity.
A color recipe adds the RGB stars part when R, G and B lost their stars to
a star removal.

The fit needs to know where each stack clipped. Studio downloads
the clipping map the stacker wrote (`…/stack-previews/{job}/{group}/clipped`,
added for this). A map cannot be made from a finished stack, because only
the stacker sees which frames clipped, so stack files from elsewhere need an
explicit saturation level per input in the step's settings.

Seiza checks the profiles of held-out stars after the fit and refuses a fit
whose stars would keep cores or halos. On real stacks it refused lines
whose photometric checks passed: the worst stars were bright ones, and
their residual came mostly from sub-pixel registration offsets and
non-Gaussian profile differences between the narrowband and broadband
stacks. Those show only on stars. So when the line and its references are
starless, Studio fits with Seiza's `ContinuumTarget::Starless`: the check
still runs and is reported, and the photometric checks decide. PSF Guard's
previews still fit for images with stars.

Input deconvolution runs when a store is prepared, before the input's
tools, with the step PSF Guard's color previews run
(`color_steps::deconvolve`), and its result is kept in the sources folder.
The store holds the input after its deconvolution and its tools together,
so the view shows that state from either step on. A mosaic is not color
calibrated, because PSF Guard calibrates a mosaic with a solve of its
canvas, which Studio does not make yet.

### Protected background regions

A Background extraction step keeps regions out of the sky it measures, so a
nebula's faint halo is not taken for sky and subtracted. With the step
selected, the canvas outlines its regions and its inspector lists them,
each with **Remove**. **Protect**, among the tools while the step is
selected, draws an ellipse: press at its centre and drag out to set its
width and height. Regions are stored as Seiza takes them,
`config.protected_regions`, in fractions of the image; the fit keeps them
and adds the catalog's when catalog protection is on. The background is
worked out when the store is prepared, so each input's background settings,
but for the strength the canvas applies, join the tools the toolbar compares
with the prepared record. A record written before then takes them as they
are when Studio opens the store.

### Sharpening's second pass

A sharpening step has **Second pass, shifted** (`shifted_pass`), for the
soft pattern of seams a tiled tool can leave between its tiles: the tool
runs again on the input moved 192 pixels down and right, its edges
mirrored, and the two results are averaged, so the seams fall in different
places. The spacing of the seams is measured from the difference of the
two passes (the autocorrelation of its profile across and down, the
shortest strong lag). When half of it is more than 24 pixels from the
move, a third pass moved by half the spacing on each axis is averaged with
the first in place of the second. It doubles the tool's time, and the
second pass is cached on its own.

### Tool runs queue

**Run tools** during a run queues one more run, which starts with the
document as it is once the store the first run prepared is open; the
toolbar says “Changed since this run started” and offers **Run again
after**. A stopped or failed run drops the queued one.

### Star removal before or after the stretch

A star removal is a linear step on an input or on a color group. Its stars
are an input of their own, `<input>@stars`, blended back with Screen. The
Star removal step has **Removes stars**: **Before the stretch** or **After
the stretch**. Studio could already run a tool on display values in two
places: as one layer's own step, and as a tool layer over the layers
beneath it, which gets a layer of the stars it took out. **Removes stars**
moves a Star removal step between the inputs and
those places (`crates/shared/psf-studio-core/src/studio/star_removal_place.rs`,
`Document::set_star_removal_runs`):

- A step for several inputs becomes a tool layer above the layers that
  show those inputs: in their group when one group holds them all, and
  in no group otherwise. Its stars layer goes right above it. The tool
  then runs once, on the color picture those layers make.
- A step for an input that one layer shows becomes that layer's own
  step.
- The stars inputs the step made go with it: the layers that showed
  them, a group left empty, and the steps that applied to those stars
  alone, such as their Star stretch. The stars layer starts shown when
  a layer showed those stars before, and hidden when none did.
- Back **Before the stretch**, the step takes the inputs its layers
  show: one input, one group of stacks, or every input.

**The stars are unscreened**
(`psf_studio_scene::late_tools::keep_unscreened_stars`). Studio computes
them from the image it gave the tool and the starless image the tool
returned, under the picture's peak, so the formula is the inverse of
Seiza's Screen in an HDR picture too:
`stars = peak × (original − starless) / (peak − starless)`. No tool is
asked for a star image of its own. The name a result is kept under ends
with a mark for this, so a removal that ran after the stretch before
this change runs once more. Over a tool layer the stars screen back
exactly. A layer's own Star removal step screens its stars over the
whole stack beneath it, which is exact only where that layer covers
what is beneath; unscreened stars are still closer there than the
difference was.

| Choice | The stars are stretched |
|---|---|
| **Follow the input's stretch** | As the input is, from the input's analysis |
| **Stretch on their own** | By their own copy of the input's Stretch steps |
| **Star stretch** | By Seiza's star stretch, a midtones curve at the amount set |
| Star removal **After the stretch** | Already, as the picture was when they were taken out; the Star stretch can still dim them |

## Setup, recipes and parts

### Parts

A picture is made of a few **parts**. A part is a group in the Combine
stage, with a name, the inputs that feed it, a palette for them, and a
blend onto the parts beneath:

| Part | Fed by | Blends |
|---|---|---|
| Nebula | starless narrowband inputs, by a narrowband palette | first |
| Color | R, G, B, by the RGB palette | first |
| Luminance | L, or L with some Ha | luminance |
| Stars | the stars of R, G, B (or of the narrowband inputs) | screen |
| Line into color | Ha into red, OIII into green and blue | lighten or add, by an amount |

A part is nothing new in the document: it is a group, its layers and its
shared masks. A person who never opens Setup can build the same thing by
hand.

### Nothing locks

A recipe and a part are ways to start, not a flow a document must stay in.
The rules that keep it so:

- **Setup is part of the workspace, not a page.** A separate Setup page
  was built first and dropped the same day: it hid the tree, so a person
  lost sight of what they were building. What goes where is shown in the
  tree and the inspector, and since 2026-11-27 also in Setup, a row of the
  tree's pane (fixed at its foot since 2026-11-29), which covers the
  canvas but leaves the tree in view.
- **Routes are read from the layers.** Where an input goes is read from
  the layers as they are (`Document::routes`), however they were made.
  No plan is stored beside them, so there is no state in which a document
  has “left” its recipe.
- **Any input goes into any part.** “Add to” in an input's controls, or
  “Add layer” in a part's, adds one layer that shows the input, in the input's
  usual hue, on top of that part's layers. Nothing else changes. Ha joins
  the Color part of an LRGB picture this way, and NII joins a narrowband
  nebula.
- **A palette replaces only the layers it made.** Each of those layers
  records its slot. A layer a person added beside them stays when the
  palette, or the input of one of its slots, changes.
- **Each part has its own palette and masks.** Two parts may use the same
  palette with different inputs; a Foraxx mask belongs to the part whose
  palette made it.
- **A recipe replaces only when asked.** “Recipe” over the layers replaces the
  layers that show inputs, and the groups; adjustment layers stay. It is
  never applied again on its own.
- **No kind is checked later.** A part's kind decides what it starts
  with. After that it is a group: its blend, layers, palette and order
  are free, and a part may hold layers no recipe would put there.

## Recipes and methods

A recipe is a way to start a picture, and a partial recipe adds one setup
to a picture as it is. This section records what each sets up and why.

### Three rules for narrowband pictures

- **Two lines make a picture with no green in it.** Hydrogen as red and
  oxygen as teal (HOO) need no green reduction. A third line is then
  added as colored light, only where the third line is bright.
- **Color needs room under white.** A pixel above about 0.8 has little
  room left for a hue, whatever the palette. Parts that carry color are
  stretched to stay below it, and brightness comes from a luminance.
- **A layer that is screened on adds light.** Screening a bright layer
  onto a bright picture washes both out, so each part is stretched
  darker than it would be on its own.

### A third line added as light

The palettes **HOO, SII in gold** and **SOO, Ha in gold** and the recipes
**Narrowband with sulfur in gold** and **Narrowband with sulfur in gold
and RGB stars** add a third line as colored light. The recipes change no
Stretch step: Masked stretches of each line were tried and left the
picture flat.

The palette has three layers, bottom first:

| Layer | Hue | Blend | Its own steps |
|---|---|---|---|
| Ha | red (0°) | Add | none |
| OIII | teal (180°) | Add | none |
| SII | gold (47°), saturation 0.8 | Screen | **Black point** at 0.25 |

- The Black point is above where a stretch puts the sky (0.15). The
  sulfur's sky and its faintest signal are left out, so the layer adds no
  color to the picture's sky and the hydrogen stays red where the sulfur
  is weak.
- The saturation is under 1 because a fully saturated layer clips one
  channel at the layer's brightest parts.
- Gold is a start. The layer's hue is the person's to change, and orange
  suits a picture whose base is already strongly red.
- **SOO, Ha in gold** is the same with sulfur as the red and hydrogen as
  the light. It suits a field where hydrogen is everywhere and the
  sulfur shows the structure worth marking in red, such as ionization
  fronts.

A person tunes the result with three controls of the top layer: its
**Black point** (how bright the line must be to show), an **Exposure**
step of its own (how bright it is where it shows), and its opacity.

**Soft light** is not a replacement for Screen here. It darkens the
picture wherever the layer is darker than mid gray, and a layer with a
Black point is black over the whole sky: on real stacks the sky fell
from 0.15 to 0.02. Soft light suits a layer limited to the bright area
by a mask, where it adds contrast that Screen takes away.

The palette's Black point belongs to the palette, and so does the
Curves step the palette gives the line added as light
(`PaletteLayer::contrast`). Choosing a palette that gives the layer
neither removes them, and the same palette chosen again keeps the
values a person set. A Black point or a Curves step a person added to a
layer of another palette stays (`entry_of` in `palette.rs`).

#### How it differs from Foraxx

Both make gold and teal with no green to reduce.

- **SHO, Foraxx** changes which line feeds a channel, by masks made from
  the lines. Red is SII only where OIII is strong and Ha elsewhere, and
  gold appears where Ha and OIII overlap. The picture has two tones.
- **HOO, SII in gold** leaves the two-line picture as it is and adds
  light. Gold appears where the sulfur itself is bright, hydrogen alone
  stays red, and the picture has three colors.
- A weak, noisy third line suits the added light better: only its bright
  parts are added. Foraxx puts the sulfur's noise into red wherever OIII
  is strong.

### Soft light, Overlay and Black point

`seiza-compose` has `Blend::SoftLight` and `Blend::Overlay`, on the CPU
and the GPU, and Studio's blend menus offer both.

- **Soft light** brightens the picture where the layer is brighter than
  mid gray and darkens it where the layer is darker, by a gentle curve
  (the W3C compositing formula).
- **Overlay** multiplies where the picture beneath is darker than mid
  gray and screens where it is brighter.
- A mid-gray layer changes nothing under either.
- Both shape the values up to SDR white and keep what is above it, as
  each formula keeps 1. A picture with HDR headroom keeps its
  highlights.

A file writes the first as `soft-light`. A menu shows **soft light**,
and a command takes either (`BlendMode::label`).

**Black point** is an adjustment with one Amount
(`Adjustment::BlackPoint` in `seiza-compose`, under **Tone** in Studio).
A value at or beneath the Amount becomes black, and the values between
it and SDR white spread over the whole range. What is above SDR white
is kept. The Amount runs from 0 to 0.9.

- On one layer, it leaves only the layer's bright parts in the picture.
  This is what a layer added as light needs.
- On the picture, it darkens the sky and adds contrast.

A layer's midtones and white point need no new step: **Exposure** and
**Curves** on the layer set them.

Under the histogram, beside the shares clipped to black and to white,
Studio shows **Bright**: the share of pixels with a channel above 0.8
and none above SDR white or clipped (`Histogram::bright`). It is of
the place the histogram reads, so of one layer when one is selected.
It is a number to read, not a limit: stars and small cores are always
among those pixels.

### What the gold recipes set up

The method stretches hydrogen and oxygen together, as one color image,
and then compresses the bright center with a multiscale HDR step. Sulfur
is stretched apart from them, with high contrast and a raised black level,
before it is colored and screened on.

**Why one stretch matters.** The recipes used to stretch each line to its
own sky level. Where hydrogen fills the frame, a stretch of hydrogen alone
reads the faint hydrogen as sky and puts it at the Background, where it
meets oxygen's empty sky, and red and teal at one level make gray. One
stretch of both keeps hydrogen's faint glow well above oxygen's sky.

**Why the fit matters.** A link keeps the two lines as far apart as they
were captured, and oxygen is often captured many times fainter than
hydrogen, so its layer adds almost nothing. Linked stretches are worked
out from the linked inputs' samples together, so the faint oxygen also
pulls the curve down and hydrogen's sky ends high. A Linear fit of the
lines to hydrogen, before the stretch, brings oxygen to hydrogen's level.

- One stretch for the two base lines, as a link the gold recipes make
  (`RecipeSteps::LinkedBaseLines`). The link is the recipe's: another
  recipe ends it, unless a person changed which inputs are linked.
- A Linear fit of the lines to hydrogen, which the gold recipes add
  before the link (`Document::add_linear_fit`). The fit stays when
  another recipe is chosen: lines stretched apart come out the same with
  it as without it, which an export of the SHO recipe with and without
  the fit confirmed to the last digit measured.
- No black point on either base line. The **HOO, SII in gold** palette
  oxygen's sky to hydrogen's, so the two add to a neutral sky.
- A Curves step at 0.5 on the line added as light, after its Black
  point, as part of the two gold palettes.
- A Color mixer step on the Nebula part with **Aqua**'s **Hue** at 0.5,
  which the gold recipes add.
- A Multiscale HDR step on the Nebula part, at a new step's values but
  for **Starts at**, which is 0.5. The step has no mask: it compresses
  only what is brighter than where it starts, which in a narrowband
  picture is the center.
- Stars off each line and RGB stars screened on last, which the recipe
  with RGB stars already did.
- A Star stretch that starts at 3 when a recipe puts stars over a part
  that shows a narrowband stack (`STAR_STRETCH_OVER_NEBULA`). A Star
  stretch the picture already has keeps its Amount.

A layer's or a group's own Output stretch is resolved from samples of that
layer or of the group's members (`stretches_sampled_beneath`,
`beneath_views`). A view plans no stretch for an input with no Stretch
step that is on (`PlannedStretch::Linear`) when an Output stretch covers
it, and the samples a stretch is resolved from are read with no view
stretch. An input alone, or one no Output stretch covers, is still drawn
with the view stretch.

### A luminance made from other stacks

A narrowband picture has no luminance stack. One made from its lines
carries the brightness, so the color parts can stay dark and be
smoothed more than the detail would allow. In the app the weighted sum is
called a **synthetic luminance**, the usual name for it.

**Hydrogen alone.** The part **Luminance from Ha**
(`PartKind::LineLuminance`) shows Ha in white with the luminance blend
at an opacity of 0.7, and the recipe **Narrowband with hydrogen as
luminance** is the Nebula part under it. The part shows Ha as its own
Stretch step leaves it, so the luminance is as bright as hydrogen's
color layer, not brighter. A person gives the part an adjustment of its
own for more.

**The weighted sum.** The sum is an input, `ha@sum` (`Made::Sum`; set 2
of a picture's stacks has `ha.2@sum`), shown as **Synthetic luminance**.
It is named for hydrogen, whose level it is brought to, and needs Ha
and at least one of OIII and SII.

- A Linear step, **Weighted sum** (`flow_operations::LINE_SUM`), whose
  band is the input it makes, holds the settings: **Weights**,
  **Measured** or **Set by hand**, and a weight for each line.
- Preparing the store makes the plane after every other Linear step and
  after continuum subtraction, from each line's last linear state
  (`Run::sum_lines` in `channels.rs`). The sum is therefore starless
  when the lines' stars were removed, and as clean as the lines' noise
  reduction leaves them. No tool runs on the sum, and no Linear step
  for every input is listed under it.
- `crate::line_sum` measures each line from the medians of blocks of
  8 by 8 pixels: the sky is the level a twentieth of the blocks are
  under, the signal is the level a hundredth are above, less the sky,
  and the noise comes from the differences between neighboring pixels.
  A star that covers less than half a block does not move a median, so
  a field full of stars measures as its sky and its nebula.
- **Each line's sky level is subtracted first**, and each line is
  scaled so its signal equals hydrogen's. A bright sky in one line,
  added to the sum, would lower the contrast of every faint feature of
  the others. The sum keeps hydrogen's sky level.
- Measured weights are each line's signal over its noise, as shares of
  1. No line is dropped automatically: a person sets a weight to 0.
  Weights set by hand start at 0.45 Ha, 0.45 OIII and 0.1 SII.
- The store's key for the sum follows the step's settings and each
  line's own steps (`channel_keys`), and a line the sum adds keeps its
  last state (`bakes_last_state`).
- The record beside the store keeps how each sum was made
  (`line_sums`), and the step's controls show it: each line's weight
  and signal over noise.
- The sum has its own Stretch step, of the kind every input starts
  with, so its sky is as bright as the colors' beneath it.
- The part **Synthetic luminance** (`PartKind::LineSumLuminance`) shows
  the sum in white with the luminance blend at an opacity of 0.7, and
  adds the input, its step and its stretch when the picture lacks them
  (`Document::add_line_sum`). The recipes **Narrowband with a synthetic
  luminance** and **Narrowband with a synthetic luminance and RGB
  stars** are the Nebula part under it. A recipe that does not show the
  sum removes the input and its steps (`remove_line_sum`).
- A layer that shows the sum counts as showing its lines when the app
  separates stars for a stars part, so star removal goes on the lines
  and never on the sum.

The Weighted sum step makes three kinds of sum input,
each named for the stack whose level the sum has (`flow::sum_input`,
`line_sum::Kind`):

| Input | Adds | Shown as |
|---|---|---|
| `ha@sum` | Ha, OIII and SII | **Synthetic luminance** |
| `luminance@sum` | luminance, red, green and blue of its set | **Super luminance** |
| `red@sum` | red, green and blue, for a set with no luminance stack | **Synthetic luminance from RGB** |

- `flow::sum_inputs` lists what a sum adds, and needs the stack the sum
  is named for and one more. `Document::add_sum` and `remove_sum` add
  and remove any of the three; the narrowband functions call them.
- The parts **Super luminance** (`PartKind::SuperLuminance`) and
  **Synthetic luminance from RGB** (`PartKind::ColorSumLuminance`) show
  the sum in white with the luminance blend at full opacity, as the
  Luminance part shows a luminance stack. The second fits only a
  picture with no luminance stack. The recipes are **LRGB with a super
  luminance** and **RGB with a synthetic luminance**: the Color part
  under the sum's part.
- **Each stack is matched to the stack the sum is named for**
  (`line_sum::fitted`). The gain is the light above the local sky in
  that stack over the light above the local sky in the stack being
  matched, added up over pixels more than 20 standard deviations of
  noise above the median of their 64 by 64 tile and under a quarter of
  the stack's brightest light (`bright_light_fit`). The offset brings
  the two skies together (`linear_fit::sky_levels`). A stack with too
  little bright light, as one with its stars removed has, is fitted
  through its sky and faint light with `linear_fit::fit_images`.
- Measured weights are one over each matched stack's noise squared, as
  shares of 1: the weights that leave the least noise in the sum
  (`least_noise_weights`). Weights set by hand start at 0.4 luminance
  and 0.2 for each color.
- The sum is held at the brightest sample of the stack it is named for
  (`hold_under_brightest`). Where luminance is saturated and a color is
  not, the color at luminance's brightness is above anything luminance
  holds.
- The step's controls list a weight for each input the sum adds
  (`Shown::SumOf`, `ControlContext::sum_level`), and the record beside
  the store keeps the weights and how the sum's noise compares with
  the stack it is named for.

**Why the gain is not Linear fit's.** `fit_images`, the line the Linear
fit step uses, is found without the pixels far from it, which leaves stars
out, and what remains in a field of stars and empty sky is the sky's
gradient: the gains came out well under what the stars' light gives. A
ratio of all light above the image's sky, which a sloping sky inflates,
and the slope of differences between pixels 8 apart were tried and
dropped too.

**Limits.**

- No tool runs on the sum. Deconvolution of the luminance alone, with
  none on the color lines, needs a tool step that reads the sum.
- A layered stretch of the sum is drawn from its samples each time; the
  store does not hold the sum stretched, as it does for a stack.
- The sum adds each line as stacked and processed, not the line with
  its continuum subtracted.
- A sum weighted for the least noise is not the luminance stack with
  less noise. With the weights above, light only red counts 1.5 times
  what it does in the luminance stack and light only blue 0.84 times.
  Stars keep their brightness. The guide says so and points to weights
  set by hand.
- The reported noise assumes the stacks' noise is independent and
  reads it from neighboring pixels, which registration smooths. The
  tiles measured a smaller gain than the report.
- A color stack with softer stars than the luminance stack softens the
  sum's stars. Nothing measures star size before the sum is made.
- The weights are for the whole image, not for each pixel.

### Glow

`seiza_compose::glow::Glow` is a finishing step with
an Amount, a Radius and a Black point, and Studio's **Glow** step sets
the three.

- Each channel above the Black point, scaled as a Black point step
  scales it, is blurred by a Gaussian of Radius pixels and added by a
  screen blend at the Amount's opacity. A value from 0 to 1 stays there.
  A value above SDR white is left as it is and gives the glow what white
  gives it.
- The Radius is the Gaussian's standard deviation, from 1 to 64 pixels.
  64 is the widest Gaussian the GPU's window passes read in full at the
  picture's own size, and its light reaches about 250 pixels. The step
  uses the Unsharp mask's Gaussian passes, on red, green and blue in
  place of the luminance.
- The CPU render reads the Gaussian's reach around each tile, so a
  pixel is the same in any tiling. The GPU blurs at a half, a quarter
  or an eighth of the drawn size where the Gaussian is wider in drawn
  pixels than a pass reads, which happens only zoomed in, and while a
  canvas redraws during an edit.
- A view shows the glow of what it draws, as a Multiscale HDR step's
  windows do. An export has the whole picture's.
- A new step has an Amount of 0 and changes nothing, as a new Unsharp
  mask does.
- It is a picture step, and **Applies to** limits it to a part. The
  guide says to choose a part without stars.

Glow adds light, so it works against keeping color below 0.8. That is why
a new step starts at 0 and no recipe adds one.

### A narrowband core in a broadband picture

The recipe **RGB with a narrowband core**
(`RecipeSteps::NebulaInBrightCore`) is the Color part, a Nebula part
with the **HOO, red and teal** palette, and the RGB stars. The Nebula
part is behind a shared mask named **Bright core**: the product of the
stretched red, green and blue, with no shaping, smoothed by 32 pixels.
The mask is 0.73 where each of the three is 0.9 and 0.13 where each is
0.5. It records the part it was made for and no palette slots, so a
palette leaves it alone and another recipe removes it.

### Linear fit and the sky of a fitted line

A Linear fit step has a **Fit to**
setting (`reference` in its settings, `fit_reference` in `flow.rs`). A
step with none fits to the group's middle input, green or H-alpha, as
every step did before, so a picture made earlier prepares the same. The
gold recipes write `ha`. A reference the picture lacks falls back to
the usual one. The control offers the inputs of the step's own group
(`Shown::StackGroup`), in the app and on the web, where the server
sends the values a row is offered. The fit is PSF Guard's own
(`crate::linear_fit`).

The fit now keeps the least-squares gain and takes its offset from the
two skies: `offset = reference sky − gain × channel sky`. `sky_level`
reads a sky as the level under which 2% of the block means lie, plus
2.054 times the noise of a block mean. The noise is the median absolute
difference of neighbouring blocks in a row, scaled to a standard
deviation. The correction makes an image of noise alone read its median
as its sky, so two images of the same light are fitted as before. Both
skies are read from the blocks both images have.

- The sky is neutral where both lines are empty, and faint hydrogen is
  red above it. On a second field, a faint shell bright in oxygen
  red above it.
- The picture is less saturated than with the black point: gray sky
  under every tone. A Black point on the Nebula part darkens both
  lines together and keeps the sky neutral.
- A frame that hydrogen fills to its edges has no sky to read. The
  estimate then reads hydrogen's faintest light, and oxygen's sky is
  brought to that. The red glow is weaker than with the black point.
  The guide's
  [Make the sky red or neutral](../../studio/README.md#make-the-sky-red-or-neutral)
  explains how to get the red sky back.
- The fit is shared: a Linear fit of red, green and blue reads its
  skies the same way. Three inputs of the same light give the offsets
  they gave before, within the noise of the estimate.
- A picture with a Linear fit is fitted again when its tools next run:
  the name of the fitted state changed (`fit:` now digests `sky|…`).
  A picture made with a gold recipe before this change keeps the Black
  point on its oxygen layer until a person removes it.

### Stars colored from the lines

The palette **HOO, green from both** is Ha at a hue of 18°
and OIII at 198°, both at full saturation, which add to red from Ha,
blue from OIII and green from 0.3 Ha + 0.7 OIII. The part **Stars from
Ha and OIII** (`PartKind::LineStars`) applies it to the stars of the two
inputs, screened, with one Star stretch for the group the two lines'
stars are in. The recipe **Narrowband with stars colored from Ha and
OIII** is the Nebula part under it. On the real set the stars come out
OIII** is the Nebula part under it. A Star stretch belongs to
its part: a recipe removes the Star stretch of a part it does not make.

### Order of steps

These hold for the recipes above and for a person arranging steps by
hand. Studio's default order already follows the first three.

1. **While linear:** remove stars from each line, fit the lines to the
   reference, then deconvolve, then reduce noise.
2. **Deconvolve a line only where it has the signal for it.** A line
   too faint to sharpen gets noise reduction alone.
3. **Reduce noise by each line's own noise.** The weakest line takes the
   most.
4. **Green reduction comes after the stretch and after noise
   reduction.** On linear data, or on noisy data, it changes the color
   balance of the noise and not only the excess green.
5. **A stretch takes saturation away.** A small Saturation step follows
   each further stretch of a color part.
6. **Noise reduction comes before local contrast.** Multiscale HDR, a
   high pass and Tone's Clarity all raise the noise they find.

### Partial recipes

Choosing a recipe replaces the picture's parts. A partial recipe adds
one setup to the picture as it is, or changes some of its steps, and
leaves the rest (`partial_recipe.rs`).

Each is offered only to a picture that can
take it (`Document::partial_recipe_fits`):

| Partial recipe | Change |
|---|---|
| Super luminance, Luminance, Synthetic luminance from RGB, Synthetic luminance, Hydrogen as luminance | `PartialChange::Luminance`: the picture's luminance becomes that input. |
| RGB stars, Stars from Ha and OIII, Stars on a layer of their own | `PartialChange::Stars`: the picture's stars become that part. |
| Emission lines | `PartialChange::Lines`: the lines are screened over the color. |
| Masked stretch with a Curves layer | `PartialChange::MaskedStretches`: the change the **LRGB with a Masked stretch** recipe makes to steps. |
| Second stretch for a bright core | `PartialChange::CoreStretch`: a layer in the luminance part that shows the luminance before its stretch, with a Masked stretch of its own, behind a mask of the bright core. |
| Less color fringing on stars | `PartialChange::StarFringes`: a Color mixer step on the part that shows the stars in color, with purple and magenta at a saturation of −0.8 and blue at −0.2. |

**The rules they follow.**

- A picture that has a luminance part keeps the part, and the part's
  layer shows the new input. The part's place, blend, mask and steps
  stay. The part takes the new kind's name and starting opacity only
  while it still has the old kind's; a name or an opacity a person set
  stays.
- A sum that is new takes the settings of the first Stretch step of
  the stack it is named for, when the part showed that stack. A super
  luminance is fitted to the luminance stack, so with that stack's
  stretch the picture keeps its brightness.
- A sum that no layer shows and no mask reads after the change is
  removed with its steps, as a recipe removes one.
- A new luminance part goes right above the topmost part that is not a
  part of stars. A new stars part goes above every other part.
  **Emission lines** goes beneath the luminance part. Adjustment layers
  that were above the parts stay above them.
- A stars part replaces the parts that showed only stars. A Star
  stretch step for stars no layer shows any more is removed, and a
  layer of the stars a Star removal step put back after the stretch is
  hidden.

**Asking first.** `Document::use_partial_recipe` returns each change
it made as a sentence, with whether the change removes or replaces
something the picture had. `Document::partial_recipe_changes` runs the
same code on a copy of the document, so the list a person reads is the
list of changes that follow; a test checks this for every partial
recipe on six pictures. The app shows the list when a card or a menu
entry is clicked, with the removing and replacing changes in bold, and
changes nothing until **Make these changes**. The app keeps the list
it showed. When the picture has changed by the time of the click, and
the partial recipe would now make other changes, the click changes
nothing and the question lists the changes again
(`Studio::confirm_partial_recipe`). The whole change is one edit, so
one undo takes it back.

The document does not record who set a step, and
recipes and a new picture's setup write step settings too, so a step a
person changed cannot be told from one PSF Studio set. The list
therefore marks every change that removes or replaces something,
whoever set it.

**Where they are offered.** Picture setup, under **Add to this
picture**; the **Recipe** menu, under the same heading; the web's
**Recipe** dialog, without the stars choices when their stars are not
inputs yet, because the page cannot run a star removal tool; the
control socket's `use_recipe` and the MCP server's `studio_use_recipe`,
which also take `preview` (the changes, and nothing changes) and `ask`
(the window shows the question and the person answers there); and the
`choose_recipe` edit command.

**Limits.**

- A picture whose luminance part has several layers that show inputs
  is treated as having no luminance part, and gets a second one above
  it.
- The stars choices do not look at how a Star removal step that runs
  after the stretch is set up beyond hiding its stars layer.
- A partial recipe does not change the recipe the picture is recorded
  as using, so Picture setup still shows that recipe as **In use**.

### Dark structure and the size of detail

In Seiza (`seiza_compose::tone` and
`seiza_compose::multiscale`) and shown by Studio and the web.

**Texture scale and Clarity scale.** They set the half-width of the window
each control reads, in pixels of the picture. A step saved without them
draws as it did, at 3 and 48 pixels.

- Clarity's scale is apart from the area that Highlights, Shadows and
  Dehaze read, so changing it leaves those three as they are.
- A wide Texture window drew a dark square around each star, because the
  star's light raises the mean of the window. Above 3 pixels the mean is
  now drawn toward the pixel where the window holds a star, and the
  squares are gone on the one real field tried. At 3 pixels Texture
  draws as it always has.

**Dark structure.** Multiscale HDR's **Areas** choice is **Bright** or
**Dark structure**. A new step, and every step saved before the choice,
is on Bright.

- Inverting the picture and compressing it lifted the sky to a gray haze
  and flattened the dark clouds. Darkening what is darker than its
  surroundings kept the sky and brought the clouds out, and is the one
  built.
- A pixel is multiplied by the share of its surroundings' brightness
  that it has, to a power of two and a half at full Amount. It is never
  made brighter, and its color is scaled whole.
- **Protect below** starts at 0.15, near the sky a new picture starts
  with. Fields with a darker or brighter sky were not tried.

Other finishing steps built in Seiza and shown by Studio: **Local
histogram equalization** (`seiza_compose::equalize`), **Color noise
reduction** (`seiza_compose::color_noise`), the Pixel math template
**Deepen**, and **Size** in the Export section (a long side of 4096, 2560
or 1600 pixels, each pixel the mean of those it covers, then Unsharp
mask).

## Pictures from light frames

Studio stacks a target's lights itself when the picture is set up, with
the calibration matching, master builds and channel integration PSF Guard
uses.
[Stack light frames into a picture](../../studio/README.md#stack-light-frames-into-a-picture)
is the guide.

### One shared crate, and an index nobody sees

`crates/shared/psf-stacking` contains the moved code unchanged: the calibration
catalog, matching and master provenance (`calibration`), channel
integration with its checkpoints, reference choice and final pass
(`stacking`), frame headers, and the Target Scheduler access those modules
read. PSF Guard imports them from the crate. The server keeps
what belongs to a catalog: the job line, grading, previews, color builds
and remote workers.

`psf_stacking::workspace` is the part written for Studio. It has no
catalog, no grades and no job line. `Workspace::run` takes a `Request` (the
chosen folders, the target and the calibration mode) and reports progress
as sentences.

The server's channel build (`mono_build::run_group`) and the workspace's
(`ChannelBuild::run`) take the same steps before
`integrate::integrate_channel`, and those steps are written once, in
`psf_stacking::stacking::channel` and `reference`:

| Step | Function | The rule it keeps in one place |
|---|---|---|
| Choose the reference frame | `reference::choose_oriented` | When the frames' orientations differ by more than registration accepts, the reference comes from the largest group it can align. The server passes each frame's plate solve; a workspace passes its rotator angle. |
| Resolve the masters | `channel::calibrate` | A plan that cannot be built stacks the group without calibration and explains why, unless calibration was required. A stopped build is not a failed plan. The checkpoint key is the selection and the masters applied. |
| Find the checkpoint | `channel::resume_checkpoint` | Which checkpoint a group has, what it must agree with to be extended, and that one the build cannot extend is removed before the build starts. A mosaic extends none. |

Each caller keeps what differs: where the frames and the catalog come
from, who hears the progress (a job's card, or a run's sentences), which
way the stack is published, and, on the server, the comet's track and the
worker on another machine that may integrate the channel.

### What a stacking workspace keeps

A picture stacked from lights has a folder beside its tile store, named
`NAME.stacking`:

| Path | Contents |
|---|---|
| `workspace.json` | The request: the folders, the target, the filters left out, the calibration mode. Setup's **Add folders…** and the trash can beside a folder rewrite it. |
| `index.sqlite` | The calibration frames of the folders, in PSF Guard's calibration schema, and the lights' ids. |
| `masters/` | The masters built from the calibration frames. |
| `stacks/` | One FITS stack for each filter, named `Target_Filter.fits`. |
| `work/` | Checkpoints, reference scores and a record of how each stack was built. |
| `outcome.json` | What the last run did, the request it ran with, when it ended, and the frame files the folders had (`InputsSeen`: a count and a digest of paths, sizes and times). Setup shows it as a table with a row for each filter, and `studio_stacking` returns it whole. |
| `failure.json` | Why and when a run did not finish. The next run that finishes removes it. |

The index is rebuilt from the folders on every run: new calibration frames
are imported and frames that are gone are forgotten. Nothing in it is a
person's decision, so deleting the folder loses only time. The picture's
name is made from the target and a digest of the folders, so choosing the
same folders and target again opens the same picture.

The frames are read where they are. Studio writes nothing into the chosen
folders.

### How a run decides what to build

Each run reads every header again, then for each filter:

1. Sorts the lights by capture time. The reference frame of the last build
   stays the reference while its file is unchanged. Otherwise Seiza's score
   chooses one, among the frames at the rotator angle most frames share
   when the headers record angles more than Seiza's rotation limit apart.
   PSF Guard applies the same rule from plate solves, which a workspace
   does not have.
2. Leaves the stack as it is when its lights, the method and the folders'
   calibration frames are the ones it was built from.
3. Resolves the calibration plan, building any master it lacks. In the
   automatic mode, lights with no usable set are stacked without
   calibration.
4. Leaves the stack as it is when the plan's masters are the ones it was
   built with. A calibration frame added for another filter ends here.
5. Resumes the stack's checkpoint when the frames already stacked are the
   first frames of the new list and the plan's masters are unchanged, so
   later frames are added without stacking the earlier frames again. Any
   other change stacks every frame again, and the stack's notes give the
   reason. A later night with its own flats adds a calibration session,
   which changes the plan, so its filter is stacked again; PSF Guard's
   checkpoints behave the same way.

A filter that no longer has lights loses its stack. A filter that fails
leaves the other filters' stacks in place; Setup shows the error.

Studio then prepares the stacks as it prepares stack files, with the same
channel naming, so every later step of the picture is the same for both.

### The start page builds a picture's inputs

Each **New picture** block is a list that a person adds to and edits, with
a button that starts the work.

**Stack files.** **Add stack files…** adds files to a list. Each row shows
what Studio read from the file and has the choices the file does not
settle:

| Choice | Where it comes from | What changing it does |
|---|---|---|
| **Channel** | The `FILTER` header, or the file's name. | Opens the file as another channel. Required when neither gives one; before, such a file could only be renamed. |
| **Split into** | A three-plane file's filter. | Splits a one-shot-color stack another way (`OscMode`). |
| **Holds** | `stars` in the file's name. | Opens the file as the stars of its channel's stack. |

`new_picture::problems` lists why the list cannot make a picture: a file
without a channel, two stacks of one channel, stars with no stack of their
channel, an unreadable file. **Open picture** is disabled while it lists
any. A chosen channel is passed to `prepare_files` in `FileChoices::roles`
and is part of the picture's name, as a chosen split is. The picture's
sources folder records each file's channel, and
`psf_studio_core::prepare::picture_roles` reads it back, so adding an
input later or choosing another split prepares the file as the same
channel.

**Light frames.** **Add folders…** and **Add frame files…** add to a list
of inputs, and each change reads the headers again. The block then shows:

- under each input, the light frames and calibration frames found in it
  (`Scan::frames_in`), so a folder that gave nothing is easy to spot;
- the targets, when there is more than one, as buttons;
- a table of the chosen target's filters with, for bias, darks and flats,
  how many of the filter's lights have matching frames
  (`Scan::match_calibration`). The scan's calibration frames are put in an
  SQLite index in memory and each light is matched with
  `LibrarySnapshot::select`, the selection a run starts from. No master is
  built, so a count can be higher than what a run applies when a master
  cannot be built from the matched frames;
- **Stacked** or **Left out** for each filter (`Request::leave_out`). A
  filter left out has no stack, and a stack an earlier run built for it is
  removed. The filters left out are part of the picture's name: a picture
  without a filter has other inputs than the picture with it;
- **Calibration**: `CalibrationMode` as **Automatic**, **Every master** and
  **Off**, with a sentence on what the chosen mode does.

The control socket has the same choices: `stack_files` and
`open_stack_files` for the list of stack files, and `target`, `leave_out`
and `calibration` on `scan_frames` with `stack_chosen_frames`.

### Setup keeps the record, and the folders can change

- **The record is remembered.** `outcome.json` and `failure.json` stay in
  the stacking folder, so Setup shows how the stacks were built, and a
  run that failed, whenever the picture is open.
- **Setup tells when the folders changed.** While Setup is open, a thread
  lists the folders' frame files and compares their count and digest with
  the last run's (`workspace::inputs_seen`). It reads no header, so it is
  quick on a file server. Setup shows the result in a sentence
  (`stacking::folders_line`) and highlights **Update stacks** when a run
  would change the stacks. The look is repeated after each run, after the
  folders are edited, and on **Check the folders again**. **Stack
  everything again** runs with `RunOptions::fresh`, which removes the
  `work/` folder first.
- **The folders can be edited.** Setup adds and removes inputs in
  `workspace.json`. The picture keeps its name, which was made from its
  first folders. Stacking those first folders again from the start page
  therefore opens this picture and puts them back as its folders.

**The workspace file.** An exported `.psfstudio` file brings the JSON
records at the top of the stacking folder as `stacking/<name>.json`
entries of kind `stacking-record`
(`psf_studio_core::workspace::stacking_folder`). It brings nothing from
the folders inside: no index, master, checkpoint or second copy of a
stack, and never a light frame. An import puts the records beside the new
picture's store. Setup there shows the record and reports the folders as
not on this computer until they are changed. A run refuses to start while
any folder of its request is absent, so a disk that is not connected
cannot take frames out of the stacks. The first update after an import
stacks every frame. A build that predates the entry kind reads it as a kind it
does not know and ignores the entries.

### One way to add an input

What a file holds is a property of the file, set where the picture's files
are listed.

- `open::Holds` is what a stack file holds for its channel: a stack, the
  stars of one, or a stack made on a comet. It maps to
  `prepare::FileMarks`. A file named for its stars, and a stack whose
  headers record its comet, show what they hold (`Holds::shown_by`), and a
  choice does not change that.
- The start page's list and Setup's **Stack files** list draw the same
  rows (`Studio::stack_file_row`) and are checked by the same function
  (`new_picture::problems`): one stack, one stars file and one comet stack
  for each channel, and stars and a comet stack need their channel's
  stack.
- Setup's list (`new_picture::PictureFiles`) starts from the picture's
  sources folder (`saved_picture_files`). Edits are pending until
  **Prepare the picture again** (`Studio::apply_picture_files`), which
  gives the document an input for each new channel
  (`Studio::take_file_channels`) and prepares the picture from the whole
  list under its own name, so the picture and its edits stay. The list is
  read again when the run writes the sources folder.
- A file the picture already has keeps its channel and its split, and
  cannot be removed: the document's inputs and layers refer to them.
  A file that holds stars or a comet stack in the picture keeps that for
  the same reason. A plain stack can be marked later, which is the case a
  person asked for.
- A picture stacked from light frames takes added files too. A run that
  updates its stacks prepares the picture from the new stacks and the
  files a person added, with their marks and channels
  (`stacking::stack_and_prepare_once`).

The control socket's `add_input_file` keeps its `stars` and `comet`
switches; `picture_files` reads and edits Setup's list, and
`studio_picture_files` is its MCP tool.

### A page for the run

- `psf_stacking::workspace::Workspace::run` reports `Progress` values, not
  sentences: `Reading` before the filters are stacked, `Filters` once with
  the filters the run stacks and their lights, `Filter` for the work on one
  filter's stack, and `Ended` with a `FilterResult` (built, up to date, or
  failed with the reason). `Progress::sentence` is the top bar's line, so
  the line reads as it did.
- Studio keeps what the run reported in `stacking::RunSteps`, which the
  run's thread writes and the window reads. `Studio::stacking_run_page`
  draws it in place of the start page: the three steps, a row for each
  filter, **Stop**, and the time since the run started.
- The page shows only for a run started on the start page
  (`StackingRun::from_start`). It stays while the picture opens, and stays
  with the reason when the run does not finish, with **Back to the
  choices** and **Stack again**. A run a person stopped shows the choices
  again. **Update stacks** in Setup draws the same table inside Setup
  while its run works.
- The control socket's `state` has `stacking_run` with the same rows.

The list of MCP edits (`mcp_feed`) shows the requests that stack light
frames, update stacks, change the folders and change a picture's stack
files (`mcp_feed::action_words`, by method and parameters, so a request
that only reads is not listed). It is drawn over Setup, the start page and
the run's page too, at the bottom right corner because those pages have
their own buttons at the top right. A picture that is prepared again keeps
its list; the list is emptied when another picture opens.

### A server picture's stacks in Setup

A picture opened from the list of recent pictures is shown as it is; only
opening its target from the server panel asks the server for newer
stacks. Setup therefore has a block for a picture with a server link and a
`sources.json` the server sent (`server_stacks.rs`). It reads the kept
records, asks the server for the project's color stacks on a thread, and
`target_open::server_stacks` compares the two: the stacks that opening the
target again would give the picture, from the maker it was opened from. A
kept stack is paired with the listed stack of the same job and group, or
else with the stack in the same place among its channel's stacks, and is
**Up to date**, **Built again** or **No longer listed**; a listed stack
with no pair is **New**. A stack built again with another reference frame
or size sets the reframed warning.

**Update stacks** and the **Opened from** maker buttons run
`open_target` on the open picture's own store and document, with the
maker given, so the download, the share with other pictures and the
preparation are the ones the server panel uses. The server is asked when
Setup opens, after each run, and on **Check the server again**; the
control socket's `server_stacks` asks while Setup is closed.

### Mosaics

A request can list `panels`: the `OBJECT` headers of the targets that are
the panels of one mosaic. `target` is then the picture's name, or absent
for `mosaic_name`, which is what the panels' names share without a last
word that counts panels. The scan still lists each panel as a target;
`Scan::target_of` joins the chosen panels into one summary, each filter
with the lights of every panel.

A filter's build gives each frame its panel's number as `target_id`,
which is how the shared pipeline tells a mosaic's panels apart, and sets
`PreparedGroup::mosaic` and `Orientation::MosaicCanvas`. The rest is the
server's path: `mosaic::panel_references` chooses each panel's best frame
by the reference scores, `mosaic::plan` plans one canvas from them, and
the stack keeps no checkpoint. When at least two panels contribute, the
stack record names panels with no eligible frames and panels whose frames
did not join. Its cache key includes the selected panels so changing the
selection refreshes the notes even if the filter's lights did not change.

The start page offers **Picture of**: **One target** or **Mosaic**, when
the scan found more than one target. A mosaic starts with the targets that
have `panel` in their names.

### Rejection maps from PSF Guard

A rejection map shows where a stack threw samples away, and a coverage
map shows how many frames reached each pixel. Both explain a noisy
patch or a dark hole in a stack. Seiza writes both into its stack
report (`PostStackReport::rejection_map` and `support_map`).

Built on 2026-12-15:

- PSF Guard keeps the maps beside each stack it builds, as
  `group-N-maps.json`: Seiza's block means on at most 128 by 128 cells,
  turned as the stack is turned. The stack's card shows them, and
  `GET …/stack-previews/{job}/{group}/maps` returns them. Studio's stacker
  writes the same file beside each of its stacks.
- Studio downloads the maps with a server picture's stacks and keeps them
  in the sources folder as `<job>-<group>-maps.json`, the stack's name
  with `-maps.json`. A stack read in place has its maps beside its file.
  A workspace file carries both.
- The input's **Stack** row shows the two maps under **Maps**, in gray,
  each over its range in words. A channel Studio split from a color
  camera's stack shows that stack's maps: its own color's, or the mean of
  the three for a line.

### Empty edges of a stack

A stack does not always fill its frame. A mosaic has ragged sides, a
rotated field has empty corners, and a dithered stack has a rim few
frames reached. PSF Guard and PSF Studio record such a pixel as having
no sample (`NaN`). Many other programs write 0 there, and PSF Studio
no sample (`NaN`). Many other programs write 0 there.

- **Finding them** (`empty_edges::find` in `psf-studio-core`). A pixel is
  blank when it is 0 or not finite. An empty edge is a solid area of
  blank pixels, at least 64 of them with every neighbor blank, that
  reaches the border of the stack, with the blank rim beside it. Whole
  blank rows and columns at the border count, so a border one pixel wide
  is found, and so does any straight run of blank pixels from the border
  through the area found, so a wedge is followed to its thin end. Sky
  that a program clipped to 0 is scattered, has no solid area and stays.
  A stack that would be all edge is left alone.
- **Leaving them out** (`RegisteredChannels::prepare_on`). Each stack's
  empty edges are set to `NaN` as the stack is opened. Every later step
  already skips a pixel without a sample: the measurements, the tools,
  which are given the stack's median there and lose the pixel again in
  their result, registration, and Seiza's inscribed crop. A stack whose
  zeros were changed is registered from a copy filled with its median,
  and its kept tool results get a different revision, so a result made
  from the zero-edged read is not reused. A stars file and a kept tool
  result take the stack's missing pixels when they are placed.
- **A stretch baked into the store** (`color::stretch_for_display`,
  `DisplayStretch::apply`). Seiza's stretches write 0 for a sample that
  is not finite. The `@stretched` planes now have no sample where the
  linear plane has none, so a later measurement of them does not count
  the edge as sky either.
- **The choice.** The Sources stage's **Channel stack** step has one
  setting, `empty_edges`: `leave_out`, which a stack starts with, or
  `keep`. A kept stack adds an entry at the head
  of its input's program (`input_program`), so the store's key, the
  input's key and the app's comparison of what needs a run all follow
  it. The default adds nothing: a store prepared before the choice
  existed still matches its document.
- **What was found.** The prepared record keeps `empty_edges`, the share
  of each stack that is empty edge, for the stacks that have any. The
  Stack row of an input shows it. The run's report lists a stack only
  when zeros were changed.
- **A color's stacks are drawn together**, by Seiza's compositor
  (`Cover::EachLayer`, with `Bands::drawn_together` choosing the lists).
  See "Where the rule lives".
- **Stores prepared earlier.** A record without `empty_edges` is from
  before this change. When such a store has a stack with an empty edge
  of zeros, read from the store at a quarter of its size
  (`prepare::zero_edges_were_read_as_sky`), the app marks its stacks as
  changed and the picture is prepared again.

**Limits.**

- An edge filled with a value other than 0 is not found: a pedestal, or
  the noise that another program's gradient removal leaves there.
- A solid area of zeros that does not reach the border stays.
- Light added from another color is drawn wherever it has samples, also
  where the picture beneath has none: hydrogen wider than the red, green
  and blue it is added to shows red there.
- On the canvas an input's tiles are read with a linear filter. Between
  a pixel with a sample and one without, a layer ends within the pixel
  that has one, so zoomed in past 100% the edge of a layer is up to half
  a pixel inside the edge an export gives.
- Seiza's GPU compositor checks up to eight inputs for a layer
  (`MAX_LAYER_NEEDS`). A layer that needs more is drawn where the first
  eight have samples, and the scene lists it as left out.

**Where the rule lives.**
Each input keeps its own missing samples: the store holds them as `NaN`,
and nothing at preparation narrows one stack by another. The picture
decides what to draw there, in Seiza's compositor, so the CPU render (an
export, PSF Guard's server) and the GPU canvas apply one rule.

- Studio's pictures have Seiza's cover `Cover::EachLayer`
  (`canvas::picture`). A layer is drawn where its own input has a
  sample, so stars, a line added to a broadband picture, or an image
  placed from a file leave the rest of the picture whole where they end.
- The scene lists the tile channels that are drawn together
  (`Scene::together`, from `Bands::drawn_together`). The channels of one
  color's stacks, and of what tools made from them, make a list when the
  visible layers show at least two of the color's stacks: red, green and
  blue are one color, the narrowband lines another, each set of stacks
  on its own. Seiza leaves out every layer of a list where any channel
  in it has no sample. A pixel that only some of a color's stacks reach
  was drawn from those alone, in the wrong color: teal where an SHO
  picture lacks SII. It is now black.
- Only the layers a view shows count. A hidden layer's stack does not
  narrow the others, and an input viewed alone is drawn wherever it has
  samples.
- A layer blended as **Luminance** is in every list, so a luminance and
  the color beneath it are drawn together.
- `StoreSource::read` and the planes worked out from the store give
  Seiza's CPU render a missing sample as `NaN`. The canvas's tiles hold
  `NO_SAMPLE`, a value below 0, there, which Seiza's GPU compositor
  reads as 0 and leaves a layer out by.

### Short exposures for a saturated core

A Channel stack step's setting `short_exposures` names another of the
picture's stacks of the same channel. The two are joined when the
channel is read, before the empty edges and everything after them
(`psf_studio_core::short_exposures::join`).

- The scale and the offset between the two are fitted over the light
  both show below saturation, not taken from exposure times, since a
  stack's values depend on how it was normalized. The squares of the two
  stacks are sorted into steps of brightness, and a line goes through
  the steps' medians.
- The long stack's brightest light above its sky sets where the join
  is. From 25% to 50% of it the short stack takes over, with a smooth
  ramp, so a pixel the long stack clipped in a few of its frames only
  is replaced too.
- The short stack is not used, and the input's line says why, when its
  brightness cannot be fitted or when it reaches less than 1.05 times
  the brightest light of the long one.
- The stars of the short stack come with it. Its noise is higher, which
  the ramp keeps out of everything dimmer than a quarter of the core.

## Files beside a picture

### History

Stepping back is immediate while the cached files exist, and costs a
recomputation after the janitor has removed them.

**As built (2026-11-28).** The history is the document's text before each
edit, up to 200 edits, with each edit in a few words (`studio/app/src/
panels/history.rs`). Until 2026-11-28 it lived only in memory, so a picture
opened again had nothing to undo. It is now kept in a file beside the
document, `NAME.history.gz`: the edits to undo, the edits to redo and the
document they lead to, compressed (a dozen edits of a 12 kB document are
about 2.5 kB). Studio writes it a second after the last edit and as it
quits, and reads it when the picture opens. Each edit keeps the whole
document, so 108 edits of a 22 kB document are 2.4 MB of text before it is
compressed. A thread of its own writes the file a second after the last
edit, and the activity list shows “saving the history” while it does.
Quitting and exporting a workspace write it at once, after any write under
way. When the document has changed
where no history was kept, such as on another computer, the document the
history led to becomes one more edit to undo, "Changed outside this
history", and nothing is left to redo.

A save to a server sends the history file with the revision, as a file
with the role `history`; opening a revision that has one puts it beside
the document before the picture opens, in place of this computer's. A
history that cannot be sent or fetched does not hold up the save or the
open. Named snapshots were built on 2026-12-04 (see
[Keep a snapshot](../../studio/README.md#keep-a-snapshot)).

**Who made each edit (2026-12-06).** Each edit records its maker, a person
or the MCP server, and the history file keeps it as `by` (absent for a
person, so a file from before reads as a person's edits). While Studio
answers a request from the control socket, edits are recorded as the MCP
server's; what a person changed before the request is recorded first, as
theirs. An edit that a request starts and Studio finishes later, such as a
file layer still being read, is recorded as a person's. The History panel
marks an MCP edit **MCP**. A list over the canvas shows the MCP server's
edits as they arrive, with the actions that are not edits (Undo, Redo,
snapshots, tool runs, export); a person hides it, and the next edit shows
it again (`studio/app/src/panels/mcp_feed.rs`). The control socket's `mcp_edits`
returns the list and History with each edit's maker, and `scroll_tree`
scrolls the tree to History.

### File layers and external editors

A picture edited in another app is a layer that shows an image file
(`LayerSource::File`). As a layer the edit can be hidden, masked, blended,
adjusted and removed like any other, and the layers beneath it stay as
they are.

- **Add › Layer › From a file…** adds a layer on top of every layer that
  shows a TIFF (8-bit, 16-bit or 32-bit float), PNG, FITS or XISF file.
  Studio reads the file with the readers it reads stacks and exports with
  (`seiza_image_io::open`); it has no decoder of its own.
- The file must be the size of the picture's whole frame, or of its crop.
  A file of the crop's size, as an export is, is placed at the crop's
  corner; the layer records that place (`origin`), so a crop changed later
  does not move it, and the rest of the frame is black in that layer. A
  file of any other size is refused with a message that gives the file's
  size, the picture's and the crop's.
- The picture keeps its own copy of the file in the folder beside its
  document (`Field.json` has `Field.files`), named by the SHA-256 of its
  content with the file's extension. The picture does not depend on where
  the file was.
- The layer follows its file. While the file the copy was made from is
  still there (`follows`), Studio reads that file's size and time about
  once a second. When they change, Studio copies the file again, hashes
  the copy, and records the new content in the layer; the copy of the
  content before is removed once no layer shows it. Recording a new save
  is Studio's change, not an edit for Undo to take back.
- **What the file's values mean.** They are read as display values in the
  working space, Rec. 2020 on the sRGB curve: 0 is black and 1 is SDR
  white. A 32-bit float file's values above 1 are brighter than white, for
  an HDR picture. An ICC profile in the file is not read, so a file in
  another space is drawn with the wrong colors. A TIFF Studio exported is
  in the working space and comes back exactly; a PNG Studio exported is in
  Display P3 and does not. One channel is drawn as gray.

The canvas and the CPU renderer draw a file layer as they draw what a
processing tool made. Studio reads the picture's copy on a thread of its
own into one plane per channel, each the size of the frame with its pyramid
of means (`DerivedKind::File { layer, channel }`). The canvas draws from a
tile source of the store's channels and those planes
(`DerivedSource`), and an export or a sample renders with the same planes
(`StoreSource::with_planes`). In the scene the layer is a group: its
channels over black in their primaries, then the group's end with the
layer's opacity, blend and masks, followed by the layer's own adjustments.
Until the file is read, the pane's label lists the layer as not drawn.

**The round trip to an editor.** **Open in external editor**, under Final
picture and in each row's Export section, does three things:

1. It exports the row's picture beside the document, as `Field.edit.tif`.
   The file is the whole frame, without the crop. A file that is there is
   never written over: the next export is `Field.edit-2.tif`.
2. It adds a file layer on top of every layer that shows the file.
3. It opens the file. Studio does not wait on the app.

Settings › External editor chooses the file's format and the app
(2026-12-05). The format is a 16-bit TIFF (the default), a TIFF of 32-bit
floats, an XISF or a FITS: each is a format a file layer reads, and each
holds the working space's values, so the layer shows the saved file as the
editor left it. PNG and JPEG are left out because they are written in a
display space. The app is the file's default app unless a person chooses
one: on macOS an application's `.app`, opened with `open -a`, and
elsewhere a program run with the file. Both are kept in `canvas.json`.

When the app saves the file, the layer shows the edit. Hiding or removing
the layer goes back to Studio's picture. **Open in external editor** on the
file layer opens its file again; when that file is gone, as on another
computer, Studio first writes the picture's copy beside the document and
the layer follows the new file.

The layers beneath a file layer can still change. The file does not follow
them: it holds the picture as it was exported. Export again to edit the
current picture.

**Documents from before file layers.**
A document written before 2026-11-29 may hold an edited file at the Finish
stage's junction. `Document::from_json` makes it a file layer named
"Edited in another app" on top of every layer, with an id made from the
file's hash so the same document always gives the same layer, and sets the
junction back. A junction whose file was exported and never edited leaves
no layer: that file held Studio's own picture. The junction's record stays
in the document format so those documents load; nothing writes it any more.

**On a PSF Guard server.**
Each file a file layer shows is uploaded with the revision that uses it,
from the picture's own copy, as a revision file with the role `layer-file`,
its SHA-256 and its name. A file is stored once however many layers and
revisions use it, and a file exported for an editor is that same file.
Opening a revision on another computer downloads each file the picture's
folder lacks. A revision from before file layers names its file with the
role `edited`; it is fetched the same way.

### The workspace file

**Export workspace…**, under Final picture, writes a picture as one file
that opens on another computer with no server. **Import workspace…**, there
and on the start page, opens one as a new picture. The format is
`psf_studio_core::workspace`.

A workspace file has the extension `.psfstudio`. It is an uncompressed tar
archive: the large entries are FITS stacks and TIFFs that compress little,
and a tar is written and read in one pass with no entry held in memory.

| Entry | Kind in the manifest | What it is |
|---|---|---|
| `document.json` | `document` | The document. |
| `history.gz` | `history` | The document's history, when there is one. |
| `server.json` | `server-link` | The picture's link to its document on a server, when it has one. |
| `files/<sha256>.<ext>` | `layer-file` | A file a file layer shows, once per content. |
| `sources/sources.json` | `sources-list` | The list of the picture's stacks. |
| `sources/<job>-<group>.fits` | `stack` | One channel stack. |
| `sources/<job>-<group>-clipped.fits` | `clipping-map` | A stack's clipping map, when there is one. |
| `sources/<name>.json` | `source-record` | Another record of the sources folder, such as the first stack's plate solve. |
| `manifest.json` | | The manifest, as the last entry. |

The manifest gives the format's name (`psf-studio-workspace`), its version
(1), the picture's name, and each entry's path, kind, size in bytes and
SHA-256. It is last so each file is hashed as it is copied in.

A workspace does not hold what Studio computes: the tile store, the tools'
results and the list of where the stacks were on the exporting computer.
Stacks read in place there are copied into the workspace under the name a
sources folder gives a stack it holds itself.

An export writes to a temporary name beside the file and renames it into
place, so a stopped or failed export leaves no file. An import:

1. copies every entry to a temporary folder in the pictures folder,
   hashing each as it is written;
2. refuses the workspace, and removes the temporary folder, when an
   entry's path would leave the folder (an absolute path, `..`, a
   backslash or a drive), an entry is not a plain file, an entry's size or
   hash differs from the manifest, the manifest lists an entry that is
   missing, the workspace holds an entry the manifest does not list, or the
   format version is newer than this build reads;
3. moves the files into place under a name no picture has, the document
   last, and notes in the sources folder that the picture came from a
   workspace;
4. prepares the store from the stacks, as opening stack files does. A tool
   this computer lacks is left to run later, and the picture still opens.

The imported picture's file layers follow no file: each shows the copy the
workspace brought. A picture linked to a server keeps its link, so it can
be saved back to that server later, and opens without the server.

### Export

**Export.** **Export** in the Final picture's inspector writes the whole
picture, cropped, at full resolution: TIFF at 16 bits per channel or as
32-bit floats in the working space, PNG at 16 bits in Display P3, AVIF as
HDR, or FITS or XISF as 32-bit floats in the working space, through Seiza's
`seiza_image_io`, which replaces the destination only once the file is
complete.

The canvas cannot make that file. Its tiles hold half floats, about three
significant digits, and so do its stretch tables. An export is rendered by
Seiza's compositor on the CPU, `seiza_compose::render`, from the store's
32-bit samples. That render is the reference the canvas's GPU render
follows; see “Where the code lives”. It works in tiles with a margin wide
enough for mask smoothing and heals, so unlike the canvas's patches it has
no seams. A cropped picture ends at the crop: smoothing and heals near
its edge see the picture reflected there, not the document beyond it,
which the automatic crop leaves out because some input does not cover it.

An export takes nothing from the canvas. `render_document` in
`crates/shared/psf-studio-scene` (`render`) opens the store, builds the scene and
renders it on the export's thread, so an export is the same whatever the
canvas shows and however long the picture has been open. Everything the
picture's steps read of the image is measured from the whole image, on the
CPU:

- Each band's stretch analysis reads an even sample of the band over the
  region every input covers, about 600,000 samples, of which Seiza
  analyses at most 300,000. A layered stretch's maps and the narrowband
  balance read the store's quarter-resolution level.
- The planes worked out from the image (luminance, the fine blur, reduced
  and stretched stars) are worked out before the render: the scene is
  built, the planes it waits for are worked out, and it is built again
  until it waits for none. The render fails with a message when that does
  not settle in eight rounds.
- An Output stretch resolved from the picture reads every pixel of the
  picture beneath it, inside the crop. Seiza analyses at most 300,000
  samples of them, every `n`-th pixel in reading order. Texture's noise is
  Seiza's `luminance_noise` of the same pixels. An Output stretch with
  layers above it reads every pixel of what is beneath it.
- The results of tools after the Linear stage and the files of file
  layers are read from disk. The render runs no tool.

What the document asks for and the picture does not have is returned by
name: a tool that has not run, a layer whose file is missing, a stretch
Seiza refused. The export ends with “Exported Field.tif, without Noise
reduction (not run).”, so a file is never silently a different picture.

The same store and the same document give the same samples, bit for bit,
on one computer and one build, with any number of threads: Seiza renders
in tiles whose pixels do not depend on the thread that renders them, and
every measure reads its samples in a fixed order. The crate's tests render
a document twice and with thread pools of one, two and seven threads and
compare the bytes.

## PSF Guard servers

PSF Studio connects to a PSF Guard server with a token of its own, opens a
target's stacks, and saves pictures back to the target. The server can
render a saved picture and a web page can edit it lightly.

### Opening a picture from PSF Guard

**Open in PSF Studio** on a project's stacks page opens a `psf-studio://`
link. The link carries the server's address and what to open. It carries no
long-lived token. On a server with sign-in it carries a one-time ticket;
see “The link on a server with sign-in”.

### Connecting to a server

Studio's credential is a user's API token, not a paired client (`psfrc_`).
A paired client belongs to one catalog and may call only the sync API.
Studio needs what the signed-in person can see, in every database, with
that person's role. A person approves the connection in the browser, on the
server's own page, so Studio never handles a password and keeps working
when the server gains another sign-in method. Pasting a token is the
advanced option, for a server whose page the Studio computer cannot reach.

**What PSF Guard has:**

- `POST /api/auth/studio/connect`, open without sign-in and rate-limited
  apart from `/api/auth/login`, so starting connects never blocks a person
  from signing in. A pending connect is kept for at least three minutes
  however many others start. Studio sends its computer name. The server returns
  a secret connect id, a short user code, the approval page's address, an
  expiry ten minutes away and a polling interval. The server keeps pending
  connects in memory, as it keeps pairing codes.
- The **Connect PSF Studio** page at `/studio/connect?code=…`, in the React
  app. It needs a signed-in session. It shows the computer name, the code
  and what Studio may do: “Read projects, targets and stacks. Save Studio
  documents and their output to projects.” It has **Allow** and **Deny**.
  **Allow** posts the code to `POST /api/auth/studio/approve` over the
  session.
- `POST /api/auth/studio/token`, which Studio polls with the connect id. It
  answers pending, denied or expired, or returns the token once with the
  approving person's username and role. The connect id stops working after
  that answer.
- The token is a `psfg_` API token owned by the approving person, with the
  **Studio** scope. **API tokens** shows it as “PSF Studio connection”,
  without when it was last used: recording each use would write the
  registry on every request. The scope allows every read the person's
  role allows, and the Studio document writes when the person is an editor.
  Nothing else: a Studio token cannot grade frames, change plans, sync,
  import or manage databases, so a token lost with a laptop cannot either.
  The server checks the scope per route, as it checks `read_only` now.
- A person with a read-only account can still connect. Studio then opens
  targets and saves documents on this computer only, and says so in the
  document's title bar.
- `psf-guard studio` reads the token from `PSF_GUARD_TOKEN` before
  `--token`, as `psf-guard sync` reads `PSF_GUARD_SYNC_TOKEN`.
- `POST /api/auth/studio/disconnect` lets a Studio token revoke itself,
  because a Studio token cannot reach token management.
- A Studio token renews while it is used. Once a day at most, the server
  moves its expiry to 90 days later, in memory at once, and writes the
  registry beside the request (`studio_renewal`,
  `ServerAuth::keep_token_expiry`). A token left unused for 90 days
  expires.

**What Studio has:**

- **A server list** in Studio's settings file: address, display name,
  username, role and when it last connected. The file holds no secrets.
- **The token in the system keychain**: the macOS Keychain, Windows
  Credential Manager, or the Secret Service on Linux, through the `keyring`
  crate, one entry per server address. Where no keychain is available,
  Studio keeps the token for the session only and asks again at the next
  launch.
- **An Open from server window**: server, then database, project and
  target, then the target's stacks by channel, with the date, the frame
  count and whether the stack is ready. It reads `GET /api/databases`,
  `GET /api/db/{db}/projects`, `GET /api/db/{db}/projects/{id}/targets`,
  and the color stack list that `psf-guard studio` already reads. A target
  without built stacks explains that and opens its stack page in PSF Guard.
- **Opening a target** (`studio/app/src/server/target_open.rs`):
  - It asks the server for the target's current stacks and compares each
    one's job, group and revision with the picture's `sources.json`.
  - When none changed and the store, its record and the document are
    there, the picture opens as it is: no download and no preparation.
  - A stack another picture on this computer holds at the same revision,
    such as another document of the same target, is linked from that
    picture's sources folder and not downloaded.
  - Only the remaining stacks are downloaded, with progress, then the
    reference frame's plate solve unless the folder has this revision's.
  - The store is then prepared in Studio (`local_tools::prepare`), with
    the document's tools run on this computer. A new picture's document
    is named after the target.
- **Recent targets** from servers on the start page.
- **A target without stacks:** Studio says the target has no channel stacks
  and offers **Build stacks in PSF Guard**, which opens the target's Stacks
  page (`#/stacks?db=&project=&target=`). The server has no request that
  builds a target's channels from defaults alone, so Studio does not start
  the build itself.
- **PSF Guard** in the top bar opens the panel that lists servers,
  databases, projects, targets and a target's pictures. The control socket
  and `psf-studio-mcp` can connect, browse, open, save a picture to a
  target, resolve a conflict and sign out.

**The link on a server with sign-in:**

- When Studio already has a connection to the link's server, it opens the
  target with that connection. The link needs nothing more.
- Otherwise the link carries a ticket. PSF Guard mints it over the session
  when the person clicks the button: one use, about a minute. Studio trades
  the ticket at `/api/auth/studio/token` for a token, as if the person had
  approved a code.
- Before Studio contacts a server that is not in its list to connect, it
  asks “Add <server> to PSF Studio?” and goes on only on **Add and open**.
  A link can come from anywhere, and a link to someone else's server would
  otherwise connect Studio to that server without the person choosing it.
  Only after **Add and open** does Studio trade the link's ticket or start
  a code connect.
- A link with no ticket to a server Studio is not connected to, such as one
  opened with a middle click, is checked first, so the question can say
  whether the server has sign-in. On a server with sign-in, **Add and
  open** starts the code connect, and Studio opens the target once the
  person allows the code. On a server without sign-in, **Add and open**
  adds the server and opens the target.

**When something goes wrong:**

- **The server answers 401**: the token was revoked or has expired. Studio
  shows the server as signed out, keeps open documents open, and offers
  **Connect again**.
- **The server answers 403**: the person's account is read-only, or the
  role changed since connecting. Studio keeps the document on this computer
  and explains that saving to the server needs an editor's account.
- **The server cannot be reached**: the server list keeps the last listing
  and offers **Try again**.
- **The code expires** before approval: Studio offers a new code.
- **The wrong account approved**: Studio shows the username it connected
  as, so the person can sign out and connect again.

**Security:**

- No long-lived secret appears in a URL or on a command line. The connect
  id never leaves Studio, and the user code alone cannot collect the token.
- Approval needs a signed-in session and a same-origin request, like other
  session requests.
- A user code has about 40 bits and lasts ten minutes. The server limits
  wrong codes per session and new connects per address.
- PSF Guard writes each connect, approval, denial and sign-out to the
  server's log. The remote audit log is per database and about sync, so it
  does not record them.
- For an `http://` address other than this computer, Studio warns that the
  token travels unencrypted.
- macOS ties a Keychain item to the program that wrote it. A Studio build
  not signed with the same identity, such as each development build, asks
  for Keychain access to the token the last build kept. Signed releases
  keep access.

### Saving pictures to a server

A person's work in Studio belongs to the project. PSF Guard keeps the
person's edits and the output. It does not keep what Studio can compute
again.

| Kept on the server | Not kept: Studio computes it again |
|---|---|
| The document: stages, steps and settings, layers, groups, palettes, crop, headroom and recipe | The tile store (`.pgtiles`) and its pyramid |
| Painted masks, heals and shared masks, which the document already holds as strokes | Downloaded channel stacks and clipped maps |
| The files the picture's file layers show, such as one an external editor saved | Tool results: star removal, Seiza models, deconvolution |
| Exports a person saves to the project, each with the document revision it came from | Derived planes, stretched stars and the GPU's textures |
| A preview image for lists | Prepared-store records and partial files |
| What the document was made from: the target, its channel stacks and their source fingerprints | Analysis and histogram samples |

A file layer's file is kept because nothing else holds that work: Studio
cannot make it again. Tool results are not kept even though some take
minutes, because the document holds every setting they need. Another
computer runs them again when it opens the document, as Studio does now when
it opens a document beside a new store.

**How the server stores a document:**

- **Where.** Each database has one Studio folder, with a folder per
  document in it: `<Studio folder>/<document id>/`, and the files in
  `<Studio folder>/files/`. The default Studio folder is
  `studio-documents/<db slug>/` beside the database registry. Settings can
  choose another folder per database (`studio_dir` on the registry entry);
  see “The Studio folder and moving it”. The folder is not a cache
  directory, so cache cleanup never removes it. Nothing is written to the
  Target Scheduler database. When a database's slug changes, its default
  folder is renamed with it, after the registry was saved with the new
  slug: a save that fails leaves the folder under the old slug. If the
  rename fails, the registry keeps the old folder as the chosen one.
- **A chosen folder that is missing** is not created. While a folder a
  person chose is not there, as when its drive is not connected, every
  route below `/studio-documents` answers 503 with a message that shows the
  folder, and `GET /studio-home` returns the same message as
  `folder_error`. Only the default folder is created when it is missing.
- **The record**: the document id, its name, the project and target, the
  channel stacks it was made from with their source fingerprints, the
  current revision, who saved each revision and when, and the color card it
  started from (kind, palette, crop and star settings). `studio-run` takes
  the card as options today because the document has no place for it.
- **Revisions.** Each save writes the document JSON as a new revision. The
  server keeps the last 50 revisions and every revision an export or an
  edited file refers to. A person can open an earlier revision from the
  document list.
- **Files** are stored once by content hash (SHA-256): the edited file,
  the image files a picture's layers show, exports and previews. A revision
  lists each file it uses as `{ role, sha256, name }`, so Studio fetches a
  file by its hash and reads what it is for from the record. The server
  keeps no list of roles: Studio chooses them, and a role is any line of
  text up to 64 characters. A file may be up to 8 GB. Uploading a file the
  server already has costs one request.
- **How long a file is kept.** A file stays while a kept revision, a
  revision's preview or an export uses it. Dropping a revision beyond the
  last 50 removes a file only when no kept revision of any document and no
  export uses it. A file no revision uses yet is kept for an hour, the time
  between an upload and the save that uses it.
- **Writes** go to a temporary file and are renamed into place, as other
  generated files are.

**The Studio folder and moving it:**

`GET /api/db/{db}/studio-home` returns the folder in use, the default
folder, how many pictures, exports and bytes the folder holds, and a move
that is running or stopped. Settings shows it under **Database & files ›
Edit database › PSF Studio files**. The routes that change the folder need
`--allow-database-management`; a Studio token cannot call them.

Choosing another folder moves the files. PSF Guard moves them and does not
read two folders, so a database's pictures are always in one place.

A move covers only the store's own layout: each folder that has a document
id as its name, with its contents, and each file in `files/` that has a
SHA-256 as its name. The preview's counts, the copy, and the removal from
the old folder all read that layout and nothing else, so any other file or
folder in a Studio folder stays where it is. The steps:

1. `POST /studio-home/preview { folder }` counts the files and bytes the
   move would copy, the files the new folder already holds with the same
   contents, and the files it holds with other contents (conflicts). It
   writes nothing. A folder that cannot be used is refused with a message
   that shows the folder and the reason: a relative path, a folder the
   server cannot create or write to, a folder inside the folder in use or
   around it, another database's Studio folder, a folder that overlaps an
   image folder of any database, or one that overlaps the server's cache,
   stack or calibration folder. The message shows the folder it overlaps.
   A blank folder means the default one, which is not checked against image
   and storage folders. A move does not start while the folder in use is a
   chosen one that is missing.
2. `POST /studio-home/move { folder }` starts a job, with a row in the job
   line. The move does not start while there is a conflict or too little
   free space.
3. The job copies every file to the new folder through a temporary file
   that is renamed into place. The old folder is only read, stays whole and
   stays in use: Studio opens pictures from it. A save, an upload, a rename
   or a delete is answered 503 until the move ends, so no file is written
   to the old folder after the copy passed it.
4. When every file is copied, the job writes the new folder to the
   registry and switches the running server to it while it holds the lock
   every Studio document request takes. A request reads one whole folder or
   the other.
5. The job removes from the old folder each of the store's files that the
   new folder holds with the same contents, then the store's temporary
   files (`files/.incoming-<32 hex>` and `.<name>.<32 hex>.saving` in a
   document's folder), then the store's folders left empty, then the old
   folder itself if nothing is left in it.

A file already in the new folder is never overwritten. A file under
`files/` with the same name and size is the same file, because its name is
its hash; a record or a revision is compared byte by byte.

The job keeps a journal at `studio-documents/<db slug>.move.jsonl` beside
the registry: the old and new folders, then one line for each file before
the job writes it. `POST /studio-home/move/stop` ends the job after the
file it is copying. After a stop, a failure or a server restart, Settings
offers two actions:

- **Finish move** (`POST /studio-home/move` with the same folder) copies
  what is missing, and copies again a record that a save changed since.
- **Undo move** (`POST /studio-home/move/undo`) removes from the new folder
  the files the journal lists, and the store's folders the move wrote in
  that this leaves empty. A file that was there before the move is not in
  the journal and stays. An undo and a move of one database do not run at
  the same time.

If the server stops after the switch, the journal's new folder is the
folder in use, and **Remove old copies** finishes step 5. A database's slug
cannot change while a journal exists.

**Endpoints:**

All below `/api/db/{db}/studio-documents`, which the Studio token scope
allows:

- `GET ?project=&target=`: the documents of a project or target.
- `POST`: a new document, with its first revision. Studio chooses the
  document's `id` and keeps it in the picture's link before it sends the
  create. A create sent again with that id, after its reply was lost,
  answers the document the first one made; it answers 409 when another
  save came after it.
- `GET /{id}` and `GET /{id}/revisions/{revision}`: the record and a
  revision's JSON.
- `PUT /{id}` with the revision the save started from. When another save
  arrived first, the server answers 409 with the newer revision. Each
  revision records the SHA-256 of its text: a save sent again after a lost
  reply, whose text is the current revision's and whose base is the one
  before it, is answered as saved.
- `HEAD` and `PUT /files/{sha256}`: check for a file, and upload it. The
  server checks the hash and limits the size.
- `GET /files/{sha256}`: download a file.
- `POST /{id}/exports`: record an uploaded export against a revision.
- `DELETE /{id}`: delete a document, only with a session or an editor's
  Studio token.
- `PATCH /{id}`: rename a document, with no new revision.
- `GET /{id}/processing`: the document as a Color processing setup, for
  **Save as a Color setup**, which saves through the setups API.

**Saving from Studio:**

- Studio saves five seconds after edits stop. Quitting or closing the
  window saves at once and waits up to 15 seconds for the server; GPUI
  gives a quit handler only 200 ms, so Studio's own loop holds the quit.
  Opening a revision saves nothing: the link marks it as opened, and the
  text Studio reads it as counts as sent.
- **The preview** is 1024 pixels on its long side, with HDR highlights
  rolled off above 0.8. An export's is made from the export's pixels and
  stored with the revision the export came from. A save sends one at most
  every ten minutes, and always on quitting: the GPU draws the final
  picture once from the pyramid level a fitted view would use and reads it
  back (`Renderer::preview_picture`), because the CPU renderer has no
  reduced-resolution mode. The save waits up to five seconds for it, then
  goes without one. It is drawn even while the window shows nothing.
- **Earlier revisions.** Choosing a document in the panel lists up to 12
  earlier revisions under it. One opens as a picture of its own
  (`<target>-<id>-r<n>`), linked to the newest revision, so its edits save as
  a new revision after the newest and edits to the newest copy stay put.
- **Two computers.** Each save sends the computer's name; the revision
  keeps it (`saved_from`, at most 64 characters). Studio's list says a
  document may still be open on another computer when that computer saved
  it in the last ten minutes. The web list shows the computer too.
- **Names.** A picture from stack files is named from OBJECT, never from a
  file's hash (`is_generated_name`: 16 or more hex digits, perhaps with
  " (copy)"); a hash name shows as “Untitled picture” and takes the
  target's name when the picture is put on or opened from a target.
  Studio renames in the top bar as an edit, and a save sends the name only
  when it differs from the server's name as the link last saw it
  (`ServerLink::name`), so a rename on the project page
  (`PATCH /studio-documents/{id}`, no revision) is kept and taken in.
- **Changed stacks.** A record's stacks keep the frame they were
  registered to and their size. Opening compares them with the target's
  stacks: the same frame and size open with a note; another frame or size
  asks first.
- **The project's document list** sits under **Stacks** on the stacks page,
  with previews, exports to download, **Open in PSF Studio** (the link
  names the document), **Save as a Color setup** and **Delete**. Saving as
  a setup reads `GET /studio-documents/{id}/processing` and saves through the
  existing setups API, so the editor check stays where it was.
- **Exports** go to the project when **Also save to the project** is on,
  which it is for every picture from a server.

**Two computers, one document:**

- **A save that started from an older revision** gets 409. Studio keeps the
  person's edits and offers **Save as a copy** or **Open the newer version**,
  which discards this computer's unsaved changes after a confirmation.
- **A revision saved elsewhere while a picture is open in Studio** is
  found before the next save. When Studio's window comes to the front, and
  every minute while it is there (`follow_newer_revision`, on the tick the
  server save runs on), Studio reads the document's record on its own
  thread. A newest revision after the link's is kept as
  `ServerSave::newer`, and the top bar shows `NewerRevision::line()`:
  “Changed in PSF Guard by ana” for a revision whose `saved_from` is
  `PSF Guard web`, “Changed on Dome PC by ana” otherwise, with **Open the
  newer version**. Studio does not replace the open picture. A check that
  cannot reach the server changes nothing and is made again later.
- The document list shows when a document was saved from another computer in
  the last few minutes, so two people see that they are both editing it.
  The server does not lock documents.

**Offline and failures:**

- When the server cannot be reached, Studio keeps saving on this computer
  and uploads the newest revision when the server answers again. It uploads
  only the newest, not every save in between.
- A file upload that fails is tried again. The revision that names it is
  saved only after the file is on the server, so a revision never refers to
  a missing file.

**When the stacks change:**

The server may build a target's stacks again with more frames. When Studio
opens a document whose stacks' fingerprints differ from the record's:

- **The stacks are the same size and registration**: Studio opens the
  document with the new stacks and says that they changed.
- **The size or registration differs**: masks, heals and the crop are in
  document pixels and would be misplaced. Studio explains that, and offers
  **Open with the new stacks** or **Cancel**. Studio cannot offer the old
  stacks, because the server does not promise to keep a stack after it is
  built again.

### Rendering a picture on the server

PSF Guard's server renders a Studio document with the code PSF Studio's
export uses. The owner's decisions: the server runs the tools itself,
through its workers; a tool it lacks is left out and listed, never drawn
differently in silence; the CPU render is the reference, and a preview is
that render reduced; the newest request for a preview wins.

**What the server runs, and what it cannot.**

- **The store**: `psf_studio_core::prepare::prepare_store`, in process, as
  `psf-guard studio-sources` runs it. The stacks are read where they are in
  the stack store: the record's stack fingerprints are found among the
  target's current channel stacks (one-shot-color channels and imported master
  lights among them) by job and group, or by filter when the channel was built
  again as another job. The Linear tools and deconvolutions run on the
  server's workers (`WorkerTools`). Red, green and blue are calibrated
  against Gaia from the reference frame's plate solve, which the job takes
  from the server's cache or solves.
- **Tools after the Linear stage**: `late_tools::run_step` on the server's
  workers, each on the image the tools before it leave. RC-Astro's tools,
  GraXpert and Seiza's models run where a worker offers them.
- **The render**: `render::render_document` on the CPU, at full size.
- **A tool no worker offers** is not run. A Linear tool step is turned off
  in the copy of the document the store is prepared from, so the store's
  record leaves it out and the render lists it as “(not run)”. A late tool
  with no result is listed the same way. The rendered file's record keeps
  both lists: `not_drawn`, what the picture is without, and
  `tools_unavailable`, each tool with the reason. The server takes no tool
  result from PSF Studio.
- **A picture whose stacks the server lacks** cannot be rendered: one made
  from stack files on another computer, or one whose channel was removed.
  The routes answer 409 with the reason.
- **The GPU.** The server has nowhere to draw a live canvas. Seiza's GPU
  compositor needs no window, and the server's Seiza already uses wgpu for
  stacks; the scene crate's `gpu` feature is not turned on in PSF Guard
  yet. It would take turning on `seiza-compose/gpu` in the root crate,
  uploading the store's tiles as the canvas does (`Bands::gpu_inputs`, now
  driven by `studio/render`), and holding the result to the CPU render as
  the parity report does. An export and a preview stay on the CPU render
  either way.

**Where the files are.** Below `<cache>/<database>/studio/<document id>/`,
all of it made again when it is gone:

| File | What it is | Named by |
|---|---|---|
| `<store>.pgtiles`, `<store>.prepared.json` | The tile store and its record | The first 32 hex digits of the SHA-256 of the store's planned key (`planned_key`: each stack's job, group and revision, the Linear steps that run with their settings, continuum subtraction, the stretches kept in the store) and the Gaia photometry catalog's signature |
| `sources/` | The Linear tools' results, the plate solve of the first stack and the fitted backgrounds, which every store of the document is prepared from: a new store after a change to the Linear steps reads the tools' results and the solve kept here, so a tool whose image did not change does not run again | The document |
| `<store>.late/` | The late tools' results. When a store is written, the results its document's other stores kept are linked in: a result's name says what its image depends on, so one that still applies is found | Each by its step's identity |
| `renders/<key>.png`, `.tif`, `.fits`, `.xisf`, `.avif` with `<key>.json` | A rendered file and its record | The SHA-256 of: the store's key, the document without its name and without what a file layer records of another computer (for a preview, without its Export stage too), each layer file's hash and whether the server has it, each late tool's identity and whether it has run, `seiza_compose::OUTPUT_VERSION`, `psf_studio_scene::SCENE_VERSION`, the output (preview size or export format) and the place |
| `files/<sha256>.<extension>` | A layer file under a name its reader needs: a link to the Studio folder's copy, or a copy across volumes | Its content |

The store's name is not a second key: it is the store's own key without
what color calibration did, which is not known until the store is
prepared. The store's full key is read from the store and is part of each
rendered file's name. A tool's version is not part of a rendered file's
name; a tool's result is, by its identity and by whether it is there.

Every file is written beside its place and renamed. A rendered file is
served only with its record, which is written after it.

**Jobs.** Two per database, each a runner on `CatalogJobs` with a row in
the job line and Stop (`crates/guard/stack-preview/src/studio_render.rs`):

| Job | Does | Row |
|---|---|---|
| Preparing | The store when the cache has none, then each late tool without a result | **Preparing *picture***, then **Running *tool* on *picture*** |
| Rendering | One render of a prepared picture, and its file | **Rendering *picture*** |

- A request for a file the cache has is answered with it. Otherwise it
  joins the render job when the picture is prepared, and the preparing job
  when it is not; a prepared picture's requests go on to the render job.
- One picture is prepared at a time per database, and one is rendered at a
  time. A render does not wait for another picture's preparation.
- A preparation waits while builds of the target's channels are queued,
  running or being prepared, as a color composition does.
- A request is `Interactive` when a person asked (a draft, an export, or a
  page that says so), `Viewed` when a page shows the picture, and
  `Background` when the server renders a picture again after its stacks
  changed. A page's `priority=interactive` counts only from an account
  that may write Studio documents; a reader's request is `Viewed`. A
  person's holds the interactive guard. The others wait for a
  person's work before the store, before each tool and before the render,
  and their row says what they wait for.
- Workers are leased for each of those steps, and Seiza runs in a
  `ComputePool` of them. A tool's task runs on a worker while the job's
  thread waits and holds the lease.
- **The newest request wins, within a slot.** Two requests for the same
  document (a revision, or a draft by its hash), output and place are one
  request: the second joins the first and raises its priority. A slot is
  one output of one picture at one place, for the picture's saved
  revisions, or for the drafts one person posts. A newer request takes the
  turn of an older one in its slot that waits, in either job, and stops one
  that is rendering. The older request's status says it was replaced.
  - A draft and a saved revision are in different slots, and so are two
    people's drafts. A person's draft, the picture a page shows and the
    render after a channel build wait side by side, and all are rendered.
  - A request never takes the turn of a more urgent one, and never stops
    it. A page's request for revision 5 waits beside a person's request
    for revision 4.
  - Requests are ordered as they were made. A request that reaches the
    render job late, because its picture had to be prepared, does not take
    the turn of a newer request that was prepared already: the late
    request ends as replaced.
  - A request that repeats one whose job is ending, because it was
    replaced or stopped, waits for a new turn. It does not end with that
    job.
  - A preparation whose last request left goes on only while it writes
    the store the new request reads.
- Stop ends a preparation before its store is written, or ends the tool in
  hand; it ends a render before its file is written.

**Routes**, below `/api/db/{db}/studio-documents/{id}`:

| Route | Answers |
|---|---|
| `GET /render?revision=&draft=&size=&place=&priority=` | 200 with an sRGB PNG when the cache has it; else queues the request and answers 202, as every preview does while it is generated. `size` is `screen` (1,024 pixels on the long side), `large` (2,048) or `full`. `place` is `final` when left out, a place's word, or a place as JSON. `priority=interactive` when a person asked. |
| `GET /render/status` with the same query | Where the request stands (`ready`, `generating` or `error`), what the server is doing, and `not_drawn` and `tools_unavailable`. It queues nothing. |
| `POST /studio-documents/render/generation-status { requests: [{ document_id, revision?, draft?, place?, size? }] }` | Where several pictures' renders stand, in the order asked, for the shared preview poller: at most 200 a call. Each answer has `state`, `error`, `stage`, `detail` and `percent`. A request the status route would refuse is answered in its place with `state: "error"`, `refused` (the HTTP status: 404, 409 or 400) and, when something is missing, `missing: "draft"` or `"document"`. It queues nothing, and a reader may call it. |
| `POST /render { document, size?, place? }` | Renders a draft: 202, or 200 when it is rendered already, with the draft's hash, which the two routes above take as `draft`. The server keeps a picture's last four drafts in memory. |
| `POST /export { format, save_to_project?, revision?, draft?, place? }` | Writes the picture as `tiff`, `tiff32`, `png`, `fits`, `xisf` or `avif`: 202 while it is made, 200 once it is. With `save_to_project`, the file goes into the Studio folder and the document's record lists it with its revision, as an export PSF Studio uploads. |
| `GET /export` and `GET /export/file` with those fields as a query | Where an export stands, and its file. With `save_to_project`, the export is `ready` once the document's record lists it for that revision, and an export that could not be kept is an `error` with the reason. Revisions with the same pixels share one rendered file, and each is kept by its own request. |

404: a document, a revision or a draft that is not there. 409: a picture
whose stacks the server lacks. 400: a place, size or format that cannot be
read, a revision and a draft together, or a draft's export to keep in the
project. A reader may read, the batch status included; the draft render
and the export are writes, which the auth middleware allows an editor and
an editor's Studio token.

A failure's text may quote a folder or a file on the server. An account
that manages the server reads it in full. Any other account reads that the
server could not prepare, render or keep the picture, and the full text is
in the server's log.

**Formats.** A preview is an sRGB PNG at 8 bits. An export is FITS or XISF
as 32-bit floats in the working space, TIFF at 16 bits or as 32-bit floats
in the working space, PNG at 16 bits, JPEG at 8 bits, or AVIF as HDR. The
server writes the file with PSF Studio's writer
(`psf_studio_scene::export::write_file`), so its files are PSF Studio's: a
TIFF carries the working space's ICC profile, a PNG or JPEG is in the
document's `output_space` (Display P3 by default) with its profile, and a
FITS or XISF names the working space in a `COLORSPC` card. The profiles are
built with Little CMS in `psf_studio_core::icc`, from Seiza's matrices
for each space.

**Cleaning up** (`studio_render/sweep.rs`). Once an hour, on the storage
budget's timer, and when a document's store is written, the server sweeps
the Studio cache. A document's stores other than the one its newest
revision is prepared into go once no render has read them for an hour,
with their late tools' results. The document's `sources/` folder stays
while the document does; the storage budget may cull it when none of the
document's stores is in use. A rendered file nobody asked for in
30 days goes, and a temporary file a stopped server left goes after a day.
A deleted document's folder goes with the document, and again in each
sweep. The storage budget culls stores, rendered files and copies of layer
files not used in the last 15 minutes, least recently used first, after
image previews and before stack checkpoints. A layer file is a copy only
when the cache and the Studio folder are on different volumes.

Neither the sweep nor the storage budget removes a store that a request
waits for or a job works on, in either job, nor that store's sources, tool
results or its document's layer files. A job also marks its store as used
before each tool and before the render.

### Editing a picture on the web

PSF Guard's page for a picture (`static/src/components/studioPicture/StudioPicture.tsx`,
at `/studio-picture/{id}`) shows the picture's tree, the server's render
of the selected row, and the row's controls. The owner's decisions: the
web edits what needs no canvas tool; the tree has the rows PSF Studio's
has, in the same order; a web edit is saved on an explicit **Save** as a
new revision; nothing locks, and a save from an older revision gets the
409 a save from PSF Studio gets.

**The edit commands.** `crates/shared/psf-studio-core/src/studio/edit.rs` has
every edit the web makes, as `EditCommand`, and `apply_edits(document,
commands)` applies them to a copy through the document's own methods:

| Command | What it does |
|---|---|
| `set_step_setting { step, path, value }` | Sets the control at `path` of a step: see [One control schema](#one-control-schema-for-studio-and-the-web). |
| `set_step_enabled`, `set_step_opacity` | A step on or off; the opacity of a step of a layer or of the picture. |
| `set_layer_enabled`, `set_layer_opacity`, `set_layer_blend` | A layer or a group shown, its opacity, how it blends. |
| `add_picture_step { operation, step?, layer? }` | Adds one of `addable_picture_steps()` on top of every layer with `starting_settings`. |
| `remove_picture_step { step }` | Removes such a step. |
| `set_hdr`, `set_headroom`, `set_knee` | The picture's HDR switch, headroom and knee. |
| `choose_recipe`, `choose_palette` | One of the recipes or palettes the inputs can fill. |
| `set_range_mask { of, from?, to?, softness? }` | The numbers of a mask by brightness. |
| `use_pixel_math_template { step, name }` | Writes one of `Document::pixel_math_templates` into a Pixel math step. |

A Pixel math step's expressions are controls of the kind `expression` in
the control schema, set with `set_step_setting`. The web page adds the
step, writes its expressions and uses a template.

A number is held to its control's range. A command that does not apply is
refused with the reason, and then no command of the request is applied.
`EditCommand::from_json` refuses a command that is not in the list and
names the commands there are and what PSF Studio edits (`EDITOR_ONLY`).
A recipe that shows stars is refused when the picture has no stars input:
PSF Studio adds the star removal tool and runs it.

The same commands applied to the same document make the same document: a
command that adds a step is answered with the ids it made, and applying
it again with those ids makes the same step.

PSF Studio's control socket has commands of its own for some of these
edits (`set_step`, `set_layer`, `set_headroom`, `use_recipe`,
`remove_step`). They also change what the window selects and start tools,
so they still call the document's methods themselves and not
`apply_edits`. The inspector's blend menu and its first-stretch test call
the methods the commands use (`Document::set_layer_blend`,
`Document::is_first_stretch`).

**The routes**, in `crates/guard/stack-preview/src/studio_render/web_edit.rs`:

- `GET …/{id}/tree?revision=|draft=` answers the rows of `tree_rows` with
  every input open; the page folds an input's rows. Each row has its name
  and words (`Row::name`, `Row::words` in `row_text.rs`, which PSF
  Studio's tree shows too), the place the render route takes for it, and
  what it can set: the ids of the controls it shows with their values
  (`shown_controls`, `control_value`), its opacity and blend, the numbers
  of its mask by brightness, the picture's HDR settings, and what PSF
  Studio edits of it. A step whose tool the server cannot run, or has not
  run yet, has a note. The picture's recipes and palettes are listed with
  the one in use. 200; 404 for a picture, a revision or a draft the server
  does not have; 400 for an id that is not one.
- `POST …/{id}/edit { base: {revision}|{draft}, commands }` applies the
  commands to the base and keeps the result as a draft in the store the
  render route's drafts are in, so the render, tree and save routes take
  its hash. It answers the hash, the commands as applied, the draft's tree
  and the keys of the rows that changed. It saves and renders nothing: the
  page asks the render route for the draft. 200; 400 with the reason for a
  refused command; 404 for a draft the server has forgotten.
- `POST …/{id}/save { draft, base_revision }` saves the draft through
  `StudioDocuments::save` as the revision after `base_revision`, by the
  signed-in user, with `saved_from` `PSF Guard web`
  (`studio_documents::SAVED_FROM_WEB`). 200 with the record; 409 with the
  record as it is when another save arrived first; 404 for a forgotten
  draft.

The tree is a read. An edit and a save are writes, which the auth
middleware allows an editor.

**A web save keeps the revision's files.** A revision lists the files it
uses: the picture's history, the files its layers show and a file an
editor saved. The store deletes a file no revision uses. The web page
changes none of these files, so the save route gives the new revision the
`files` list of the base revision, unchanged.
`a_save_writes_the_next_revision_with_the_base_revision_s_files` holds
this.

**Drafts.** The server keeps a picture's last four drafts in memory. The
page keeps the commands it has applied since the saved revision. When the
server answers 404 for a draft, the page posts those commands again with
the revision as their base, which makes the same draft under the same
hash, and goes on.

**The page.** A slider that moves sends its last value once it has rested
for a quarter of a second, and requests go one at a time, each from the
draft the one before made. The picture is drawn through the shared preview
poller with a `studio_render` descriptor that names the draft and the
place. The picture rendered before stays on screen until the new one has
loaded. A draft that changes only layers, the picture's steps or the HDR
settings reuses the prepared store; one that changes an input's step
prepares the store again.

### Parity: what is guaranteed, and which tests hold it

The same document must give the same pixels in PSF Studio's export and on
the server, and nothing may be drawn differently without being listed.

**Guaranteed.** On one computer and one build:

- The same stacks and the same document prepare the same store: every
  plane of every level holds the same samples, bit for bit, under the same
  key.
- The same store bytes, the same document, the same layer files and the
  same tool results give the same 32-bit float output from
  `render_document`, bit for bit, each time, with any number of threads,
  and for any place of the tree.
- The server writes what `render_document` returns. Its FITS export has
  those samples, and its preview is those samples reduced by
  `export::write_preview_of_side`.
- Whatever the document asks for that the picture lacks is in
  `Rendered::not_drawn`, and so in the rendered file's record: a tool that
  has not run, a layer whose file is missing, a stretch Seiza refused, an
  Output stretch that is a layered stretch, and a step of an operation
  this build does not know, which a newer PSF Studio may have written.

**Not guaranteed.**

- *Across computers, processors or operating systems.* Another processor,
  another set of CPU features or another system's mathematics library may
  round differently, so a store or a render made elsewhere may differ in
  the last bits. A store is not compared across computers; the server
  renders from the store it prepared.
- *Across builds.* A release that changes a picture's pixels raises
  `psf_studio_scene::SCENE_VERSION`, or takes a Seiza release with another
  `seiza_compose::OUTPUT_VERSION`. Both are part of a rendered file's
  name, so the server renders the picture again.
- *With tools of another version.* An external tool (RC-Astro's, GraXpert,
  Seiza's models) may give another result in another version or on another
  computer. The server runs its own tools and takes no result from PSF
  Studio, so a picture with tool steps can differ between the two.
- *The canvas against an export.* The canvas is Seiza's GPU render of
  tiles held as half floats, with Output stretches and Texture resolved
  from 64 patches until the whole-picture measure corrects them. Seiza's
  tests hold its GPU render to its CPU render within their tolerance, the
  parity report measures the two on a real store (7e-4 at most
  on one), and the correction's thresholds are 1/255 for a stretch and
  10% for the noise. The canvas is never bit for bit the export.
- *An export's file against the render.* A 16-bit TIFF or PNG, an AVIF and
  an 8-bit preview quantize the samples. FITS, XISF and a 32-bit TIFF
  hold them as they are.

**The tests.**

| Test | Holds |
|---|---|
| `rendered::tests::every_operation_of_a_document_has_a_drawing` (`crates/shared/psf-studio-scene`) | `RENDERED` lists what a render does for each of `STEP_OPERATIONS`: drawn, prepared into the store, a tool whose result is read, or not drawn with the reason. Adding an operation to PSF Studio without an entry fails. |
| `parity_tests::each_drawn_operation_changes_the_picture` | For each operation marked Drawn, a document with one such step renders to other bytes than with the step off, with nothing listed as not drawn. |
| `parity_tests::a_step_that_draws_nothing_is_silent_only_when_it_is_known` | An unknown operation and a layered Output stretch are listed as not drawn. |
| `parity_tests::every_part_of_the_document_with_everything_changes_the_picture` | One document with every drawn operation, every blend mode, a group, a group that passes through, a clipped layer, painted, shared and range masks, heals (one with a stored match), a file layer, headroom, a turned crop, and stretched and reduced stars: each part changes the picture when it is taken away. |
| `parity_tests::the_document_with_everything_renders_to_the_pinned_bytes` | That document's render has the SHA-256 pinned for the kind of computer it runs on (`PINNED`), and a few pixels within 2e-3 on every computer. The digest changes only with a deliberate change to rendering, together with `SCENE_VERSION` or Seiza's `OUTPUT_VERSION`. |
| `render_tests::a_render_gives_the_same_bytes_each_time`, `…_with_any_number_of_threads` | The same bytes each time, and with thread pools of one, two and seven threads. |
| `studio_render::tests::parity_tests::the_server_renders_a_full_document_as_render_document_does` (`crates/guard/stack-preview`) | The server's FITS export and preview of a document with all of the above equal `render_document` called on the server's store, bit for bit, for the final picture, an input after a Linear step, a layer, a shared mask and a layer's mask. |
| `…::a_store_prepared_twice_holds_the_same_planes` | Two preparations of the same stacks and document hold the same samples. `a_real_store_prepared_twice_holds_the_same_planes` (ignored; set `PSF_GUARD_STUDIO_RENDER_STACKS`) repeats it on real stacks and prints what differs. |
| The scene builder's matches on `LayerSource`, `MaskRecord`, `BlendMode`, `StrokeMode` and the stage of a step | Each lists every variant, so a new one does not compile until someone decides how it is drawn. |

PSF Studio's export is not run in these tests: it calls `render_document`
with the store PSF Studio prepared, and the server's tests call the same
function with the server's. What the two programs can still differ in is
the store, when each prepared its own from the same stacks with tools of
different versions.

## Driving Studio from an assistant

Each window
listens on a control socket, `$TMPDIR/psf-studio/<pid>.sock`, made by
`studio/app/src/control.rs`, which only its user can open
(`--no-control` turns it off). A request is a line of JSON; Studio answers
it on the UI thread, within a few frames, as it does a click.
`psf-studio-mcp` (`studio/mcp`) is a Model Context Protocol server over
standard input and output that forwards its tools to these sockets.

- **State.** The rows a person can select, with their ids and settings;
  the selection; each pane's label, the place wanted, the place drawn and
  what the pane leaves out;
  the status line; the inputs whose tools changed since the store was
  prepared; the histogram's clipping; the loupe's last reading; and what
  Studio is still busy with.
- **View.** Move the view to a document pixel and a zoom, turn the
  Clipping view or the map of signal to noise on or off, and read the
  pixels around a document pixel with the loupe.
- **Edits.** Select a row, divide the canvas, merge settings into a step
  or a layer, run the tools. In a merge a `null` removes its key, and a
  stretch switched to another kind starts from that kind's settings. Edits go through the document as a person's
  do, and are saved the same way.
- **Waiting.** Busy lists what keeps the canvas from showing the document
  as it is: scenes being built or not yet drawn in their panes, a frame
  to draw, tiles loading, tasks and tool runs, and samplings not read.
  The server waits until it has been empty twice.
- **Seeing.** A capture copies the next frame the render thread draws, as
  the display was given it: 8-bit, or half floats on an extended surface,
  which the request may divide by a value (such as the HDR peak) before
  it is encoded. A covered window's surface has no texture, so a frame to
  capture is then drawn into one of the surface's size. A sample renders
  a region of the final picture on the CPU at full resolution, as an
  export does, and returns each channel's values with the shares above
  SDR white and at the peak, and an image of the region. It renders the
  region with 256 pixels of the picture around it: Seiza's render takes
  the area it is given as the whole picture, so a heal copying from
  outside a small region would otherwise copy the region mirrored.

The server opens a window on a copy of a document unless asked not to,
and closes only windows it opened: a window a person works in is theirs.

## The interface

Photoshop's and Affinity's layer panels are the guide where they agree:
the top layer is listed first, each row has its own switch, an edit that
belongs to one layer is indented under it, and rows move by dragging.

### What is being edited is always shown

A line under the top bar states what is selected, what it applies to, and
what the tool in hand will change: “the mask OIII signal, shared by 2
layers · The mask brush takes away from this mask.” While a mask is
selected, or the mask brush is in hand, the line is marked in amber and
reads “Editing a mask”, because a stroke then changes where layers show
and not the picture itself.

### Removing what is in use

`Studio::remove_act` and `remove_warning` ask before removing a computed
mask that layers use, or a layer that other layers are clipped to: the
first click only shows who uses it and what happens to them, with Remove
anyway and Cancel.

### The top bar and the tool strip

The top bar is in groups, left to right, with a line between them
(`studio/app/src/panels/top_bar.rs`):

| Group | Controls |
|---|---|
| Picture | The picture's name, **Open** (the start page) and **PSF Guard** (the servers panel) |
| History | Undo and Redo |
| View | The four pane layouts, **View stretch** and **Proof** |
| HDR | The HDR switch, and the stops of headroom while it is on |
| Inspection | Clipping, Signal to noise and the Loupe |
| Run, at the right end | The run's progress, **Stop**, the tools to run with **Run tools**, and Help |

A control's look says what kind it is:

- **A mode** is one of a joined set on a dark ground, of which exactly one
  is lit: the pane layouts, and the tools.
- **A toggle** is a button of its own, lit while it is on: Open, PSF
  Guard, View stretch, Proof, HDR, Clipping, Signal to noise, the Loupe
  and Help.
- **An action** has no ground until the pointer is over it: Undo, Redo,
  and the plus and minus of the headroom. One that cannot be used now is
  dimmed.

Controls a person learns once are icons, each with a tooltip of its name
and a few words on what it does, an accessible name and the button role.
Words stay where an icon would not be understood. The icons are line
drawings on a 20 by 20 grid (`studio/app/src/controls/icons.rs`), built into the
program and drawn by GPUI's `svg()` from their text, so the application
needs no asset files.

- **The tools are a strip down the canvas's left edge**: one in hand at a
  time. A tool that cannot be used is dimmed, and its tooltip says why.
- **The settings of the tool in hand are in a bar above the canvas**
  (`tool_options.rs`). The bar is always there, so the canvas keeps its
  size when the tool changes.
- **The inspector shows the selected row and nothing else.** What belongs
  to the row's painted mask is part of the document, so it stays there
  under **Painted mask**.
- **View stretch and Proof are panels that float under their buttons**,
  over the canvas, because neither is part of the selected row. The proof
  is Seiza's `DisplayMapping::for_screen`: the present pass brings each
  color inside the picture's output space with the picture's intent, as
  the export does, then inside the screen's gamut with the screen's
  intent. The picture's intent is saved with it
  (`Document::output_intent`). The screen's is this computer's
  (`canvas.json`).

Two marks follow the picture's name in the top bar, each in a place of its
own so nothing after them moves (`activity.rs`). The save mark is the
server copy's state as an icon, saved, saving or not saved, with the
sentence in its tooltip; a picture on no server has none. The activity
mark is lit while anything is under way (`Studio::busy`: scenes being
built, tiles loading, planes worked out, the picture sampled, a run of the
tools), and its tooltip lists what. While a picture that has just opened
is still being built, a line at the foot of the canvas says so, until
Studio is first idle.

### Sliders

A slider's row has three columns that line up from row to row
(`slider_row`): its name, the slider, and its value at the right, with
room kept at the end of every row for an eyedropper. A name too long for
its column is cut short, so names are a few words. The edge between each
side pane and the canvas drags to set that pane's width, between 280
points and half the window; both widths are kept in `canvas.json`.

A drag moves a slider with the pointer; with Shift held it moves a tenth
as far and carries on from where the slider is (`sliders.rs`). A slider of
a number over a straight scale (`value_slider`: stretch settings, Tone and
color, the narrowband balance, an adjustment's amount, the HDR knee, the
view stretch) lands on two decimals in a plain drag and on any value in a
fine one, shows a value's decimals beyond two up to four, and turns its
number into a field on a click, where a typed value is placed as typed.
The other sliders (percentages, sizes in pixels, logarithmic scales) have
the fine drag, and their number can be clicked and typed over as well.
Such a slider has no range of its own to place a typed number in, so
Studio finds the position at which the slider's label shows the number
(`sliders::Search`): each end first, to learn which way the number runs,
then halving between them, one position for each drawing of the window.
The value is set to the digits the label shows.

### The eyedropper

A setting that is a brightness of the picture has an eyedropper button at
the end of its row (`eyedropper.rs`): a generalized hyperbolic stretch's
Symmetry point, Protect below and Protect above, and
the From and To of a mask by brightness. The button arms the pick, the
line above the canvas says so, the next click on the picture sets the
setting, and Escape cancels the pick.

The click reads the picture the step works on, not what a pane shows: the
row before a Stretch step with no view stretch, so an input's first
stretch gets its samples as they are; the picture beneath an adjustment or
a step; or a layer on its own for the layer's own mask by brightness. A
square of five pixels about the click is rendered on the CPU as an export
renders it, and the setting takes the mean brightness. The control socket
has `pick` for the same. While a pick is armed the pointer over the canvas
is a crosshair and the loupe is on, and goes back as it was afterwards. A
Tone curve's eyedropper adds a control point at the brightness clicked.

The canvas holds its tiles as half floats (`R16Float`), about three
significant digits. A steep stretch of faint sky spreads those levels
apart, and a histogram bin that catches one level more than its neighbors
stands up as a spike in a regular pattern, so on such a canvas the counts
are smoothed along the scale (`Histogram::smooth`). **Settings › Canvas ›
Samples** keeps a choice of 32-bit samples in `canvas.json`
(`canvas_settings.rs`) and applies it at once (`Renderer::set_float_tiles`
makes the tiles again): the tiles are then
`R32Float` where the GPU filters that format (`Output::float_tiles`,
`TileSource::tile_float`), at twice the memory, and the histogram is drawn
as counted. Exports read the
store, which is 32-bit either way.

The histogram of one input, or of one input's layer on its own, draws the
luminance alone (`Histogram::gray`): such a picture goes through three
channels whose values differ in the last bit, so their bars do not
coincide.

### Layout of the controls

- **Sections that fold.** A row's controls are a few named sections
  (for a layer: Source, Color, Blend, Mask, Adjustments). Each folds, and
  the pane remembers which are open per kind of row. The section a person
  most likely came for is open; the rest are closed.
- **One control per decision, of the right kind.** A choice between two
  or three things is one segmented control, not separate buttons. A
  choice from a longer list (blend mode, stretch, palette, provider) is
  one menu that shows its current value. An on or off is one switch. A
  number is a slider with its value beside it, on one line with its
  label.
- **Label on the left, control on the right,** in one column, so the eye
  runs down the labels.
- **Actions apart from settings.** Things that change the document's
  structure (Add, Duplicate, Remove, Ungroup, Run the tools) sit in one
  row at the foot of the section they act on, and are not mixed in with
  settings.
- **Help on demand.** A sentence of explanation belongs to a setting's
  tooltip or a folded “About” line, not under every control. What stays
  on screen is state a person needs: what a row applies to, and what the
  canvas leaves out.
- **Nothing a row cannot use.** A control that does not apply is left
  out, not shown disabled with a reason, except where a person would
  look for it and needs the reason.

### Building a panel or a page

Build a new panel or page from these, rather than from bare `div`s, so it
looks like the rest:

| For | Use | In |
|---|---|---|
| A row's inspector | `Panel`: `.group()` or `.named(…)` begins a group | `widgets.rs` |
| Settings, the start page, a run, Picture setup | `Page`: `.card(…)` begins a card, `.end(…)` adds a button beside the title. A block of a page returns a `Panel::of_cards()` | `page.rs` |
| A label and its control | `field` in the inspector, `SettingRow` on a page | both |
| On or off | `on_off`, which is one button; `SettingRow::switch` on a page | both |
| Choices | `choice_row` for two or three, `choice_flow` for more, `menu` for many | `widgets.rs` |
| Buttons that do something | `actions` in the inspector, `action_line` on a page, with `main_action` for the one a person came for and `unavailable` for one that cannot be used yet | both |
| A list of files or folders | `ListRow`, with `trash` at its end | both |
| A table | `Table`, whose number columns line up at their right | `page.rs` |
| A question before a change | `question` | `widgets.rs` |
| A warning, a progress bar, a section that folds | `warning`, `progress_bar`, `fold` | `widgets.rs` |
| What can be done with a layer as a whole | `layer_bar` | `row_bar.rs` |

### What Studio opens when it starts

A store given with `--open` comes first. Otherwise Studio opens the
picture it had open when it last ran, with the row that was selected: it
keeps that picture's store and document paths in `last-picture.json` in
its settings folder, written whenever the open picture or the selected row
changes. When that picture's store or document is gone, or there never was
one, Studio shows its start page. A `psf-studio://` link that starts
Studio opens its own target in place of the last picture. The generated
example is drawn only with `--example` and by the benchmark.

### Undo and History

**Undo** and **Redo** go back through up to 200 edits of the document.
Edits less than 0.7 seconds apart, such as one slider drag, are one edit.
Opening another picture starts the history again. A run of the tools is
not undone: undoing its edits flags the inputs to run again. The tree ends
with History, the document as opened and each edit in a few words
(`describe_edit` compares the document before and after), with the edits
undone dimmed. Clicking an edit undoes or redoes up to it.

## What is open

One list. An item leaves the list when it is built or decided against.
“Whether” marks a question that is not decided.

### Servers and the web

- Whether 50 revisions for each document is the right number, and whether
  the server should limit the space one document's files use.
- Running a heavy step on the server or its workers at Studio's request,
  and fetching only the tiles a view needs. Today Studio downloads a
  target's stacks and computes on its own computer.
- The server's GPU render: the scene crate's `gpu` feature is not turned on
  in PSF Guard. See
  [Rendering a picture on the server](#rendering-a-picture-on-the-server).
- **Pixel math on the web.** The web page's field for an expression is
  plain text: it has no coloring and no completions, which PSF Studio's
  editor has.
- The web page has no control for **Above white** or for shared masks, and
  does not offer the **Second stretch for a bright core** recipe.
- PSF Guard's color previews rendered from a document through the same
  compositor as a Studio picture, keyed on `seiza_compose::OUTPUT_VERSION`.
  Seiza's `combine_*` functions already build their pictures with the
  compositor. Carried from an earlier note and not checked again.

### Platforms and updates

- **HDR and wide gamut on Linux.** The canvas there shows SDR sRGB. HDR
  export works on every platform. macOS shows Display P3 and HDR. Windows
  shows HDR, and Display P3 on a display in HDR mode, through the canvas's
  own scRGB surface.
- **A display's ICC profile on Windows and Linux.** The canvas maps to
  Display P3 or sRGB and does not read the display's own profile. See
  [Findings a display transform must follow](#findings-a-display-transform-must-follow).
- A display profile built on a lookup table instead of curves needs a 3D
  table with shaping curves before and after it.
- A measurement of the screen with a colorimeter. Every color check so far
  compares numbers before the display.
- Canvas performance on a slower GPU, and time from input to screen.
- **Updates for PSF Studio on its own.** Studio shows that a release is
  out and opens the release page. It does not install the update. Studio
  inside the PSF Guard desktop app updates with PSF Guard.
- **ONNX Runtime in the PSF Guard desktop app for macOS.** The notarized
  desktop app may refuse the downloaded runtime as Studio did. Not tested.

### Export formats

- **PSD/PSB export.** Not started. No Rust crate was found that writes
  layered 16-bit or 32-bit files: the Rust port of `ag-psd` writes 8-bit
  only, and PhotoshopAPI writes all depths but is C++. The proposal is a
  small PSB writer of our own: 16-bit raster layers, layer masks, groups
  and the blend modes Photoshop shares, with adjustments baked into each
  layer. PSB is required for mosaics, because PSD stops at 30,000 pixels a
  side.
- Object names over an export. Low priority.

### Tile store and rendering

- Compression. A noisy linear stack compresses poorly, and compressed
  tiles would end offsets that follow from the level's size.
- Mapping tiles from disk to the GPU, a cold disk and a network share.
- The whole-picture correction does not cover an Output stretch with
  layers above it, whose canvas samples are rendered on the CPU at the
  patches.
- A stack's coverage and rejection maps in a pane, with the view stretch.
  That needs the maps at the stack's resolution and a plane in the
  picture's store.

### Inputs and stacking

- **Names of stack sets.** A stack is named for its exposure length when
  PSF Guard recorded one, and the comet set for the comet. Still read by
  number: masters made outside PSF Guard, which record no length; two
  filters that are one channel, whose stacks can have the same length; and
  a set's groups and sums. The saturated stars mask of a stack keeps the
  name it was made with.
- Choosing by hand which stack of a channel is first, and a faster
  preparation that does not prepare the first set's channels again for
  each further set.
- Removing a file from an open picture, changing the channel of a file the
  picture already has, and choosing a file's channel when adding an input
  to an open picture. That file still needs a `FILTER` header or a name
  with its filter.
- Changing a picture's target, filters or calibration after it is stacked.
  Setup shows the filters left out and the calibration, and changes only
  the folders.
- A history of stacking runs. Setup keeps the last run that finished and
  the last one that did not.
- Comet stacks and north-up stacks in a stacking workspace. PSF Guard
  builds these from catalog data a workspace does not have.
- Extending a mosaic's stack with new frames. A mosaic is stacked again
  from every frame, as on the server.
- A choice of stacking method, or of GPU use, in a workspace. A run uses
  the defaults.
- A live preview of the stack while it builds, and stacking on remote
  workers.
- Orientation groups from a WCS in the headers. Only rotator angles are
  read.
- Several targets in one picture, other than as the panels of a mosaic.
- An **area of interest**: a rectangle or a polygon set in Picture setup
  that every step works within, for a stack whose bad edge is not at 0 and
  for a field a person wants to narrow before the tools run. Today the
  crop is applied after every step, so a step still measures what the
  crop removes.
- **Rejecting a marked defect.** A dust shadow that moves between frames
  is painted out of the affected frames before stacking, so the stack
  rejects it there. It belongs in PSF Guard, where frames are reviewed.

### Background extraction

- A field for GraXpert's path in either program's Settings. The
  environment variable and the worker's option are the way today.
- A button that has GraXpert download its model, GraXpert's denoising and
  deconvolution, and its RBF, spline and kriging methods, which need
  sample points.
- **A survey image as the background reference.** The person supplies the
  reference file; fetching one was set aside on 2026-11-29 and waits on a
  decision about the survey.
- A reference image in PSF Guard's color previews, which have no way to
  give the server a file; a reference for a mosaic, whose canvas has no
  solve; and following the chosen reference file when it changes, as a
  file layer does.
- Whether a new picture should protect the catalog's objects from its
  background extraction without a click. It would have to plate solve the
  first stack before the background is extracted. The automatic surface
  takes a galaxy that fills its frame for sky, and leftover vignetting has
  the same shape as a centered object, so the shape alone cannot tell them
  apart.
- Whether Background extraction leaves stars out of its samples well
  enough that a model from a starless copy adds nothing.

### Stretches

- A second or later stretch of a chain, and a layered stretch that
  compresses star cores, end at 1. Only an input's first stretch rolls off
  to white at the band's brightest sample.
- Whether the other plain kinds of stretch on calibrated red, green and
  blue should follow the luminance as Masked does.
- Whether an **LRGB with emission lines** picture needs the same choice of
  a Masked start as
  [The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe)
  gives an LRGB picture.
- How Seiza's stretches are given a sky level in place of the image's
  median: a setting on each model, or a region as a Background extraction
  has.
- Linked stretches: whether calibration's link of red, green and blue
  becomes the same record, so a person sees it under **Link with** and can
  take an input out; whether linked inputs that are not a color image
  should share a luminance for a layered or a masked stretch; whether the
  tree marks linked inputs; and whether **Stretch**: **After combining**
  stays a separate choice.
- No recipe gives red, green and blue a second stretch as a group.

### Stars and star removal

- **Star stretch.** Amount and Preserve highlights are drawn live. Star
  reduction, Keep star color and the HDR boost are worked out as a new
  plane from the whole image; a live boost needs a transfer stage in
  Seiza.
- **Narrowband star steps**, which run after the channels are resampled
  and normalized together.
- A star removal after the stretch has no display step on an input; the
  layer places cover it. The Star stretch does not apply to its stars
  layer, so a person lowers the layer's opacity or adds a Curves step.
- Star removal moved after the stretch as one choice for a picture. It is
  one click on each step today.
- A note when stars stretched much less than the starless picture would
  show a dark ring around each bright star.
- Whether Seiza's star removal model and each outside tool can return
  unscreened stars. Studio computes them for now.
- A starting Star stretch measured from how crowded the field is, in place
  of the fixed 3 over a narrowband part.
- A check that stars from another file match the picture's orientation,
  from the two plate solves.

### Tools and steps

- Tools on a line with its continuum subtracted. Preparing a store makes
  that line after the Linear steps, from its input's last state, so a tool
  on that input comes before the subtraction.
- Deconvolution of a synthetic luminance alone, which needs a tool step
  that reads the sum. Nothing measures star size before a sum is made, and
  a sum's weights are for the whole image.
- The Linear fit is PSF Guard's own code and belongs in Seiza, measured on
  starless samples that are not saturated.
- A High pass step. Texture and Clarity have a Scale, which covers it
  unless that proves too coarse.
- A step that deepens the color of a bright center with one Amount and a
  range mask. Today it is the Pixel math template **Deepen**, or a
  duplicate of the part with the multiply blend and a mask.
- Add grain, and a clone brush beside Heal. Low priority.

### Masks and recipes

- An MCP tool for a mask's color and grow settings (the control socket has
  `add_mask`, `set_mask` and `set_mask_color`), and a brightness floor for
  a mask by color measured from the picture's sky. Painted masks and range
  masks are not grown.
- A mask for the narrowband core made from where the broadband picture is
  measured as saturated. **RGB with a narrowband core** has not been tried
  on a picture with a white center.
- A setup that uses the mask by color (weak color saturated, blue kept
  under added hydrogen), and a person's own steps saved as a partial
  recipe.
- A partial recipe does not change the recipe the picture is recorded as
  using, so Picture setup still shows that recipe as **In use**.
- The **Bright** share for the color layers alone when a luminance layer
  is above them, and a mark on the canvas as the Clipping view marks white
  and black.
- Whether the gold recipes' Color mixer step should be limited to the
  oxygen-rich tones by a mask, and whether those recipes should offer the
  red sky as a choice for a frame hydrogen fills.
- Whether a line should leave the synthetic luminance by itself when its
  weight would lower the sum's signal over noise, and whether the measured
  weights should be read from star-free samples only.
- Whether a recipe should add a Glow step, and at what values.

### Starting values and checks

- Starting values measured from the picture
  (`measured_settings(operation, evidence)` in `step_defaults.rs`): a
  value written into the step when it is made, from the sky's level and
  noise, the quiet patches a Background extraction found, the detected
  stars and the catalog object's size. No threshold is chosen. Each value
  is tried on real stacks first, and one that is worse than the fixed
  value on any of them stays fixed. The web editor reads fixed values from
  `static/src/generated/stepDefaults.json`, so a measured value has to
  come from the server for the picture at hand.
- Starting values measured from the lines: which two lines are the base,
  the Black point of the line added as light from its sky and noise, noise
  reduction by each line's own noise, and deconvolution left off a line
  that is too faint for it.
- Checks that report a number beside a step and through the MCP server:
  the share of samples at black and at white for a Stretch step, the
  largest difference after a star removal is screened back, the sky's
  grain measured in patches after a noise reduction, and a star's profile
  before and after a stretch.

### Built, but not compared with a finished picture of the same data

- the LRGB recipes, on a galaxy with a bright core and faint arms;
- **LRGB with emission lines** and **RGB with emission lines**;
- **RGB with a narrowband core**;
- the comet recipe;
- stars colored from the lines, and RGB stars over narrowband;
- **Removes stars** set to **After the stretch**, with a layer's own Star
  removal step;
- the Linear fit's sky on a frame hydrogen fills to its edges.

## Decided not to do

- **Mosaic panels are not corrected one at a time.** A common order is to
  remove each panel's gradient, and to correct its star shapes, before the
  panels are joined. Studio and PSF Guard stack every panel's frames onto
  one canvas for each filter and extract the background from the whole
  mosaic. Seiza can correct illumination in detector coordinates before
  the join, and its design record measures how far panels disagree on
  their overlaps. A background fitted to each panel is the step to add if
  seams remain.
- **No frame review in Studio.** A frame is graded in PSF Guard, or left
  out of a workspace by moving its file out of the folders or into a
  folder named for rejects.
- **No build of PSF Studio for Intel Macs** (2026-12-06).
- **No halo step of Studio's own.** A sharpening tool's own halo setting,
  the mask of stars grown past their halos and the partial recipe **Less
  color fringing on stars** cover it.
- **No further noise reduction by scale.** The noise model's **Grain** and
  **Mottle** amounts are the two sizes.
- **No masked stretch whose passes mask each pixel by its own intensity.**
  It keeps less color than following the luminance and costs a step for
  each pass on each pixel. See [The masked stretch](#the-masked-stretch).
