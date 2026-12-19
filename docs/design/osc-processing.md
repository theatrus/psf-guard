# One-shot-color processing

Status: **Current contract** for how a color camera's frames become channel
stacks. The sections [What is built](#what-is-built) and
[What is not built](#what-is-not-built) say how far the code goes.
Last updated: 2026-11-29

A one-shot-color (OSC) camera records red, green and blue on one sensor,
through a mosaic of color filters. PSF Guard and PSF Studio process a mono
setup as one channel stack per filter, and every later step works on
channel stacks: per-channel processing tools, color builds, PSF Studio's
recipes. This record says how an OSC camera's frames join that path:

1. The frames are calibrated, demosaiced, registered and integrated into
   one three-plane stack, as before.
2. The stack is **split** into channel stacks.
3. The channel stacks take every path a mono filter's stack takes.

The split has two kinds of mode, chosen per filter:

- **RGB**: red, green and blue channel stacks, for a camera with no filter
  or a broadband one.
- **Dual narrowband**: the two emission lines a dual-band filter passes.
  H-alpha and OIII for a filter such as the Optolong L-eXtreme, or SII and
  OIII for a filter that passes no H-alpha.

An OSC owner often has a broadband set of a target, for star colors, and a
dual-band set, for nebulosity. With the mode chosen per filter, the two
sets give red, green, blue, H-alpha and OIII channel stacks of one target,
which is what a narrowband picture with RGB stars is built from.

## An OSC frame in the catalog

A light from a color camera is a row in `acquiredimage` like any other
light. Nothing in the catalog marks it as color.

- **Its filter** is the frame's `FILTER` header, recorded as the row's
  filter name. It is the filter in front of the sensor: `L-eXtreme`,
  `UV/IR`, or whatever the capture program writes when there is no filter
  wheel. The sensor's own color mosaic is not a filter in this sense. A
  target's frames group into channels by this name, so a broadband set and
  a dual-band set of one target are two channels.
- **That it is color** is read from the frame, not the catalog: the frame
  has one plane and a `BAYERPAT` header (with `XBAYROFF`, `YBAYROFF` and
  `ROWORDER` when present). Seiza reads the frame through
  `psf_studio_core::image_io` and reports its Bayer layout. A channel whose reference
  frame has one builds a three-plane stack: its card's `output_channels`
  is 3.
- **Calibration frames** record the Bayer pattern and offsets in PSF
  Guard's calibration catalog, and a master matches a light only when
  they agree. See [calibration libraries](../CALIBRATION_LIBRARY.md).

N.I.N.A. writes an XISF frame's `BAYERPAT` without the quotes a FITS string
has. Seiza before commit `7d11c7bf` read such a value as no pattern, so
those frames stacked as mono frames of the raw mosaic. That commit reads it
(`seiza-fits`: `FitsImage::bayer_pattern`) and moves
`seiza_stacking::OUTPUT_VERSION`, which marks every stack out of date once
and composes every color build again. PSF Guard has the fix when its Seiza
pin is at that commit or later.

## The pipeline, stage by stage

| Stage | What runs | Where |
|---|---|---|
| Calibration | Bias, dark and flat masters applied on the sensor grid, each photosite with the master's value at that photosite | Seiza, from masters PSF Guard matched |
| Cosmetic repair | Hot and dead photosites repaired from neighbors of the same color | Seiza, before demosaicing |
| Demosaic | VNG by default; or none, with Bayer drizzle | Seiza |
| Registration | Stars found on the demosaiced frame, matched to the reference | Seiza |
| Integration | Normalization, weighting, rejection, into a three-plane stack | Seiza |
| **Split** | The stack's planes into channel stacks: RGB, or the lines of a dual-band filter | Seiza (`seiza_compose::split_rgb`, `unmix_lines`), called from `psf_studio_core::osc` |
| Per-channel steps | Background extraction, deconvolution, noise reduction, star removal, stretches | As for a mono channel |
| Recombination | RGB, a two-band palette, or a narrowband picture with RGB stars | Color builds and PSF Studio recipes, as for mono channels |

### Why the split comes after integration

Frames are not split into their photosite lattices before registration.

- **Registration needs demosaiced data.** A star a few photosites wide
  cannot be centroided on one color's lattice, which samples every second
  photosite in each direction.
- **It would quadruple the work.** Four half-size frame sets (R, G1, G2, B)
  would each be registered, normalized, rejected and integrated, then
  resampled back onto one grid.
- **The route with no interpolation exists already.** Bayer drizzle puts
  each photosite into its own color on the output grid, registered by the
  demosaiced frame. It gives a three-plane stack too, so the split is the
  same after it.

Splitting the integrated stack is also exact. Both splits are a fixed
weighted sum of a pixel's three samples, so splitting the stack gives what
integrating split frames would give, apart from rejection.

Splitting the mosaic before registration is **not chosen**.

### Demosaic, Bayer drizzle and superpixel

- **VNG** is the default. It interpolates the two missing colors at each
  photosite, so the three planes share noise between neighboring pixels.
  That limits what the dual narrowband mode gains from combining green and
  blue (see [What was measured](#what-was-measured)).
- **Bayer drizzle** (Stacking method › Bayer drizzle) interpolates nothing.
  Each plane then sees a third to a quarter of the samples, so it pays only
  when frames are dithered by several pixels. Its planes do not share
  noise, which is the case the noise weighting is built for.
- **Superpixel** demosaicing, one output pixel per 2 × 2 photosites, is in
  Seiza and is not a stacking method PSF Guard offers.

### How flats and darks apply

Calibration runs before demosaicing, on the sensor grid, so a master is
never demosaiced:

- A **dark** or **bias** master is subtracted photosite by photosite.
- A **flat** master divides photosite by photosite. A flat taken through
  the same filter carries the filter's and the sensor's color response at
  each photosite.
- A master matches a light when the camera, gain, offset, binning, readout
  mode and Bayer pattern agree, and for flats the filter. A dual-band set
  needs flats taken through the dual-band filter.

**A raw color flat is normalized by one median over all its photosites**,
not by one per color (`seiza_stacking`'s `normalize_flat_response` on a
one-plane master). So dividing by it also scales red, green and blue by
the color of the flat's light as the sensor recorded it.

- **RGB mode** is not affected. Color calibration measures the gains the
  planes need, whatever scaled them.
- **Dual narrowband mode** is affected, because the built-in responses
  describe planes as the sensor recorded them. A flat light equally bright
  in the two passbands is recorded about 0.97 : 1.03 : 0.65 in red, green
  and blue after normalization, so the flat-fielded blue plane is about
  1.5 times stronger against green than the responses expect. By the
  responses' arithmetic that changes OIII's scale by about 1.2, which a
  stretch absorbs, and leaves 1% to 2% of H-alpha in OIII. A flat light of
  a strong color leaves more. This was not measured: the test frames have
  no flats.

Two ways to close this, neither built: normalize a color flat per color in
Seiza, as PixInsight's separate CFA flat scaling does, which changes every
flat-fielded color stack; or record the flat's level per color with the
stack and scale the responses by it in the split.

The dual narrowband mode also needs the planes before color calibration,
which rescales red and blue. It gets them: the stack's FITS stays as
integrated, and only its card preview is calibrated.

## The two kinds of mode

### RGB

`seiza_compose::split_rgb` gives each plane as a mono image. Nothing is
computed: on the M45 test data the three channel stacks recombined equal
the stack sample for sample. The channels are raw camera red, green and
blue, so an RGB build of them calibrates against Gaia as an RGB build of
mono channels does, on the same solve.

### Dual narrowband

Behind a dual-band filter the planes do not hold red, green and blue
light. They hold two lines, each recorded by all three colors of photosite
in different shares:

```
(R, G, B) = sky + A · (L₁, L₂) + noise
```

`A` is 3 × 2: its columns are the sensor's response to each line, the
share of the line's light each color of photosite records. H-alpha lands
mostly in red and leaks into green and blue. OIII lands in green and, at
about two thirds of that, in blue, and leaks a little into red. Taking red
as H-alpha and the mean of green and blue as OIII leaves about a tenth of
H-alpha in the OIII image.

`seiza_compose::unmix_lines` solves the two lines by least squares
weighted by each plane's noise:

```
(L₁, L₂) = (AᵀWA)⁻¹ AᵀW · ((R, G, B) − sky),   W = diag(1/σ_R², 1/σ_G², 1/σ_B²)
```

That is one row of three weights per line, the same for every pixel. Two
unknowns from three planes leave one degree of freedom, which the
weighting uses to lower noise: OIII is taken from green and blue in the
proportion that gives the least noise, and H-alpha's leak into them is
taken off through red.

- **Noise** `σ` is measured on each plane of the stack: the robust spread
  of the differences between pixels two columns apart, around their median.
- **Sky** is each plane's median. It only moves a line's image by a
  constant. Each line then gets the sky level of the plane that records it
  best, so its background is above zero as a mono stack's is.
- **Coverage.** A pixel uncovered in any plane is uncovered in both lines.
- **Scale.** Each response's largest share is 1, so H-alpha is on red's
  scale and OIII on green's.

The result is linear, so background extraction, continuum subtraction and
the stretches work on a line stack as on a mono one. Seiza's design
record, `docs/design/dual-band-extraction.md` in its repository, has the
model in full.

#### The default responses, and what they assume

The built-in responses are for a Sony IMX571 color sensor: the ASI2600MC,
the QHY268C and cameras like them.

| Line | Red | Green | Blue | Source |
|---|---|---|---|---|
| H-alpha, 656.3 nm | 1 | 0.11 | 0.07 | Green from the published response curves; blue is 0.63 of green, as measured |
| OIII, 500.7 nm | 0.045 | 1 | 0.63 | Blue as measured; red from the published curves |
| SII, 671.6 nm | 1 | 0.09 | 0.055 | The published curves |

They assume:

- **The sensor's color filters are an IMX571's.** The filter in front of
  the sensor does not enter: it scales each line as a whole, which is a
  scale on that line's image.
- **H-beta counts as OIII, and SII and NII count as H-alpha**, where a
  filter passes them in the same band. The sensor records them in nearly
  the same shares, so they cannot be told apart.
- **H-alpha's green share, 0.11, is read from a curve.** It was not
  measured: no test frame has H-alpha without OIII. An error of 0.03 in it
  leaves about 3% of H-alpha's structure in OIII, or takes that much out.
- **The continuum stays.** A star is in each line it shines in.

#### Changing the responses

A split carries optional responses (`OscSplit::responses`), one per line in
the mode's order, each a `{red, green, blue}` triple:

- **PSF Guard:** `PUT /api/db/{db}/projects/{project}/stack-previews/osc/modes`
  with `{"filter_name": "...", "mode": "ha_oiii", "responses": [{"red": 1,
  "green": 0.1, "blue": 0.06}, {"red": 0.04, "green": 1, "blue": 0.6}]}`.
  The page's mode control sends no responses, which means the built-in
  ones.
- **Seiza's CLI:** `seiza color bands --lines ha,oiii --response
  1,0.1,0.06 --response 0.04,1,0.6`.
- **PSF Studio** has no control for them. It uses the built-in responses.

To measure a camera's responses, see
[What was measured](#what-was-measured): through a dual-band filter every
star's red, green and blue lie in one plane, and the plane gives blue over
green.

#### Other filters

- **SII and OIII** (Askar ColourMagic C2 and D2, and the like) is the third
  mode, built with SII's response in place of H-alpha's. It is not tested
  on real frames: none were at hand.
- **A broadband set and a dual-band set of one target** give five channel
  stacks. Two dual-band sets, H-alpha with OIII and SII with OIII, give two
  OIII stacks, which a color build shows as a channel with two candidates
  and PSF Studio refuses until one is chosen. Combining the two OIII stacks
  is not built.
- **Tri-band and quad-band filters** pass more lines than a color sensor
  can separate. A filter that adds H-beta to H-alpha and OIII is two lines
  to the sensor and works in the H-alpha and OIII mode. A filter that
  passes H-alpha and SII, or four lines, gives the sum of each pair. A mode
  for three lines the sensor can tell apart would need only a third
  response in `OscSplit`; `unmix_lines` already takes three and refuses
  responses that are too alike.

### The default mode

A filter with no chosen mode takes the one its name suggests
(`OscMode::for_filter`):

- **SII and OIII** for a name with `SII-OIII`, `S2O3`, or the word `C2`,
  `D2` or `SOO`.
- **H-alpha and OIII** for a name with `L-eXtreme`, `L-eNhance`,
  `L-Ultimate`, `ALP-T`, `NBZ`, `dual`, `duo`, `DNB`, `tri-band`,
  `Ha-OIII`, or the word `C1`, `D1`, `HOO`, `NB1` or `Triad`. Case,
  spaces and punctuation are ignored.
- **RGB** for every other name, and for no name.

A person can always choose another mode.

## Derived artifacts and cache keys

The three-plane stack is the source. Channel stacks are derived from it
and can be made again from it at any time.

### PSF Guard's server

Each channel stack is a stack in the database's stack store, below the
database's slug, exactly as a mono channel's is: a job folder with
`group-0.fits`, a stretched preview, the unstretched preview and
`manifest.json`.

- **Job id.** The SHA-256 of: the database id; the parent stack's job id,
  group index and artifact revision; the split's key; and the channel.
- **The split's key** (`OscSplit::key`) holds the mode, the response of
  each line, the version of the channel files (`osc-v1`) and
  `seiza_compose::OUTPUT_VERSION`.

So a rebuilt stack, another mode, other responses, or a Seiza release that
changes the split each give other job ids and other files. The same inputs
give the same ids, and files in the store are not made again.

- **Atomic writes.** The FITS and both previews are written through a
  temporary file and renamed. The manifest is written last, and a channel
  counts as written only when all four files are there.
- **The index** `stacks/osc-project-<id>.json` lists the project's current
  channel stacks, in the shape of `latest-project-<id>.json`, each with
  its `osc` source: the parent's job, group, revision and filter, the
  channel, the mode and the split's key.
- **The modes** are in `stacks/osc-modes-project-<id>.json`: a map from
  filter name to split. A choice equal to the default is stored as no
  choice.
- **Staleness is decided when reading.** A channel stack is a channel
  source only while its parent is the current build on the project's cards
  and its key is the key of the filter's mode now. A stack rebuilt or a
  mode changed drops the old channels at once, before the new ones exist.
- **Pruning.** The janitor keeps the job folders the index lists, as it
  keeps those of `latest-project-` and `wbpp-project-`. Superseded channel
  stacks are pruned with other unreferenced job folders. Both files go
  with a deleted project, and the index moves with a merged project or a
  moved target. The modes file does not move: a merged project's filters
  take their default modes.

### PSF Studio

A picture opened from files keeps its channel stacks in its sources folder
(`<store>.sources`), as `<identity>-0.fits`, the name a downloaded stack
has there.

- **Identity.** The SHA-256 of: the stack file's identity (its path, size
  and modification time), the split's key, and the channel.
- `sources.json` lists each channel with an `osc` record: the stack file,
  its `FILTER`, and the split. `paths.json` maps the identity to the file.
- A changed stack file, another mode, or other responses give another
  identity, so a tool's cached results are never applied to other data.
- A file is written through a partial file and renamed.

## How each program exposes it

### PSF Guard

- **Stacks.** A color camera's channel builds one three-plane stack and
  one card, as before, with its calibrated preview.
- **Split into** on that card chooses the mode for the card's filter, for
  the project: **RGB**, **Dual narrowband (H-alpha and OIII)** or **Dual
  narrowband (SII and OIII)**. The mode the filter's name suggests is
  marked. Choosing a mode saves it and starts a job that splits the
  project's stacks of that filter. The card shows the saved mode and the
  job's state, then lists the channel stacks under the control. A failed
  split leaves the saved mode on the card with the reason, and **Split the
  stack** starts the split again.
- **Color.** The channel stacks are channel sources. Each is labelled with
  the filter it came from, such as `Ha (from L-eXtreme)`. A target with an
  RGB-mode stack offers RGB; with a dual narrowband stack, HOO and
  Foraxx-HOO; with both, narrowband with RGB stars and continuum
  subtraction, as a mono setup with those five filters does.
- **Open in PSF Studio** lists the target's channel sources, so PSF Studio
  downloads the channel stacks and opens them as it opens a mono target's.

When the split runs:

- **After a build**, as its last step, on the build's own thread
  (`persist_latest_and_reapply`). A project with no color stack reads one
  index file and does nothing more.
- **When a mode is chosen**, as a tracked job
  ([background jobs](background-jobs.md)), never in the request. Three
  channels of a 26-megapixel stack took 4.8 s in a debug build, and a mode
  whose files are in the store 0.05 s.

#### The split job

`PUT …/stack-previews/osc/modes` saves the mode, queues the split and
answers `202` with the project's view: each filter's saved mode and its
`split`. It refuses a filter the project has no one-shot-color stack for
with `400`, and saves nothing.

- **One runner per database** (`osc_bands::OscSplits`, on `CatalogJobs`,
  kept by the stack preview manager as the preparation line is). A request
  is one filter of one project. A second request for a filter whose split
  waits joins it. A request for a filter whose split runs queues one more
  split behind it, which reads the mode saved since.
- **Scope.** The job splits the project's stacks of the request's filter
  that lack channel files. Stacks of other filters keep the channels the
  index lists; a build's last step still splits every stack of its
  project.
- **Priority.** `Interactive`: the runner holds
  `begin_named_interactive_job("a one-shot-color channel split")` and
  leases the interactive share for each stack, running the split in a
  `ComputePool`.
- **Progress and Stop.** The job's status counts stacks split of stacks to
  split. Its row in the job line is **Splitting color stacks into
  channels**, listed once the job has found a stack to split, so a mode
  whose files are in the store shows no row. Stop uses the stack line's
  cancel route (`POST /api/stack-activity/{job}/cancel`) and ends the job
  before its next stack. Channel files already written stay, and the mode
  stays saved.
- **Failure.** A stack that cannot be split leaves the job's status as
  `failed` with the reason, and `GET …/stack-previews/osc` returns it
  with the saved mode until the filter's stacks are split. The server
  splits in the saved mode whether or not the last split ended well, so
  the card shows that mode.
- **Locks and writes** are those of the split after a build: one publish
  at a time, each file through a temporary file, and the index written
  under the index lock.

#### How the card follows a split

`GET …/stack-previews/osc` gives each filter a `split` while one is
`queued` or `running`, or after one `failed`. The card reads the route
again every second only while its filter's split is queued or running.
While a build publishes its cards and splits its stacks, the route reports
every filter of the project as `running`, so a card that read just after
the build ended reads again until the channels are listed. The stacks page
also reads the route again when a build it follows ends. A card whose
filter the route does not list, such as a three-plane stack that is not a
one-shot-color stack PSF Guard built, shows no control and reads nothing
again.

#### Merged projects

When a project is merged into another, the janitor moves its split index
and merges its `osc-modes-project-<id>.json` into the destination's under
the index lock. A filter both projects chose a mode for keeps the
destination's mode.

### PSF Studio

- **Open** takes a three-plane stack file, FITS or XISF, alone or with
  other stack files. PSF Studio splits it by the mode its `FILTER` header
  suggests, or its file name when it has no header, and opens the channels
  as inputs: red, green and blue, or H-alpha and OIII.
- **Recipes** follow the inputs: RGB and RGB with RGB stars for red, green
  and blue; Narrowband (HOO and Foraxx-HOO palettes) for H-alpha and OIII;
  Narrowband with RGB stars when the files give both.
- **Color calibration** runs for an RGB-mode stack as for mono red, green
  and blue stacks, on the plate solve of the first channel's file. A
  channel file keeps the stack's WCS.
- **Setup › One-shot-color stacks** lists each color stack file of the
  picture with its filter and mode. Choosing another mode opens the same
  files as another picture, with that mode's inputs. The first picture
  stays as it is.

A mode is part of which picture it is, not a setting of a picture. A
picture's inputs are fixed when it is made: its layers, steps and tool
results are of those inputs. A stack split another way has other inputs,
so it is another picture with a document of its own, and neither is lost.
A picture in the default mode keeps the name it would have had before this
change.

A picture opened from a server has no control here: the server splits its
stacks, and the mode is chosen on the stack's card in PSF Guard.

The sentence in the [PSF Studio design](psf-studio.md) that an OSC document
"has one RGB chain … and may split into bands by dual-band extraction in
Linear" described a step inside a document. The split is built before the
document instead, as part of what a channel stack is, so that PSF Guard's
color builds get the same channels and a document needs no kind of step
that changes its own inputs.

## What is built

- **Seiza:** `split_rgb`, `unmix_lines` and the IMX571 responses in
  `seiza-compose`; `seiza color bands`; the C and Python bindings; reading
  an unquoted XISF `BAYERPAT`.
- **`psf-studio-core`:** `osc` (modes, the default from a filter name, the
  split's key, the split, a channel's file) and, in `prepare`,
  `osc_stack_files`, `default_split_of_file`, `osc_origins` and
  `picture_files`.
- **PSF Studio:** opening three-plane stack files; the mode control in
  Setup; `open_files` with `modes` and `open_in_osc_mode` on the control
  socket.
- **PSF Guard:** `stack_preview::osc_bands` (the split after a build, the
  index, the modes, staleness); the channel stacks as color sources; the
  `osc` and `osc/modes` routes; **Split into** on a color stack's card;
  the janitor's handling of both files.

## What is not built

- **A job-line row for the split a build runs.** That split is the
  build's last step, on the build's thread, and has no row of its own.
  The split a chosen mode starts has one.
- **A first color preview of the split channels.** A mono target with no
  color preview gets its first one after a build. In a run on a scratch
  server, a build started through the API queued none for a color stack's
  channels. Whether a build started from Stacks queues one was not
  checked. A color preview built by hand from the channels works.
- **A control for the responses** in either program's interface. PSF
  Guard's route and Seiza's CLI take them.
- **Per-target modes.** A mode is per filter within a project.
- **A clipping map per channel.** A channel stack has none, so continuum
  subtraction on split channels fits without the map of where frames
  clipped.
- **Splitting a WBPP master.** A three-plane master taken in from WBPP is
  not split by the server. PSF Studio opens such a file directly.
- **A correction for the flat's color** in the dual narrowband modes. See
  [How flats and darks apply](#how-flats-and-darks-apply).
- **Combining two OIII stacks** of two dual-band sets.
- **Catalogue star colors** for a dual-band picture with no broadband set.
- **Carrying a project's modes** to the project it is merged into.

## What was measured

All on an ASI2600MC family sensor (IMX571, RGGB, 6248 × 4176), with no
calibration frames, with Seiza at commit `7d11c7bf`. The files and the
tool that made the numbers are listed in the change's report.

### RGB: M45, 126 lights of 300 s

Seiza's stack with default settings accepted 92 of the 126 lights in 24 s
and refused 34: 9 failed registration, 15 fell outside the normalization
gain range and 10 covered under half of the reference.

PixInsight's WBPP run on the same lights did not reach a final master. It
left its local-normalization reference, an integration of 20 frames. So
the comparison is between that reference and Seiza's stack of the same 20
frames, which took 7 s.

| | Red | Green | Blue |
|---|---|---|---|
| Split, then recombined, against the stack | equal | equal | equal |
| WBPP's scale over Seiza's, on 32 px block medians | 1.519e-5 | 1.542e-5 | 1.462e-5 |
| Noise between pixels two apart, WBPP over Seiza | 1.26 | 0.87 | 1.15 |
| Noise between 16 px blocks, WBPP over Seiza | 1.04 | 0.91 | 1.02 |
| Median star FWHM, Seiza (px) | 3.31 | 3.50 | 3.57 |
| Median star FWHM, WBPP (px) | 3.09 | 3.41 | 3.45 |

The block figures include the reflection nebula's structure, which is the
same in both, so they understate a difference in noise. WBPP's stars are
3% to 7% narrower.

Color calibration against Gaia (`seiza color-calibrate`), same 20 frames:

| Stack | Red gain | Blue gain | Scatter R/G, B/G (mag) | Stars |
|---|---|---|---|---|
| Seiza's stack, three planes | 1.575 | 1.344 | 0.081, 0.063 | 1731 |
| Seiza's stack, split and rebuilt | 1.575 | 1.344 | 0.081, 0.063 | 1731 |
| WBPP's reference, on Seiza's grid | 1.212 | 1.163 | 0.070, 0.062 | 1710 |
| Seiza, Bayer drizzle | 1.381 | 1.401 | 0.112, 0.086 | 1171 |
| Seiza, bilinear demosaic | 1.318 | 1.545 | 0.119, 0.106 | 1663 |
| Seiza, MHC demosaic | 1.507 | 1.403 | 0.118, 0.104 | 1977 |
| Seiza, all 92 frames | 1.603 | 1.337 | 0.057, 0.037 | 1701 |

The split changes nothing: the rebuilt stack calibrates to the same gains
from the same stars.

The gains differ between the pipelines, and between Seiza's own demosaic
methods on the same frames, by up to 30% in red. The extended signal's
scale agrees between pipelines within 5% across the three planes, and
within 0.5% between Seiza's methods. So what differs is how each demosaic
renders a star, and with it the star fluxes the calibration measures. On
these stars, 3.3 px wide where red and blue are sampled every 2 px, the
flux of the same 3000 stars in a 6 px aperture differs between VNG and
bilinear by −6% in red, +19% in green and +39% in blue. Rejection accounts
for 3% to 5%, alike in all three. After calibration each pipeline's stars
match Gaia, so the nebula's color differs between the two calibrated
pictures by about the ratio of the gains. Which is nearer the truth was
not settled: a check against one raw frame's photosites was too noisy to
decide it. This is a question about demosaicing and star photometry in
Seiza, not about the split, and it is open.

### Dual narrowband: NGC 2238 and M 101 through an L-eXtreme

Two raw 300 s frames of NGC 2238 (the Rosette) from two nights, stacked,
and one integrated master of M 101. No other dual-band data was found.
Two frames is thin: the figures show the direction, not a precision.

**The plane.** Through a dual-band filter, everything in the frame lies in
one plane in red, green and blue. Measured from star fluxes and from the
nebula's structure, on both data sets, its normal is (0.00 to 0.05, −0.52
to −0.55, 0.84 to 0.85): blue is 0.62 to 0.66 of green whatever red is.
That gave the 0.63 in the default responses. A broadband stack (M45) shows
no such plane.

**The separation, on the NGC 2238 stack:**

| | Unmixed | Red, and mean of green and blue |
|---|---|---|
| OIII's change per unit of H-alpha, where structure is nearest H-alpha alone (20 block pairs) | 0.03 | 0.14 |
| The same, over all 209 strong pairs | 0.49 | 0.60 |
| OIII noise between pixels two apart, in OIII's units | 24.4 | 26.0 (green alone: 24.5) |
| H-alpha noise | 18.0 | 18.9 |
| Median OIII over H-alpha flux of 1478 stars | 1.43 | 1.18 |

- The leak comes out: where the nebula is nearest to H-alpha alone, the
  unmixed OIII image shows 3% of H-alpha's structure and the plain split
  14%.
- The noise gain is small after VNG demosaicing. The planes share noise,
  which the weighting does not count: it predicts 19.4 for OIII, and 24.4
  is measured, 6% under the plain mean and level with green alone. Bayer
  drizzle, whose planes share no noise, was not measured.
- Stars are not neutral in a two-band palette either way: a star's
  continuum is in both lines, in a ratio that follows its color.
- An HOO picture and a Foraxx-HOO picture of the stack were built from the
  two line stacks with `seiza color narrowband` and looked at: the outer
  shell is H-alpha and the cavity around the cluster shows OIII.

### Not measured

- H-alpha's green share, and OIII's red share.
- Any sensor but the IMX571, and any filter but the L-eXtreme.
- Calibrated frames, and Bayer-drizzled stacks, in the dual narrowband
  mode.
- The SII and OIII mode on real frames.
